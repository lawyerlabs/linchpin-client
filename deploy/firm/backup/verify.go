package backup

import (
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"time"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// archiveSuffix is the published-archive extension. The fixture publishes one
// archive, backup.age; a future scheduler may publish dated names with it.
const archiveSuffix = ".age"

// Distinct outcomes of a scheduled verification. Each leaves the archive
// unverified, so a caller can alert on the exact cause.
var (
	ErrNoKey     = errors.New("backup: recovery identity missing")
	ErrNoArchive = errors.New("backup: no published archive")
	ErrCorrupt   = errors.New("backup: newest archive did not verify")
	ErrAmbiguous = errors.New("backup: several archives share the newest time")
)

// Status reports a scheduled verification of the newest published archive. The
// zero value means nothing was verified.
type Status struct {
	Verified     bool
	LastVerified time.Time // mtime of the verified archive: the last backup date
	Stale        bool      // the verified archive is older than maxAge
}

// VerifyLatest finds the newest published archive under dst, authenticates it
// and checks it against the manifest with an offline scratch restore, and
// reports when that archive was published. It marks the result stale when the
// archive is older than maxAge (maxAge <= 0 disables the staleness check). A
// missing identity, no archive, an ambiguous newest archive and an archive that
// fails verification each return a distinct error and never a verified Status.
// The caller must stop writers to dst while it runs; os.Root does not lock.
func VerifyLatest(dst *os.Root, identity *age.X25519Identity, m snapshot.Manifest, now time.Time, maxAge time.Duration) (Status, error) {
	if dst == nil {
		return Status{}, errors.New("backup: missing destination")
	}
	if identity == nil {
		return Status{}, ErrNoKey
	}
	name, published, err := newestArchive(dst)
	if err != nil {
		return Status{}, err
	}
	if name == "" {
		return Status{}, ErrNoArchive
	}
	ciphertext, err := readBounded(dst, name, snapshot.MaxCiphertext)
	if err != nil {
		return Status{}, fmt.Errorf("%w: %v", ErrCorrupt, err)
	}
	if err := snapshot.VerifyManifest(dst, ciphertext, identity, m); err != nil {
		return Status{}, fmt.Errorf("%w: %v", ErrCorrupt, err)
	}
	return Status{
		Verified:     true,
		LastVerified: published,
		Stale:        maxAge > 0 && now.Sub(published) > maxAge,
	}, nil
}

// readBounded reads name from root, refusing more than limit bytes without
// reading the excess into memory.
func readBounded(root *os.Root, name string, limit int64) ([]byte, error) {
	f, err := root.Open(name)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, errors.New("archive exceeds the size limit")
	}
	return data, nil
}

// newestArchive returns the name and mtime of the most recently modified
// published archive under root, or an empty name when there is none. Two
// archives sharing the newest time are ambiguous, since directory order is
// unspecified, and are reported rather than one picked.
func newestArchive(root *os.Root) (string, time.Time, error) {
	entries, err := readDir(root)
	if err != nil {
		return "", time.Time{}, err
	}
	var name string
	var newest time.Time
	tied := false
	for _, entry := range entries {
		if entry.IsDir() || !strings.HasSuffix(entry.Name(), archiveSuffix) {
			continue
		}
		info, err := entry.Info()
		if err != nil {
			return "", time.Time{}, err
		}
		if !info.Mode().IsRegular() {
			continue
		}
		switch {
		case name == "" || info.ModTime().After(newest):
			name, newest, tied = entry.Name(), info.ModTime(), false
		case info.ModTime().Equal(newest):
			tied = true
		}
	}
	if tied {
		return "", time.Time{}, ErrAmbiguous
	}
	return name, newest, nil
}
