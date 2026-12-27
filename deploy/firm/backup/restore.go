package backup

import (
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"strings"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// Reserved target names. Each restore retains everything it displaces in its
// own fresh "<retainedPrefix><random>" directory; a pending marker inside it
// stays until the restore has either finished or been fully rolled back.
const (
	retainedPrefix = ".previous-"
	scratchPrefix  = ".scratch-"
	pendingMarker  = ".restore-pending"
)

// ErrRestorePending means an earlier restore neither finished nor rolled back;
// its retained directory still holds the pending marker. An operator must
// resolve it from that directory before another restore may run.
var ErrRestorePending = errors.New("backup: an earlier restore is incomplete")

// ErrRestoreCommitted wraps an error that happened after the swap committed:
// the manifest entries are live, but clearing the pending marker or syncing it
// may not be durable. Later restores may refuse with ErrRestorePending.
var ErrRestoreCommitted = errors.New("backup: restore applied, but finishing it failed")

// Restore authenticates ciphertext and checks it against the manifest with a
// full offline scratch restore under target, and only then replaces target's
// contents with the manifest entries by rename. Every entry it displaces is
// moved into a new retained directory, never deleted or overwritten, and
// earlier retained directories are left untouched.
//
// When Restore returns an error that does not wrap ErrRestoreCommitted,
// target's live entries are as they were: a failure before the swap changes
// nothing, and a failure during the swap is rolled back. If the rollback itself
// fails, or the process stops mid-swap, the pending marker remains (and an
// incomplete rollback keeps the scratch directory) and every later Restore
// refuses with ErrRestorePending. The caller must own target exclusively: stop every writer
// and serialize restores; os.Root confines paths but does not lock.
func Restore(ciphertext []byte, identity *age.X25519Identity, m snapshot.Manifest, target *os.Root) error {
	return restore(restoreHooks{}, ciphertext, identity, m, target)
}

// restoreHooks lets a test interrupt a restore before the swap, fail it after
// a given number of swap renames, or fail it after the swap committed.
type restoreHooks struct {
	beforeSwap  func() error
	afterRename func(done int) error
	afterCommit func() error
	// cleanup fails the final scratch removal.
	cleanup func() error
}

func restore(h restoreHooks, ciphertext []byte, identity *age.X25519Identity, m snapshot.Manifest, target *os.Root) (result error) {
	keepScratch, committed := false, false
	if target == nil || identity == nil {
		return errors.New("missing input")
	}
	for _, name := range m.Names {
		for _, part := range strings.Split(name, "/") {
			if reserved(part) {
				return fmt.Errorf("manifest entry %q uses a reserved restore name", name)
			}
		}
	}
	if err := refusePending(target); err != nil {
		return err
	}
	// Authenticate and digest-check everything before target is touched; the
	// scratch restore writes nothing until both succeed.
	scratch, err := snapshot.RestoreManifest(target, ciphertext, identity, m)
	if err != nil {
		return err
	}
	defer func() {
		// Drop the scratch restore, unless an incomplete rollback left entries
		// in it that an operator needs for manual recovery.
		if keepScratch {
			return
		}
		err := target.RemoveAll(scratch)
		if h.cleanup != nil {
			err = errors.Join(err, h.cleanup())
		}
		if err != nil {
			if committed && !errors.Is(result, ErrRestoreCommitted) {
				err = fmt.Errorf("%w: %w", ErrRestoreCommitted, err)
			}
			result = errors.Join(result, err)
		}
	}()
	if h.beforeSwap != nil {
		if err := h.beforeSwap(); err != nil {
			return err
		}
	}
	retained, err := newRetainedDir(target)
	if err != nil {
		return err
	}
	entries, err := readDir(target)
	if err != nil {
		return errors.Join(err, abandon(target, retained))
	}
	var moved, installed, createdDirs []string
	// step renames one entry and records it for rollback before the test hook runs.
	step := func(from, to string, done *[]string, name string) error {
		if err := target.Rename(from, to); err != nil {
			return err
		}
		*done = append(*done, name)
		if h.afterRename != nil {
			return h.afterRename(len(moved) + len(installed))
		}
		return nil
	}
	swap := func() error {
		for _, entry := range entries {
			name := entry.Name()
			// Earlier generations stay put: ".previous-" names are reserved for
			// this library. Any other entry, including a foreign ".scratch-"
			// one, is displaced and retained.
			if name == scratch || strings.HasPrefix(name, retainedPrefix) {
				continue
			}
			// The retained directory is new, so this rename cannot replace anything.
			if err := step(name, retained+"/"+name, &moved, name); err != nil {
				return err
			}
		}
		// Create parent folders 0700 for nested installs (displaced
		// top-level folders were already moved aside).
		seenDir := map[string]bool{}
		for _, name := range m.Names {
			parts := strings.Split(name, "/")
			for depth := 1; depth < len(parts); depth++ {
				p := strings.Join(parts[:depth], "/")
				if seenDir[p] {
					continue
				}
				seenDir[p] = true
				if err := target.Mkdir(p, 0700); err != nil {
					return err
				}
				createdDirs = append(createdDirs, p)
			}
		}
		for _, name := range m.Names {
			if err := step(scratch+"/"+name, name, &installed, name); err != nil {
				return err
			}
		}
		// Sync every created folder, then the target root, so nested
		// installs are durable.
		for _, dir := range createdDirs {
			if err := syncPath(target, dir); err != nil {
				return err
			}
		}
		return syncDir(target)
	}
	if err := swap(); err != nil {
		if rbErr := rollback(target, scratch, retained, moved, installed, createdDirs); rbErr != nil {
			keepScratch = true
			return errors.Join(err, fmt.Errorf("%w; staged entries kept in %s", rbErr, scratch))
		}
		return err
	}
	committed = true
	// Committed: the swap is durable. Clearing the marker is the last step; if
	// it fails the marker may stay and later restores refuse, which is safe.
	finish := func() error {
		if h.afterCommit != nil {
			if err := h.afterCommit(); err != nil {
				return err
			}
		}
		if len(moved) == 0 {
			// Nothing was displaced, so keep no empty generation.
			return abandon(target, retained)
		}
		return errors.Join(target.Remove(retained+"/"+pendingMarker), syncPath(target, retained))
	}
	if err := finish(); err != nil {
		return fmt.Errorf("%w: %w", ErrRestoreCommitted, err)
	}
	return nil
}

// rollback undoes a partial swap in reverse: installed entries go back into
// scratch, displaced entries return to their names. Only a complete rollback
// clears the pending marker and removes the then-empty retained directory.
func rollback(target *os.Root, scratch, retained string, moved, installed, createdDirs []string) error {
	for i := len(installed) - 1; i >= 0; i-- {
		if err := target.Rename(installed[i], scratch+"/"+installed[i]); err != nil {
			return fmt.Errorf("rollback incomplete; see %s: %w", retained, err)
		}
	}
	for i := len(createdDirs) - 1; i >= 0; i-- {
		if err := target.Remove(createdDirs[i]); err != nil {
			return fmt.Errorf("rollback incomplete; see %s: %w", retained, err)
		}
	}
	for i := len(moved) - 1; i >= 0; i-- {
		if err := target.Rename(retained+"/"+moved[i], moved[i]); err != nil {
			return fmt.Errorf("rollback incomplete; see %s: %w", retained, err)
		}
	}
	return abandon(target, retained)
}

// abandon removes a retained directory that holds nothing but its marker.
func abandon(target *os.Root, retained string) error {
	if err := target.Remove(retained + "/" + pendingMarker); err != nil {
		return err
	}
	return errors.Join(target.Remove(retained), syncDir(target))
}

// syncPath syncs the directory name inside root.
func syncPath(root *os.Root, name string) error {
	d, err := root.Open(name)
	if err != nil {
		return err
	}
	return errors.Join(d.Sync(), d.Close())
}

// newRetainedDir creates a fresh retained directory holding the pending marker.
func newRetainedDir(target *os.Root) (string, error) {
	var random [16]byte
	if _, err := rand.Read(random[:]); err != nil {
		return "", err
	}
	dir := retainedPrefix + hex.EncodeToString(random[:])
	if err := target.Mkdir(dir, 0700); err != nil {
		return "", err
	}
	f, err := target.OpenFile(dir+"/"+pendingMarker, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return "", errors.Join(err, target.Remove(dir))
	}
	// Sync the marker, the directory holding it and target, so a crash after
	// any swap rename cannot lose the marker.
	if err := errors.Join(f.Sync(), f.Close(), syncPath(target, dir), syncDir(target)); err != nil {
		return "", errors.Join(err, target.Remove(dir+"/"+pendingMarker), target.Remove(dir))
	}
	return dir, nil
}

// refusePending fails while any retained directory still holds a pending marker.
func refusePending(target *os.Root) error {
	entries, err := readDir(target)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if !strings.HasPrefix(entry.Name(), retainedPrefix) {
			continue
		}
		if _, err := target.Lstat(entry.Name() + "/" + pendingMarker); err == nil {
			return ErrRestorePending
		} else if !errors.Is(err, os.ErrNotExist) {
			return err
		}
	}
	return nil
}

func reserved(name string) bool {
	return strings.HasPrefix(name, retainedPrefix) || strings.HasPrefix(name, scratchPrefix) || name == pendingMarker
}
