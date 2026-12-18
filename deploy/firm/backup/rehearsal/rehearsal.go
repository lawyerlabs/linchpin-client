// Package rehearsal runs only a fixed synthetic, offline snapshot experiment.
package rehearsal

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"errors"
	"os"

	"filippo.io/age"
	"linchpin.local/firm-backup-fixture/snapshot"
)

// Result is in-memory evidence for one completed invocation, not a readiness
// assertion. It contains neither credentials nor filesystem paths.
type Result struct {
	Attempt       [16]byte
	ArchiveSHA256 [sha256.Size]byte
	FixtureSHA256 snapshot.Digests
}

var names = [...]string{"auth", "share", "stack"}
var fixture = [...]string{"synthetic auth fixture\n", "synthetic share fixture\n", "synthetic stack fixture\n"}

type testHooks struct {
	changeSource, corruptArchive bool
	afterCleanup                 func(string) error
}

// Run creates and removes its own private temporary fixture, generates an
// ephemeral identity, and verifies the exact in-memory ciphertext through a
// fresh scratch restore. It accepts no paths, credentials or source data.
// Any failure, including cleanup, returns zero evidence and an error.
func Run() (Result, error) { return run(testHooks{}) }

func run(h testHooks) (Result, error) { return create(h, nil) }

func create(h testHooks, retained *retainedState) (result Result, resultErr error) {
	// Do not return OS errors: they can contain private temporary paths.
	defer func() {
		if resultErr != nil {
			result = Result{}
			resultErr = errors.New("synthetic backup rehearsal failed")
		}
	}()
	path, err := os.MkdirTemp("", "linchpin-backup-rehearsal-")
	if err != nil {
		return Result{}, err
	}
	defer func() {
		cleanupErr := os.RemoveAll(path)
		if cleanupErr == nil && resultErr == nil && h.afterCleanup != nil {
			cleanupErr = h.afterCleanup(path)
		}
		resultErr = errors.Join(resultErr, cleanupErr)
	}()
	root, err := os.OpenRoot(path)
	if err != nil {
		return Result{}, err
	}
	defer func() { resultErr = errors.Join(resultErr, root.Close()) }()
	if err = root.Mkdir("source", 0700); err != nil {
		return Result{}, err
	}
	if err = root.Mkdir("scratch", 0700); err != nil {
		return Result{}, err
	}
	source, err := root.OpenRoot("source")
	if err != nil {
		return Result{}, err
	}
	defer func() { resultErr = errors.Join(resultErr, source.Close()) }()
	scratch, err := root.OpenRoot("scratch")
	if err != nil {
		return Result{}, err
	}
	defer func() { resultErr = errors.Join(resultErr, scratch.Close()) }()
	var sums snapshot.Digests
	for i, name := range names {
		data := []byte(fixture[i])
		sums[i] = sha256.Sum256(data)
		// WriteFile returns only after closing the file. No writer remains active.
		if err = source.WriteFile(name, data, 0600); err != nil {
			return Result{}, err
		}
	}
	if h.changeSource {
		if err = source.WriteFile("auth", []byte("changed"), 0600); err != nil {
			return Result{}, err
		}
	}
	id, err := age.GenerateX25519Identity()
	if err != nil {
		return Result{}, err
	}
	archive, err := snapshot.Seal(source, id.Recipient(), sums)
	if err != nil {
		return Result{}, err
	}
	if h.corruptArchive {
		archive[len(archive)-1] ^= 1
	}
	archiveHash := sha256.Sum256(archive)
	dir, err := snapshot.Restore(scratch, archive, id, sums)
	if err != nil {
		return Result{}, err
	}
	restored, err := scratch.OpenRoot(dir)
	if err != nil {
		return Result{}, err
	}
	err = verify(restored, sums)
	err = errors.Join(err, restored.Close())
	if err != nil {
		return Result{}, err
	}
	for _, name := range names {
		if err = scratch.Remove(dir + "/" + name); err != nil {
			return Result{}, err
		}
	}
	if err = scratch.Remove(dir); err != nil {
		return Result{}, err
	}
	var attempt [16]byte
	if _, err = rand.Read(attempt[:]); err != nil {
		return Result{}, err
	}
	result = Result{Attempt: attempt, ArchiveSHA256: archiveHash, FixtureSHA256: sums}
	if retained != nil {
		retained.archive, retained.identity, retained.result = archive, id, result
	}
	return result, nil
}

func verify(root *os.Root, sums snapshot.Digests) error {
	d, err := root.Open(".")
	if err != nil {
		return err
	}
	entries, err := d.ReadDir(-1)
	err = errors.Join(err, d.Close())
	if err != nil {
		return err
	}
	if len(entries) != len(names) {
		return errors.New("unexpected restored entries")
	}
	for i, name := range names {
		data, err := root.ReadFile(name)
		if err != nil {
			return err
		}
		if sha256.Sum256(data) != sums[i] || !bytes.Equal(data, []byte(fixture[i])) {
			return errors.New("restored fixture mismatch")
		}
	}
	return nil
}
