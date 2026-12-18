package rehearsal

import (
	"testing"

	"filippo.io/age"
)

func TestRetainedFixtureRestoreAndClose(t *testing.T) {
	h, err := NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	before, err := h.Inspect()
	if err != nil {
		t.Fatal(err)
	}
	restored, err := h.Restore()
	if err != nil || restored != before {
		t.Fatal("restore did not prove the retained attempt", err)
	}
	if got, err := h.Inspect(); err == nil || got != (Result{}) {
		t.Fatal("consumed handle returned evidence")
	}
	if got, err := h.Restore(); err == nil || got != (Result{}) {
		t.Fatal("restore reused consumed handle")
	}
	if err := h.Close(); err != nil {
		t.Fatal(err)
	}
	other, err := NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	distinct, err := other.Inspect()
	if err != nil || distinct.Attempt == before.Attempt || distinct.ArchiveSHA256 == before.ArchiveSHA256 {
		t.Fatal("attempts not distinct")
	}
	if err := other.Close(); err != nil {
		t.Fatal(err)
	}
	if got, err := other.Restore(); err == nil || got != (Result{}) {
		t.Fatal("closed handle returned evidence")
	}
}

func TestCopiedHandlesShareRestoreAndClose(t *testing.T) {
	h, err := NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	alias := *h
	start := make(chan struct{})
	results := make(chan bool, 2)
	for _, handle := range []*Retained{h, &alias} {
		go func(handle *Retained) {
			<-start
			result, err := handle.Restore()
			results <- err == nil && result != (Result{})
		}(handle)
	}
	close(start)
	first, second := <-results, <-results
	if first == second {
		t.Fatal("exactly one restore must succeed across copies")
	}

	h, err = NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	alias = *h
	if err := alias.Close(); err != nil {
		t.Fatal(err)
	}
	if got, err := h.Inspect(); err == nil || got != (Result{}) {
		t.Fatal("closing a copy left the original handle active")
	}
}

func TestRetainedWrongIdentitySuppressesEvidence(t *testing.T) {
	h, err := NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	h.identity, err = age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	if got, err := h.Restore(); err == nil || got != (Result{}) {
		t.Fatal("wrong identity returned evidence")
	}
	if got, err := h.Inspect(); err == nil || got != (Result{}) {
		t.Fatal("failed restore retained evidence")
	}
}

func TestRetainedFailureSuppressesEvidence(t *testing.T) {
	h, err := NewRetained()
	if err != nil {
		t.Fatal(err)
	}
	h.archive[len(h.archive)-1] ^= 1
	if got, err := h.Restore(); err == nil || got != (Result{}) {
		t.Fatal("corrupt archive returned evidence")
	}
	if got, err := h.Inspect(); err == nil || got != (Result{}) {
		t.Fatal("failed restore retained evidence")
	}
}
