package snapshot

import (
	"bytes"
	"crypto/sha256"
	"os"
	"path/filepath"
	"testing"

	"filippo.io/age"
)

func nestedSource(t *testing.T) (*os.Root, Manifest, map[string][]byte) {
	t.Helper()
	dir := t.TempDir()
	values := map[string][]byte{
		"plugins.sqlite":      []byte("synthetic db"),
		"module-receipt":      []byte("synthetic receipt"),
		"plugin-keys/aaa-bbb": []byte("fake-key-one"),
		"plugin-keys/ccc-ddd": []byte("fake-key-two"),
	}
	names := []string{"plugins.sqlite", "module-receipt", "plugin-keys/aaa-bbb", "plugin-keys/ccc-ddd"}
	for _, n := range names {
		p := filepath.Join(dir, filepath.FromSlash(n))
		if err := os.MkdirAll(filepath.Dir(p), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, values[n], 0600); err != nil {
			t.Fatal(err)
		}
	}
	var m Manifest
	m.Names = names
	for _, n := range names {
		m.Digests = append(m.Digests, sha256.Sum256(values[n]))
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { root.Close() })
	return root, m, values
}

func TestNestedSealRestoreRoundTripAndModes(t *testing.T) {
	src, m, values := nestedSource(t)
	id, _ := age.GenerateX25519Identity()
	ct, err := SealManifest(src, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	out, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	dir, err := RestoreManifest(out, ct, id, m)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range values {
		got, err := out.ReadFile(dir + "/" + name)
		if err != nil || !bytes.Equal(got, want) {
			t.Fatalf("%s: %v", name, err)
		}
		info, err := out.Lstat(dir + "/plugin-keys")
		if err != nil || info.Mode().Perm() != 0700 {
			t.Fatalf("folder mode: %v %v", info, err)
		}
	}
	if err := VerifyManifest(out, ct, id, m); err != nil {
		t.Fatal(err)
	}
}

func TestValidateNames(t *testing.T) {
	for _, good := range [][]string{{"a"}, {"a", "b/c", "b/d/e"}, {"a", "ab/c"}, {"a.b/c", "a"}, {"b/a", "a"}} {
		if err := validateNames(good); err != nil {
			t.Errorf("refused %q: %v", good, err)
		}
	}
	for _, bad := range [][]string{
		{""}, {"/abs"}, {"a/"}, {"a//b"}, {"a/./b"}, {"a/../b"}, {".."}, {`a\b`}, {"a\x00b"},
		{"a", "a"}, {"a", "a/b"}, {"a/b/c", "a"}, {"a/b/c", "a/b"},
	} {
		if err := validateNames(bad); err == nil {
			t.Errorf("accepted %q", bad)
		}
	}
}

// Every other input is valid here, so only the name check can refuse.
func TestRestoreRejectsAuthenticatedBadName(t *testing.T) {
	id, _ := age.GenerateX25519Identity()
	for name, ok := range map[string]bool{"d/k": true, "d/../k": false, "d//k": false, "/d/k": false} {
		if _, err := restoreOne(t, id, headerV2, name); (err == nil) != ok {
			t.Errorf("%q: %v", name, err)
		}
	}
}

// New captures refuse reserved names. An older v1 archive that holds one still verifies.
func TestReservedNames(t *testing.T) {
	id, _ := age.GenerateX25519Identity()
	for name, ok := range map[string]bool{
		"plain": true, "d/plain": true, ".scratch-x": false, "d/.restore-pending": false, ".previous-x/k": false,
	} {
		src, err := os.OpenRoot(t.TempDir())
		if err != nil {
			t.Fatal(err)
		}
		if err := src.MkdirAll(filepath.Dir(name), 0700); err != nil {
			t.Fatal(err)
		}
		if err := src.WriteFile(name, []byte("v"), 0600); err != nil {
			t.Fatal(err)
		}
		m := Manifest{Names: []string{name}, Digests: [][sha256.Size]byte{sha256.Sum256([]byte("v"))}}
		if _, err := SealManifest(src, id.Recipient(), m); (err == nil) != ok {
			t.Errorf("%q: %v", name, err)
		}
		src.Close()
	}
	if _, err := restoreOne(t, id, header, ".scratch-config"); err != nil {
		t.Errorf("older v1 archive refused: %v", err)
	}
}

// restoreOne restores an authenticated archive that holds one entry with value "v".
func restoreOne(t *testing.T, id *age.X25519Identity, header, name string) (string, error) {
	t.Helper()
	var ct bytes.Buffer
	w, err := age.Encrypt(&ct, id.Recipient())
	if err != nil {
		t.Fatal(err)
	}
	if _, err := w.Write([]byte(header + name + "\x00\x00\x00\x00\x01v")); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	out, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	return RestoreManifest(out, ct.Bytes(), id, Manifest{Names: []string{name}, Digests: [][sha256.Size]byte{sha256.Sum256([]byte("v"))}})
}

func TestNestedSealRejectsExtraNestedEntry(t *testing.T) {
	src, m, _ := nestedSource(t)
	id, _ := age.GenerateX25519Identity()
	// Extra nested file not in manifest.
	if err := src.WriteFile("plugin-keys/extra", []byte("x"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := SealManifest(src, id.Recipient(), m); err == nil {
		t.Fatal("extra nested entry accepted")
	}
	if err := src.Remove("plugin-keys/extra"); err != nil {
		t.Fatal(err)
	}
	if _, err := SealManifest(src, id.Recipient(), m); err != nil {
		t.Fatalf("clean nested source rejected: %v", err)
	}
}

// A shallow entry listed before a deeper one shares a parent folder; cleanup
// must not try to remove that parent first.
func TestNestedVerifyCleansUpMixedDepths(t *testing.T) {
	src, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer src.Close()
	if err := src.MkdirAll("a/b", 0700); err != nil {
		t.Fatal(err)
	}
	m := Manifest{Names: []string{"a/x", "a/b/y"}}
	for _, n := range m.Names {
		if err := src.WriteFile(n, []byte(n), 0600); err != nil {
			t.Fatal(err)
		}
		m.Digests = append(m.Digests, sha256.Sum256([]byte(n)))
	}
	id, _ := age.GenerateX25519Identity()
	ct, err := SealManifest(src, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	out, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	if err := VerifyManifest(out, ct, id, m); err != nil {
		t.Fatal(err)
	}
	if left, err := os.ReadDir(dir); err != nil || len(left) != 0 {
		t.Fatalf("scratch left behind: %v %v", left, err)
	}
}

func TestNestedSealRejectsUnsafeSource(t *testing.T) {
	for name, change := range map[string]func(dir string) error{
		"missing entry": func(dir string) error { return os.Remove(filepath.Join(dir, "plugin-keys/aaa-bbb")) },
		"empty folder":  func(dir string) error { return os.Mkdir(filepath.Join(dir, "plugin-keys/empty"), 0700) },
		"file link": func(dir string) error {
			p := filepath.Join(dir, "plugin-keys/aaa-bbb")
			if err := os.Rename(p, filepath.Join(filepath.Dir(dir), "outside")); err != nil {
				return err
			}
			return os.Symlink(filepath.Join(filepath.Dir(dir), "outside"), p)
		},
		"folder link": func(dir string) error {
			if err := os.Rename(filepath.Join(dir, "plugin-keys"), filepath.Join(filepath.Dir(dir), "keys")); err != nil {
				return err
			}
			return os.Symlink(filepath.Join(filepath.Dir(dir), "keys"), filepath.Join(dir, "plugin-keys"))
		},
		"hard link": func(dir string) error {
			return os.Link(filepath.Join(dir, "plugin-keys/aaa-bbb"), filepath.Join(filepath.Dir(dir), "second"))
		},
	} {
		t.Run(name, func(t *testing.T) {
			src, m, _ := nestedSource(t)
			id, _ := age.GenerateX25519Identity()
			if _, err := SealManifest(src, id.Recipient(), m); err != nil {
				t.Fatalf("unchanged source refused: %v", err)
			}
			if err := change(src.Name()); err != nil {
				t.Fatal(err)
			}
			if _, err := SealManifest(src, id.Recipient(), m); err == nil {
				t.Fatal("accepted")
			}
		})
	}
}

// The header version must match the manifest, in both directions.
func TestHeaderVersionMustMatchManifest(t *testing.T) {
	id, _ := age.GenerateX25519Identity()
	for _, tc := range []struct {
		name, header string
		ok           bool
	}{{"k", header, true}, {"k", headerV2, false}, {"d/k", headerV2, true}, {"d/k", header, false}} {
		if _, err := restoreOne(t, id, tc.header, tc.name); (err == nil) != tc.ok {
			t.Fatalf("%q with %q: %v", tc.name, tc.header, err)
		}
	}
}
