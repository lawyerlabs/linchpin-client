package backup

import (
	"bytes"
	"crypto/sha256"
	"errors"
	"os"
	"reflect"
	"strings"
	"testing"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// sealedArchive builds a synthetic source and returns a ciphertext that
// verifies against its manifest.
func sealedArchive(t *testing.T) ([]byte, *age.X25519Identity, snapshot.Manifest, map[string][]byte) {
	t.Helper()
	src, _, id, m, values := captureFixture(t)
	archive, err := snapshot.SealManifest(src, id.Recipient(), m)
	if err != nil {
		t.Fatal(err)
	}
	return archive, id, m, values
}

func openTarget(t *testing.T) *os.Root {
	t.Helper()
	target, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { target.Close() })
	return target
}

// assertSingleEntry pins that target holds exactly one entry with the given
// name and bytes, so a failed restore can be shown to have changed nothing.
func assertSingleEntry(t *testing.T, target *os.Root, name string, want []byte) {
	t.Helper()
	entries, err := readDir(target)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 || entries[0].Name() != name {
		t.Fatalf("target changed: %v", entries)
	}
	got, err := target.ReadFile(name)
	if err != nil || !bytes.Equal(got, want) {
		t.Fatalf("target data changed: %v", err)
	}
}

func TestRestoreWritesManifestEntries(t *testing.T) {
	archive, id, m, values := sealedArchive(t)
	target := openTarget(t)
	if err := Restore(archive, id, m, target); err != nil {
		t.Fatal(err)
	}
	for _, name := range m.Names {
		got, err := target.ReadFile(name)
		if err != nil || !bytes.Equal(got, values[name]) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	if entries, err := readDir(target); err != nil || len(entries) != len(m.Names) {
		t.Fatalf("target does not hold exactly the manifest entries: %v %v", entries, err)
	}
}

// retainedDirs lists the retained generation directories under target.
func retainedDirs(t *testing.T, target *os.Root) []string {
	t.Helper()
	entries, err := readDir(target)
	if err != nil {
		t.Fatal(err)
	}
	var dirs []string
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), retainedPrefix) {
			dirs = append(dirs, entry.Name())
		}
	}
	return dirs
}

func TestRestoreKeepsEveryPreviousGeneration(t *testing.T) {
	archive, id, m, values := sealedArchive(t)
	target := openTarget(t)
	name := m.Names[0]
	original := []byte("original live data")
	if err := target.WriteFile(name, original, 0600); err != nil {
		t.Fatal(err)
	}
	if err := Restore(archive, id, m, target); err != nil {
		t.Fatal(err)
	}
	// Change the live entry so the second restore displaces different bytes.
	current := []byte("data written after the first restore")
	if err := target.WriteFile(name, current, 0600); err != nil {
		t.Fatal(err)
	}
	if err := Restore(archive, id, m, target); err != nil {
		t.Fatal(err)
	}
	got, err := target.ReadFile(name)
	if err != nil || !bytes.Equal(got, values[name]) {
		t.Fatalf("entry not restored: %v", err)
	}
	kept := map[string]bool{}
	for _, dir := range retainedDirs(t, target) {
		data, err := target.ReadFile(dir + "/" + name)
		if err == nil {
			kept[string(data)] = true
		}
		if _, err := target.Lstat(dir + "/" + pendingMarker); err == nil {
			t.Fatalf("%s still marked pending after success", dir)
		}
	}
	if !kept[string(original)] || !kept[string(current)] {
		t.Fatalf("a retained generation was lost: %v", kept)
	}
}

// liveSnapshot reads every non-reserved entry of target.
func liveSnapshot(t *testing.T, target *os.Root) map[string]string {
	t.Helper()
	entries, err := readDir(target)
	if err != nil {
		t.Fatal(err)
	}
	live := map[string]string{}
	for _, entry := range entries {
		if reserved(entry.Name()) {
			continue
		}
		data, err := target.ReadFile(entry.Name())
		if err != nil {
			t.Fatal(err)
		}
		live[entry.Name()] = string(data)
	}
	return live
}

func TestFailureDuringSwapRollsBack(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	// Fail after each possible rename: two live entries move aside, then the
	// manifest entries are installed.
	for failAt := 1; failAt <= 2+len(m.Names); failAt++ {
		target := openTarget(t)
		for name, data := range map[string]string{m.Names[0]: "live one", "unlisted": "live two"} {
			if err := target.WriteFile(name, []byte(data), 0600); err != nil {
				t.Fatal(err)
			}
		}
		before := liveSnapshot(t, target)
		hook := restoreHooks{afterRename: func(done int) error {
			if done == failAt {
				return os.ErrClosed
			}
			return nil
		}}
		if err := restore(hook, archive, id, m, target); err == nil {
			t.Fatalf("failure after rename %d reported success", failAt)
		}
		if after := liveSnapshot(t, target); !reflect.DeepEqual(before, after) {
			t.Fatalf("failure after rename %d changed live data: %v -> %v", failAt, before, after)
		}
		entries, _ := readDir(target)
		if len(entries) != len(before) {
			t.Fatalf("failure after rename %d left restore debris: %v", failAt, entries)
		}
		// A completed rollback does not block the next restore.
		if err := Restore(archive, id, m, target); err != nil {
			t.Fatalf("restore after rollback at %d: %v", failAt, err)
		}
	}
}

func TestIncompleteRestoreBlocksRetry(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	target := openTarget(t)
	// Simulate a process that stopped mid-swap: the marker was never cleared.
	if err := target.Mkdir(retainedPrefix+"stopped", 0700); err != nil {
		t.Fatal(err)
	}
	if err := target.WriteFile(retainedPrefix+"stopped/"+pendingMarker, nil, 0600); err != nil {
		t.Fatal(err)
	}
	before := liveSnapshot(t, target)
	if err := Restore(archive, id, m, target); !errors.Is(err, ErrRestorePending) {
		t.Fatalf("incomplete restore not refused: %v", err)
	}
	if after := liveSnapshot(t, target); !reflect.DeepEqual(before, after) {
		t.Fatal("refused restore changed live data")
	}
}

func TestRestoreWrongKeyLeavesTargetUnchanged(t *testing.T) {
	archive, _, m, _ := sealedArchive(t)
	wrong, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	target := openTarget(t)
	original := []byte("current target data")
	name := m.Names[0]
	if err := target.WriteFile(name, original, 0600); err != nil {
		t.Fatal(err)
	}
	if err := Restore(archive, wrong, m, target); err == nil {
		t.Fatal("wrong key accepted")
	}
	assertSingleEntry(t, target, name, original)
}

func TestRestoreCorruptedArchiveLeavesTargetUnchanged(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	corrupted := bytes.Clone(archive)
	corrupted[len(corrupted)/2] ^= 1
	target := openTarget(t)
	original := []byte("current target data")
	name := m.Names[0]
	if err := target.WriteFile(name, original, 0600); err != nil {
		t.Fatal(err)
	}
	if err := Restore(corrupted, id, m, target); err == nil {
		t.Fatal("corrupted archive accepted")
	}
	assertSingleEntry(t, target, name, original)
}

func TestInterruptedRestoreLeavesTargetUnchanged(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	target := openTarget(t)
	original := []byte("current target data")
	name := m.Names[0]
	if err := target.WriteFile(name, original, 0600); err != nil {
		t.Fatal(err)
	}
	err := restore(restoreHooks{beforeSwap: func() error { return os.ErrClosed }}, archive, id, m, target)
	if err == nil {
		t.Fatal("interrupted restore reported success")
	}
	assertSingleEntry(t, target, name, original)
}

func TestRestoreRefusesMissingInput(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	if err := Restore(archive, nil, m, openTarget(t)); err == nil {
		t.Fatal("nil identity accepted")
	}
	if err := Restore(archive, id, m, nil); err == nil {
		t.Fatal("nil target accepted")
	}
}

func TestRestoreRejectsReservedNames(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	target := openTarget(t)
	original := []byte("current target data")
	name := m.Names[0]
	if err := target.WriteFile(name, original, 0600); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{retainedPrefix + "x", scratchPrefix + "x", pendingMarker} {
		colliding := snapshot.Manifest{
			Names:   append([]string{bad}, m.Names...),
			Digests: append([][sha256.Size]byte{m.Digests[0]}, m.Digests...),
		}
		if err := Restore(archive, id, colliding, target); err == nil {
			t.Fatalf("accepted reserved manifest name %q", bad)
		}
		assertSingleEntry(t, target, name, original)
	}
}

func TestRestoreRetainsForeignScratchEntry(t *testing.T) {
	archive, id, m, _ := sealedArchive(t)
	target := openTarget(t)
	foreign := scratchPrefix + "caller-data"
	if err := target.WriteFile(foreign, []byte("not ours"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := Restore(archive, id, m, target); err != nil {
		t.Fatal(err)
	}
	if _, err := target.Lstat(foreign); err == nil {
		t.Fatal("foreign scratch entry left among live entries")
	}
	found := false
	for _, dir := range retainedDirs(t, target) {
		if data, err := target.ReadFile(dir + "/" + foreign); err == nil && string(data) == "not ours" {
			found = true
		}
	}
	if !found {
		t.Fatal("foreign scratch entry was not retained")
	}
}

func TestFailureAfterCommitIsReportedAsCommitted(t *testing.T) {
	archive, id, m, values := sealedArchive(t)
	target := openTarget(t)
	if err := target.WriteFile(m.Names[0], []byte("old"), 0600); err != nil {
		t.Fatal(err)
	}
	hook := restoreHooks{afterCommit: func() error { return os.ErrClosed }}
	err := restore(hook, archive, id, m, target)
	if !errors.Is(err, ErrRestoreCommitted) {
		t.Fatalf("post-commit failure not reported as committed: %v", err)
	}
	got, readErr := target.ReadFile(m.Names[0])
	if readErr != nil || !bytes.Equal(got, values[m.Names[0]]) {
		t.Fatal("committed restore did not leave the restored entry live")
	}
	// The marker was never cleared, so a later restore must refuse.
	if err := Restore(archive, id, m, target); !errors.Is(err, ErrRestorePending) {
		t.Fatalf("uncleared marker did not block retry: %v", err)
	}
}

func TestCleanupFailureAfterCommitIsReportedAsCommitted(t *testing.T) {
	archive, id, m, values := sealedArchive(t)
	target := openTarget(t)
	hook := restoreHooks{cleanup: func() error { return os.ErrClosed }}
	if err := restore(hook, archive, id, m, target); !errors.Is(err, ErrRestoreCommitted) {
		t.Fatalf("post-commit cleanup failure not reported as committed: %v", err)
	}
	got, err := target.ReadFile(m.Names[0])
	if err != nil || !bytes.Equal(got, values[m.Names[0]]) {
		t.Fatal("restored entry not live")
	}
}
