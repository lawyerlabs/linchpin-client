package backup

import (
	"crypto/sha256"
	"os"
	"path/filepath"
	"testing"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// The two firm settings files go through capture and restore unchanged.
func TestFirmSettingsCaptureAndRestore(t *testing.T) {
	src, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { src.Close() })
	dst, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { dst.Close() })
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	values := map[string][]byte{
		"firm-settings/firm-settings.bin": []byte("synthetic sealed firm settings"),
		"firm-settings/firm.key":          []byte("synthetic 32-byte firm key material"),
	}
	var m snapshot.Manifest
	for _, name := range []string{"firm-settings/firm-settings.bin", "firm-settings/firm.key"} {
		if err := src.MkdirAll(filepath.Dir(name), 0700); err != nil {
			t.Fatal(err)
		}
		if err := src.WriteFile(name, values[name], 0600); err != nil {
			t.Fatal(err)
		}
		m.Names = append(m.Names, name)
		m.Digests = append(m.Digests, sha256.Sum256(values[name]))
	}
	evidence, err := Capture(src, dst, id.Recipient(), id, m)
	if err != nil {
		t.Fatal(err)
	}
	archive, err := dst.ReadFile(evidence.Archive)
	if err != nil {
		t.Fatal(err)
	}
	scratch, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { scratch.Close() })
	dir, err := snapshot.RestoreManifest(scratch, archive, id, m)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range values {
		got, err := scratch.ReadFile(filepath.Join(dir, name))
		if err != nil || string(got) != string(want) {
			t.Fatalf("restored %s mismatch: %v", name, err)
		}
	}
}
