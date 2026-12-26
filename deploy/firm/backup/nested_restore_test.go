package backup

import (
	"bytes"
	"crypto/sha256"
	"os"
	"reflect"
	"testing"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

func nestedArchive(t *testing.T) ([]byte, *age.X25519Identity, snapshot.Manifest, map[string][]byte) {
	t.Helper()
	src := openTarget(t)
	values := map[string][]byte{
		"plugins.sqlite":      []byte("synthetic db"),
		"module-receipt":      []byte("synthetic receipt"),
		"plugin-keys/aaa-bbb": []byte("fake-key-one"),
		"plugin-keys/ccc-ddd": []byte("fake-key-two"),
	}
	if err := src.Mkdir("plugin-keys", 0700); err != nil {
		t.Fatal(err)
	}
	names := []string{"plugins.sqlite", "module-receipt", "plugin-keys/aaa-bbb", "plugin-keys/ccc-ddd"}
	var m snapshot.Manifest
	m.Names = names
	for _, n := range names {
		if err := src.WriteFile(n, values[n], 0600); err != nil {
			t.Fatal(err)
		}
		m.Digests = append(m.Digests, sha256.Sum256(values[n]))
	}
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	ct, err := snapshot.SealManifest(src, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	return ct, id, m, values
}

func nestedLiveSnapshot(t *testing.T, target *os.Root) map[string]string {
	t.Helper()
	live := map[string]string{}
	for _, top := range []string{"plugins.sqlite", "module-receipt", "plugin-keys"} {
		if info, err := target.Lstat(top); err == nil && info.IsDir() {
			for _, n := range []string{"aaa-bbb", "ccc-ddd"} {
				if data, err := target.ReadFile(top + "/" + n); err == nil {
					live[top+"/"+n] = string(data)
				}
			}
		} else if data, err := target.ReadFile(top); err == nil {
			live[top] = string(data)
		}
	}
	return live
}

func TestNestedRestoreWritesTreeAndModes(t *testing.T) {
	ct, id, m, values := nestedArchive(t)
	target := openTarget(t)
	if err := Restore(ct, id, m, target); err != nil {
		t.Fatal(err)
	}
	for name, want := range values {
		got, err := target.ReadFile(name)
		if err != nil || !bytes.Equal(got, want) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	info, err := target.Lstat("plugin-keys")
	if err != nil || info.Mode().Perm() != 0700 {
		t.Fatalf("plugin-keys mode: %v %v", info, err)
	}
}

func TestNestedFailureDuringSwapRollsBack(t *testing.T) {
	ct, id, m, _ := nestedArchive(t)
	// Renames: 3 top-level live entries displaced, then 4 manifest entries.
	for failAt := 1; failAt <= 3+len(m.Names); failAt++ {
		target := openTarget(t)
		if err := target.Mkdir("plugin-keys", 0700); err != nil {
			t.Fatal(err)
		}
		if err := target.WriteFile("plugins.sqlite", []byte("live db"), 0600); err != nil {
			t.Fatal(err)
		}
		if err := target.WriteFile("plugin-keys/aaa-bbb", []byte("live key"), 0600); err != nil {
			t.Fatal(err)
		}
		if err := target.WriteFile("unlisted", []byte("live extra"), 0600); err != nil {
			t.Fatal(err)
		}
		before := nestedLiveSnapshot(t, target)
		hook := restoreHooks{afterRename: func(done int) error {
			if done == failAt {
				return os.ErrClosed
			}
			return nil
		}}
		if err := restore(hook, ct, id, m, target); err == nil {
			t.Fatalf("failure after rename %d reported success", failAt)
		}
		if after := nestedLiveSnapshot(t, target); !reflect.DeepEqual(before, after) {
			t.Fatalf("failure after rename %d changed live data: %v -> %v", failAt, before, after)
		}
		if _, err := target.Lstat("unlisted"); err != nil {
			t.Fatalf("failure after rename %d lost unlisted entry", failAt)
		}
		if err := Restore(ct, id, m, target); err != nil {
			t.Fatalf("restore after rollback at %d: %v", failAt, err)
		}
	}
}

func TestNestedNegativeCasesLeaveTargetUnchanged(t *testing.T) {
	ct, id, m, _ := nestedArchive(t)
	wrong, _ := age.GenerateX25519Identity()
	damaged := bytes.Clone(ct)
	damaged[len(damaged)/2] ^= 1
	missing := snapshot.Manifest{Names: m.Names[:len(m.Names)-1], Digests: m.Digests[:len(m.Digests)-1]}
	for name, tc := range map[string]struct {
		ct []byte
		id *age.X25519Identity
		m  snapshot.Manifest
	}{
		"wrong identity": {ct, wrong, m},
		"damaged":        {damaged, id, m},
		"missing key":    {ct, id, missing},
	} {
		t.Run(name, func(t *testing.T) {
			target := openTarget(t)
			if err := target.WriteFile("plugins.sqlite", []byte("live"), 0600); err != nil {
				t.Fatal(err)
			}
			if err := Restore(tc.ct, tc.id, tc.m, target); err == nil {
				t.Fatal("accepted")
			}
			assertSingleEntry(t, target, "plugins.sqlite", []byte("live"))
		})
	}
}
