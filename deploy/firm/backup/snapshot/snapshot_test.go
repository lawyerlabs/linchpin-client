package snapshot

import (
	"bytes"
	"crypto/sha256"
	"os"
	"testing"

	"filippo.io/age"
)

func setup(t *testing.T) (*os.Root, *age.X25519Identity, Digests, map[string][]byte) {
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
	values := map[string][]byte{"auth": []byte("synthetic auth"), "share": []byte("synthetic share"), "stack": []byte("synthetic stack")}
	var sums Digests
	for i, name := range roleNames {
		if err := root.WriteFile(name, values[name], 0600); err != nil {
			t.Fatal(err)
		}
		sums[i] = sha256.Sum256(values[name])
	}
	return root, id, sums, values
}

func TestRoundTripAndAuthentication(t *testing.T) {
	source, id, sums, values := setup(t)
	encrypted, err := Seal(source, id.Recipient(), sums)
	if err != nil {
		t.Fatal(err)
	}
	dest, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer dest.Close()
	dir, err := Restore(dest, encrypted, id, sums)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range values {
		got, err := dest.ReadFile(dir + "/" + name)
		if err != nil || !bytes.Equal(got, want) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	wrong, _ := age.GenerateX25519Identity()
	bad := append([]byte(nil), encrypted...)
	bad[len(bad)-1] ^= 1
	for _, tc := range []struct {
		data     []byte
		identity *age.X25519Identity
		digests  Digests
	}{{bad, id, sums}, {encrypted, wrong, sums}, {append(append([]byte(nil), encrypted...), 0), id, sums}, {encrypted[:len(encrypted)-1], id, sums}, {encrypted, id, Digests{}}} {
		if _, err := Restore(dest, tc.data, tc.identity, tc.digests); err == nil {
			t.Fatal("accepted invalid archive")
		}
	}
}

func TestSourceChecks(t *testing.T) {
	for _, mode := range []string{"changed", "missing", "extra", "symlink", "hardlink"} {
		t.Run(mode, func(t *testing.T) {
			root, id, sums, _ := setup(t)
			switch mode {
			case "changed":
				root.WriteFile("auth", []byte("changed"), 0600)
			case "missing":
				root.Remove("auth")
			case "extra":
				root.WriteFile("extra", nil, 0600)
			case "symlink":
				root.Remove("auth")
				root.Symlink("share", "auth")
			case "hardlink":
				root.Remove("auth")
				root.Link("share", "auth")
			}
			if _, err := Seal(root, id.Recipient(), sums); err == nil {
				t.Fatal("accepted invalid source")
			}
		})
	}
}
