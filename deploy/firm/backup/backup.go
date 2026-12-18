// Package backup demonstrates a fixed synthetic fixture, not live backup.
package backup

import (
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"

	"filippo.io/age"
)

const maxPlaintext = 1024
const maxCiphertext = 4096
const archiveName = "backup.age"

// Snapshot accepts only the three exact synthetic strings returned by Fixture.
// It cannot represent an arbitrary filesystem or a live application's state.
type Snapshot struct{ Auth, Share, Stack string }

func Fixture() Snapshot {
	return Snapshot{"synthetic auth fixture\n", "synthetic share fixture\n", "synthetic stack fixture\n"}
}

// The encrypted v1 payload has precisely these bytes. It has no variable entry
// names, lengths, types or metadata, so it cannot encode links or traversal.
func canonical() []byte {
	f := Fixture()
	return []byte("LINCHPIN-FIXTURE-SNAPSHOT-V1\x00auth\x00" + f.Auth + "share\x00" + f.Share + "stack\x00" + f.Stack)
}

func randomName(prefix string) (string, error) {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	return prefix + hex.EncodeToString(b[:]), nil
}

// Create encrypts the exact in-memory fixture, verifies an offline scratch
// restore, then atomically publishes backup.age without replacing any file.
// root must be a private, exclusively controlled disposable directory. The
// recipient is public; identity is passed only in memory for verification.
func Create(root *os.Root, snapshot Snapshot, recipient *age.X25519Recipient, identity *age.X25519Identity) (result error) {
	if root == nil || recipient == nil || identity == nil || snapshot != Fixture() {
		return errors.New("unverified fixture or missing input")
	}
	var encrypted bytes.Buffer
	w, err := age.Encrypt(&encrypted, recipient)
	if err != nil {
		return err
	}
	if _, err = w.Write(canonical()); err != nil {
		return err
	}
	if err = w.Close(); err != nil {
		return err
	}
	if err = Verify(root, encrypted.Bytes(), identity); err != nil {
		return err
	}
	return publish(root, archiveName, encrypted.Bytes())
}

// publish writes ciphertext to a private temporary file, syncs it, links it to
// name atomically without replacing any existing file, removes the temporary
// file and syncs the directory so the new name survives a crash. It is the one
// publication path for every archive this module writes.
func publish(root *os.Root, name string, ciphertext []byte) (result error) {
	if root == nil || name == "" || len(ciphertext) == 0 {
		return errors.New("invalid publish input")
	}
	tmp, err := randomName(".partial-")
	if err != nil {
		return err
	}
	f, err := root.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	defer func() {
		if err := root.Remove(tmp); err != nil && !errors.Is(err, os.ErrNotExist) {
			result = errors.Join(result, err)
		}
	}()
	if _, err = f.Write(ciphertext); err != nil {
		_ = f.Close()
		return err
	}
	if err = f.Sync(); err != nil {
		_ = f.Close()
		return err
	}
	if err = f.Close(); err != nil {
		return err
	}
	// A hard link publishes atomically and refuses to replace an existing
	// archive; rename(2) would overwrite it.
	if err = root.Link(tmp, name); err != nil {
		return err
	}
	if err = root.Remove(tmp); err != nil {
		if rollback := root.Remove(name); rollback != nil {
			return errors.Join(err, rollback)
		}
		return err
	}
	if err = syncDir(root); err != nil {
		if rollback := root.Remove(name); rollback != nil {
			return errors.Join(err, rollback)
		}
		return err
	}
	return nil
}

// syncDir fsyncs the directory so a rename or link it contains is durable.
func syncDir(root *os.Root) error {
	d, err := root.Open(".")
	if err != nil {
		return err
	}
	return errors.Join(d.Sync(), d.Close())
}

// readDir lists root's own entries without following links.
func readDir(root *os.Root) ([]os.DirEntry, error) {
	d, err := root.Open(".")
	if err != nil {
		return nil, err
	}
	defer d.Close()
	return d.ReadDir(-1)
}

// Verify authenticates all ciphertext and the exact v1 payload before creating
// any scratch files, then restores and checks three fixed regular files.
func Verify(root *os.Root, ciphertext []byte, identity *age.X25519Identity) (result error) {
	if root == nil || identity == nil || len(ciphertext) > maxCiphertext {
		return errors.New("invalid input")
	}
	r, err := age.Decrypt(bytes.NewReader(ciphertext), identity)
	if err != nil {
		return errors.New("authentication failed")
	}
	plain, err := io.ReadAll(io.LimitReader(r, maxPlaintext+1))
	if err != nil || len(plain) > maxPlaintext || !bytes.Equal(plain, canonical()) {
		return errors.New("invalid authenticated payload")
	}
	dir, err := randomName(".scratch-")
	if err != nil {
		return err
	}
	if err = root.Mkdir(dir, 0700); err != nil {
		return err
	}
	defer func() {
		for _, name := range []string{"auth", "share", "stack"} {
			if err := root.Remove(dir + "/" + name); err != nil && !errors.Is(err, os.ErrNotExist) {
				result = errors.Join(result, err)
			}
		}
		result = errors.Join(result, root.Remove(dir))
	}()
	fixture := Fixture()
	for _, entry := range []struct{ name, value string }{{"auth", fixture.Auth}, {"share", fixture.Share}, {"stack", fixture.Stack}} {
		name := dir + "/" + entry.name
		f, err := root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
		if err != nil {
			return err
		}
		_, writeErr := f.WriteString(entry.value)
		closeErr := f.Close()
		if err = errors.Join(writeErr, closeErr); err != nil {
			return err
		}
		got, err := root.ReadFile(name)
		if err != nil {
			return err
		}
		if string(got) != entry.value {
			return fmt.Errorf("scratch mismatch: %s", entry.name)
		}
	}
	return nil
}
