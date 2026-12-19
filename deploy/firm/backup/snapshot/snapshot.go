// Package snapshot implements a bounded offline scratch snapshot experiment.
// It does not establish source provenance, service quiescence, or durability.
package snapshot

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"reflect"
	"strings"

	"filippo.io/age"
)

const maxContent = 16 << 20

// MaxCiphertext bounds an archive; larger input is refused before decryption.
const MaxCiphertext = 32 << 20
const header = "LINCHPIN-SCRATCH-SNAPSHOT-V1\x00"

var roleNames = [...]string{"auth", "share", "stack"}

// Digests gives the expected SHA-256 of auth, share, and stack respectively.
// The caller must obtain these from its controlled, quiesced scratch input;
// matching hashes do not prove provenance or quiescence.
type Digests [3][sha256.Size]byte

// Manifest names the source entries to capture, in order, with the SHA-256
// digest each entry's bytes must have. Names are flat file names, not paths:
// a name with a path separator or NUL is rejected by seal and restore, so
// neither can traverse. The source root must contain exactly these entries. The
// caller must obtain the digests from its controlled, quiesced source.
type Manifest struct {
	Names   []string
	Digests [][sha256.Size]byte
}

// singleLink fails closed if the platform does not expose a link count.
func singleLink(info os.FileInfo) bool {
	v := reflect.ValueOf(info.Sys())
	if !v.IsValid() {
		return false
	}
	if v.Kind() == reflect.Pointer {
		if v.IsNil() {
			return false
		}
		v = v.Elem()
	}
	if v.Kind() != reflect.Struct {
		return false
	}
	v = v.FieldByName("Nlink")
	if !v.IsValid() {
		return false
	}
	switch v.Kind() {
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		return v.Uint() == 1
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		return v.Int() == 1
	}
	return false
}

// Seal reads exactly the fixed v1 roles from a private, exclusively controlled,
// quiesced scratch root. No concurrent writer or directory owner is supported.
// It returns ciphertext in memory and does not publish an archive.
func Seal(root *os.Root, recipient *age.X25519Recipient, expected Digests) ([]byte, error) {
	digests := make([][sha256.Size]byte, len(roleNames))
	for i := range roleNames {
		digests[i] = expected[i]
	}
	return seal(root, recipient, roleNames[:], digests, nil)
}

// SealManifest captures the manifest's named entries from a private,
// exclusively controlled source root whose writers the caller has stopped and
// joined. It detects any entry that changes while it reads or after, and
// refuses rather than seal an inconsistent mix. It returns ciphertext in memory
// and does not publish an archive.
func SealManifest(root *os.Root, recipient *age.X25519Recipient, m Manifest) ([]byte, error) {
	return seal(root, recipient, m.Names, m.Digests, nil)
}

// validateNames enforces flat, unique, non-empty entry names for seal and restore.
func validateNames(names []string) error {
	seen := make(map[string]struct{}, len(names))
	for _, name := range names {
		if name == "" || name == "." || name == ".." || strings.ContainsAny(name, "/\\\x00") {
			return errors.New("invalid entry name")
		}
		if _, dup := seen[name]; dup {
			return errors.New("duplicate entry name")
		}
		seen[name] = struct{}{}
	}
	return nil
}

func seal(root *os.Root, recipient *age.X25519Recipient, names []string, expected [][sha256.Size]byte, afterRead func(string) error) ([]byte, error) {
	if root == nil || recipient == nil || len(names) == 0 || len(expected) != len(names) {
		return nil, errors.New("missing input")
	}
	if err := validateNames(names); err != nil {
		return nil, err
	}
	d, err := root.Open(".")
	if err != nil {
		return nil, err
	}
	entries, err := d.ReadDir(-1)
	closeErr := d.Close()
	if err = errors.Join(err, closeErr); err != nil {
		return nil, err
	}
	if len(entries) != len(names) {
		return nil, errors.New("unexpected source entries")
	}
	var payload bytes.Buffer
	payload.WriteString(header)
	total := 0
	read := make([]os.FileInfo, len(names))
	for i, name := range names {
		info, err := root.Lstat(name)
		if err != nil {
			return nil, err
		}
		if !info.Mode().IsRegular() || !singleLink(info) || info.Size() < 0 || info.Size() > maxContent-int64(total) {
			return nil, errors.New("invalid source file")
		}
		f, err := root.Open(name)
		if err != nil {
			return nil, err
		}
		opened, statErr := f.Stat()
		if statErr != nil || !os.SameFile(info, opened) || !opened.Mode().IsRegular() || !singleLink(opened) {
			_ = f.Close()
			return nil, errors.New("source changed")
		}
		data, readErr := io.ReadAll(io.LimitReader(f, int64(maxContent-total)+1))
		closeErr := f.Close()
		if err = errors.Join(readErr, closeErr); err != nil {
			return nil, err
		}
		if len(data) > maxContent-total || int64(len(data)) != info.Size() || sha256.Sum256(data) != expected[i] {
			return nil, errors.New("source mismatch")
		}
		read[i] = opened
		total += len(data)
		payload.WriteString(name)
		payload.WriteByte(0)
		var size [4]byte
		binary.BigEndian.PutUint32(size[:], uint32(len(data)))
		payload.Write(size[:])
		payload.Write(data)
		if afterRead != nil {
			if err = afterRead(name); err != nil {
				return nil, err
			}
		}
	}
	// Re-check every entry is unchanged since it was read, so a writer that
	// touched an already-read entry cannot be sealed as part of this snapshot.
	for i, name := range names {
		info, err := root.Lstat(name)
		if err != nil || !info.Mode().IsRegular() || !singleLink(info) || !os.SameFile(read[i], info) || info.Size() != read[i].Size() || !info.ModTime().Equal(read[i].ModTime()) {
			return nil, errors.New("source changed during capture")
		}
	}
	var out bytes.Buffer
	w, err := age.Encrypt(&out, recipient)
	if err != nil {
		return nil, err
	}
	if _, err = w.Write(payload.Bytes()); err != nil {
		return nil, err
	}
	if err = w.Close(); err != nil {
		return nil, err
	}
	if out.Len() > MaxCiphertext {
		return nil, errors.New("ciphertext too large")
	}
	return out.Bytes(), nil
}

// Restore authenticates the complete ciphertext and validates all fixed records
// before writing into a fresh private directory under the controlled scratch root.
// The caller owns the returned directory and its cleanup; no durability is claimed.
func Restore(root *os.Root, ciphertext []byte, identity *age.X25519Identity, expected Digests) (string, error) {
	digests := make([][sha256.Size]byte, len(roleNames))
	for i := range roleNames {
		digests[i] = expected[i]
	}
	return restore(root, ciphertext, identity, roleNames[:], digests)
}

// RestoreManifest authenticates the complete ciphertext and validates every
// manifest record before writing into a fresh private directory under root.
// The caller owns the returned directory and its cleanup; no durability is
// claimed.
func RestoreManifest(root *os.Root, ciphertext []byte, identity *age.X25519Identity, m Manifest) (string, error) {
	return restore(root, ciphertext, identity, m.Names, m.Digests)
}

// VerifyManifest authenticates the complete ciphertext and checks every record
// against the manifest and removes its scratch restore (an error is returned if
// that removal fails). It returns nil only when each
// named record is present, in order, with the expected bytes.
func VerifyManifest(root *os.Root, ciphertext []byte, identity *age.X25519Identity, m Manifest) error {
	dir, err := restore(root, ciphertext, identity, m.Names, m.Digests)
	if err != nil {
		return err
	}
	return removeRestore(root, dir, m.Names)
}

func restore(root *os.Root, ciphertext []byte, identity *age.X25519Identity, names []string, expected [][sha256.Size]byte) (dir string, result error) {
	if root == nil || identity == nil || len(names) == 0 || len(expected) != len(names) || len(ciphertext) > MaxCiphertext {
		return "", errors.New("invalid input")
	}
	if err := validateNames(names); err != nil {
		return "", err
	}
	r, err := age.Decrypt(bytes.NewReader(ciphertext), identity)
	if err != nil {
		return "", errors.New("authentication failed")
	}
	// Header, names, terminators and lengths are strictly bounded overhead.
	overhead := len(header)
	for _, name := range names {
		overhead += len(name) + 5
	}
	plain, err := io.ReadAll(io.LimitReader(r, int64(maxContent+overhead)+1))
	if err != nil || len(plain) > maxContent+overhead {
		return "", errors.New("invalid authenticated payload")
	}
	if !bytes.HasPrefix(plain, []byte(header)) {
		return "", errors.New("invalid header")
	}
	remaining := plain[len(header):]
	values := make([][]byte, len(names))
	total := 0
	for i, name := range names {
		prefix := []byte(name + "\x00")
		if !bytes.HasPrefix(remaining, prefix) {
			return "", errors.New("invalid role order")
		}
		remaining = remaining[len(prefix):]
		if len(remaining) < 4 {
			return "", errors.New("missing size")
		}
		n := uint64(binary.BigEndian.Uint32(remaining[:4]))
		remaining = remaining[4:]
		if n > uint64(maxContent-total) || n > uint64(len(remaining)) {
			return "", errors.New("invalid size")
		}
		values[i] = remaining[:int(n)]
		remaining = remaining[int(n):]
		total += int(n)
		if sha256.Sum256(values[i]) != expected[i] {
			return "", errors.New("digest mismatch")
		}
	}
	if len(remaining) != 0 {
		return "", errors.New("trailing records")
	}
	var random [16]byte
	if _, err = rand.Read(random[:]); err != nil {
		return "", err
	}
	dir = ".scratch-" + hex.EncodeToString(random[:])
	if err = root.Mkdir(dir, 0700); err != nil {
		return "", err
	}
	scratch := dir
	defer func() {
		if result != nil {
			result = errors.Join(result, removeRestore(root, scratch, names))
			dir = ""
		}
	}()
	for i, name := range names {
		f, err := root.OpenFile(dir+"/"+name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
		if err != nil {
			return "", err
		}
		n, writeErr := f.Write(values[i])
		closeErr := f.Close()
		if writeErr == nil && n != len(values[i]) {
			writeErr = io.ErrShortWrite
		}
		if err = errors.Join(writeErr, closeErr); err != nil {
			return "", fmt.Errorf("restore %s: %w", name, err)
		}
	}
	return dir, nil
}

func removeRestore(root *os.Root, dir string, names []string) (result error) {
	for _, name := range names {
		if err := root.Remove(dir + "/" + name); err != nil && !errors.Is(err, os.ErrNotExist) {
			result = errors.Join(result, err)
		}
	}
	return errors.Join(result, root.Remove(dir))
}
