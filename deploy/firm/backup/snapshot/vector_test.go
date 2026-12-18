package snapshot

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"os"
	"testing"

	"filippo.io/age"
)

// v1Vector builds the documented v1 payload from literal bytes instead of
// calling Seal, so this test pins the on-disk format independently of the
// implementation. The fixture identity is generated at run time; no private
// key material is committed.
func v1Vector(values [3][]byte) []byte {
	var payload bytes.Buffer
	payload.WriteString("LINCHPIN-SCRATCH-SNAPSHOT-V1\x00")
	names := [...]string{"auth", "share", "stack"}
	for i, name := range names {
		payload.WriteString(name)
		payload.WriteByte(0)
		var size [4]byte
		binary.BigEndian.PutUint32(size[:], uint32(len(values[i])))
		payload.Write(size[:])
		payload.Write(values[i])
	}
	return payload.Bytes()
}

func encryptWith(t *testing.T, recipient age.Recipient, plaintext []byte) []byte {
	t.Helper()
	var out bytes.Buffer
	w, err := age.Encrypt(&out, recipient)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = w.Write(plaintext); err != nil {
		t.Fatal(err)
	}
	if err = w.Close(); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

// TestRestoreAcceptsIndependentV1Vector proves a valid v1 archive built outside
// the package restores to the exact fixture bytes.
func TestRestoreAcceptsIndependentV1Vector(t *testing.T) {
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	values := [3][]byte{[]byte("independent auth"), []byte("independent share"), []byte("independent stack")}
	var sums Digests
	for i := range values {
		sums[i] = sha256.Sum256(values[i])
	}
	ciphertext := encryptWith(t, id.Recipient(), v1Vector(values))
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	dir, err := Restore(root, ciphertext, id, sums)
	if err != nil {
		t.Fatal(err)
	}
	for i, name := range roleNames {
		got, err := root.ReadFile(dir + "/" + name)
		if err != nil || !bytes.Equal(got, values[i]) {
			t.Fatalf("role %q: %v", name, err)
		}
	}
}

// TestRestoreRejectsInvalidArchives covers recipient mismatch, malformed age
// input and the ciphertext bound. The typed API excludes other identity types.
func TestRestoreRejectsInvalidArchives(t *testing.T) {
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	passphrase, err := age.NewScryptRecipient("synthetic passphrase")
	if err != nil {
		t.Fatal(err)
	}
	valid := encryptWith(t, id.Recipient(), v1Vector([3][]byte{[]byte("a"), []byte("b"), []byte("c")}))
	tamperedHeader := bytes.Clone(valid)
	tamperedHeader[0] ^= 1
	for name, data := range map[string][]byte{
		"empty":               {},
		"not an age file":     []byte("not an age archive"),
		"scrypt recipient":    encryptWith(t, passphrase, v1Vector([3][]byte{[]byte("a"), []byte("b"), []byte("c")})),
		"tampered header":     tamperedHeader,
		"oversize ciphertext": make([]byte, maxCiphertext+1),
	} {
		t.Run(name, func(t *testing.T) {
			root, err := os.OpenRoot(t.TempDir())
			if err != nil {
				t.Fatal(err)
			}
			defer root.Close()
			if _, err := Restore(root, data, id, Digests{}); err == nil {
				t.Fatal("accepted non-X25519 or malformed archive")
			}
			entries, err := readRoot(root)
			if err != nil || len(entries) != 0 {
				t.Fatalf("rejected archive wrote files: %v %v", entries, err)
			}
		})
	}
}

func TestMissingRecipientAndIdentityRejected(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	if _, err := Seal(root, nil, Digests{}); err == nil {
		t.Fatal("nil recipient accepted")
	}
	if _, err := Restore(root, []byte("x"), nil, Digests{}); err == nil {
		t.Fatal("nil identity accepted")
	}
}

func readRoot(root *os.Root) ([]os.DirEntry, error) {
	d, err := root.Open(".")
	if err != nil {
		return nil, err
	}
	defer d.Close()
	return d.ReadDir(-1)
}
