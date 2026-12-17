package rehearsal

import (
	"crypto/sha256"
	"errors"
	"os"
	"sync"

	"filippo.io/age"
	"linchpin.local/firm-backup-fixture/snapshot"
)

var errRetained = errors.New("synthetic retained fixture unavailable")

// Retained refers to one invocation's ciphertext and ephemeral identity.
// Copies share the same lifetime; Restore consumes it, including on failure.
type Retained struct {
	*retainedState
}

type retainedState struct {
	mu       sync.Mutex
	archive  []byte
	identity *age.X25519Identity
	result   Result
}

// NewRetained creates and verifies a fresh fixed synthetic fixture.
func NewRetained() (*Retained, error) {
	h := &Retained{retainedState: &retainedState{}}
	if _, err := create(testHooks{}, h.retainedState); err != nil {
		h.clear()
		return nil, err
	}
	return h, nil
}

// Inspect returns evidence only while the retained invocation is active.
func (h *Retained) Inspect() (Result, error) {
	if h == nil || h.retainedState == nil {
		return Result{}, errRetained
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.identity == nil {
		return Result{}, errRetained
	}
	return h.result, nil
}

// Restore authenticates and verifies the retained ciphertext in fresh scratch.
// It consumes the handle even when verification or cleanup fails.
func (h *Retained) Restore() (result Result, resultErr error) {
	if h == nil || h.retainedState == nil {
		return Result{}, errRetained
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	defer h.clear()
	defer func() {
		if resultErr != nil {
			result = Result{}
			resultErr = errRetained
		}
	}()
	if h.identity == nil || sha256.Sum256(h.archive) != h.result.ArchiveSHA256 {
		return Result{}, errRetained
	}
	path, err := os.MkdirTemp("", "linchpin-backup-retained-")
	if err != nil {
		return Result{}, err
	}
	defer func() { resultErr = errors.Join(resultErr, os.RemoveAll(path)) }()
	root, err := os.OpenRoot(path)
	if err != nil {
		return Result{}, err
	}
	defer func() { resultErr = errors.Join(resultErr, root.Close()) }()
	dir, err := snapshot.Restore(root, h.archive, h.identity, h.result.FixtureSHA256)
	if err != nil {
		return Result{}, err
	}
	restored, err := root.OpenRoot(dir)
	if err != nil {
		return Result{}, err
	}
	err = errors.Join(verify(restored, h.result.FixtureSHA256), restored.Close())
	if err != nil {
		return Result{}, err
	}
	return h.result, nil
}

// Close discards the handle's references; it is safe to call more than once.
func (h *Retained) Close() error {
	if h == nil || h.retainedState == nil {
		return nil
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.clear()
	return nil
}

func (h *retainedState) clear() {
	clear(h.archive)
	h.archive = nil
	h.identity = nil
	h.result = Result{}
}
