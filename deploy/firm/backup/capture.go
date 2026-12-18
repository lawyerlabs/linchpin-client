package backup

import (
	"crypto/sha256"
	"errors"
	"os"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// Evidence records what a successful capture published. The zero value means
// nothing was published, so a caller can never mistake a failed or interrupted
// capture for a verified archive.
type Evidence struct {
	Archive string
	SHA256  [sha256.Size]byte
}

// Capture takes one consistent snapshot of the manifest's named entries from
// src, encrypts it with the existing v1 scheme, verifies an offline restore,
// and atomically publishes the archive under dst without replacing any file.
//
// Quiescence contract: src's writers must be stopped and joined before the call
// and must stay stopped for its duration. snapshot.SealManifest still detects
// an entry that changes while it reads or afterwards and refuses rather than
// publish an inconsistent mix, but that detection is a backstop, not a licence
// to capture a live writer. src and dst are injectable; this function decides
// no volume or mount ownership, and the caller must keep them separate. src
// must contain exactly the manifest's entries. On failure Capture returns zero
// Evidence and removes the published name where it can; an interrupted process
// may leave a complete archive, but never Evidence for it.
func Capture(src, dst *os.Root, recipient *age.X25519Recipient, identity *age.X25519Identity, m snapshot.Manifest) (Evidence, error) {
	return capture(captureHooks{}, src, dst, recipient, identity, m)
}

// captureHooks lets a test interrupt the pipeline between sealing and
// publication, so a test can prove an interruption leaves no archive.
type captureHooks struct {
	beforePublish func() error
}

func capture(h captureHooks, src, dst *os.Root, recipient *age.X25519Recipient, identity *age.X25519Identity, m snapshot.Manifest) (Evidence, error) {
	if src == nil || dst == nil || recipient == nil || identity == nil {
		return Evidence{}, errors.New("missing input")
	}
	ciphertext, err := snapshot.SealManifest(src, recipient, m)
	if err != nil {
		return Evidence{}, err
	}
	// Prove the ciphertext restores to the manifest before anything is
	// published, so a verified archive is never written for a payload that
	// cannot be read back.
	if err = snapshot.VerifyManifest(dst, ciphertext, identity, m); err != nil {
		return Evidence{}, err
	}
	if h.beforePublish != nil {
		if err = h.beforePublish(); err != nil {
			return Evidence{}, err
		}
	}
	if err = publish(dst, archiveName, ciphertext); err != nil {
		return Evidence{}, err
	}
	return Evidence{Archive: archiveName, SHA256: sha256.Sum256(ciphertext)}, nil
}
