package snapshot

import (
	"bytes"
	"crypto/sha256"
	"os"
	"testing"

	"filippo.io/age"
)

func manifestFixture(t *testing.T) (*os.Root, *age.X25519Identity, Manifest, map[string][]byte) {
	t.Helper()
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { root.Close() })
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	values := map[string][]byte{
		"share.sqlite":     []byte("synthetic sqlite pages"),
		"share.sqlite-wal": []byte("synthetic write-ahead log"),
		"stack-secret":     []byte("synthetic stack secret"),
	}
	var m Manifest
	for _, name := range []string{"share.sqlite", "share.sqlite-wal", "stack-secret"} {
		if err := root.WriteFile(name, values[name], 0600); err != nil {
			t.Fatal(err)
		}
		m.Names = append(m.Names, name)
		m.Digests = append(m.Digests, sha256.Sum256(values[name]))
	}
	return root, id, m, values
}

func TestSealManifestRoundTrip(t *testing.T) {
	root, id, m, values := manifestFixture(t)
	ciphertext, err := SealManifest(root, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	if err := VerifyManifest(root, ciphertext, id, m); err != nil {
		t.Fatal(err)
	}
	dest, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer dest.Close()
	dir, err := RestoreManifest(dest, ciphertext, id, m)
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range m.Names {
		got, err := dest.ReadFile(dir + "/" + name)
		if err != nil || !bytes.Equal(got, values[name]) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	if entries, err := readRoot(dest); err != nil || len(entries) != 1 {
		t.Fatalf("restore left scratch files: %v %v", entries, err)
	}
}

func TestSealManifestRefusesWriteDuringCapture(t *testing.T) {
	root, id, m, _ := manifestFixture(t)
	// Rewrite an already-read entry with longer content, as a still-running
	// writer would. The post-read re-check must refuse rather than seal the
	// changed mix. The replacement is a different length so the size check
	// catches it: a same-length rewrite is caught only by mtime, which is too
	// coarse on some filesystems to test deterministically.
	_, err := seal(root, id.Recipient(), m.Names, m.Digests, func(name string) error {
		if name == "share.sqlite" {
			return root.WriteFile("share.sqlite", []byte("changed during capture, now longer"), 0600)
		}
		return nil
	})
	if err == nil {
		t.Fatal("sealed a source changed during capture")
	}
}

func TestSealManifestRejectsInvalidManifest(t *testing.T) {
	root, id, m, _ := manifestFixture(t)
	cases := map[string]Manifest{
		"empty":         {Names: nil, Digests: nil},
		"duplicate":     {Names: []string{"share.sqlite", "share.sqlite"}, Digests: [][sha256.Size]byte{m.Digests[0], m.Digests[0]}},
		"separator":     {Names: []string{"a/b"}, Digests: [][sha256.Size]byte{m.Digests[0]}},
		"digest count":  {Names: []string{"share.sqlite"}, Digests: nil},
		"unknown entry": {Names: []string{"missing"}, Digests: [][sha256.Size]byte{m.Digests[0]}},
	}
	for name, manifest := range cases {
		t.Run(name, func(t *testing.T) {
			if _, err := SealManifest(root, id.Recipient(), manifest); err == nil {
				t.Fatal("accepted invalid manifest")
			}
		})
	}
}

func TestRestoreManifestRejectsInvalidNames(t *testing.T) {
	root, id, m, _ := manifestFixture(t)
	ciphertext, err := SealManifest(root, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	dest, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer dest.Close()
	for _, bad := range []string{"../x", "a/b", "nul\x00", m.Names[0]} {
		names := append([]string{bad}, m.Names...)
		digests := append([][sha256.Size]byte{m.Digests[0]}, m.Digests...)
		if _, err := RestoreManifest(dest, ciphertext, id, Manifest{Names: names, Digests: digests}); err == nil {
			t.Fatalf("restored with invalid name %q", bad)
		}
	}
	if entries, err := readRoot(dest); err != nil || len(entries) != 0 {
		t.Fatalf("rejected restore left files: %v %v", entries, err)
	}
}
