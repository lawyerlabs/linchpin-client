package rehearsal

import (
	"errors"
	"os"
	"testing"
)

func TestRunBindsDistinctAttempts(t *testing.T) {
	a, err := Run()
	if err != nil {
		t.Fatal(err)
	}
	b, err := Run()
	if err != nil {
		t.Fatal(err)
	}
	if a.Attempt == b.Attempt || a.ArchiveSHA256 == b.ArchiveSHA256 {
		t.Fatal("attempts were not distinct")
	}
	if a.FixtureSHA256 != b.FixtureSHA256 {
		t.Fatal("fixed fixture changed")
	}
}

func TestCleanupFailureAfterRestoreReturnsNoEvidence(t *testing.T) {
	var injected bool
	result, err := run(testHooks{afterCleanup: func(path string) error {
		injected = true
		if _, err := os.Lstat(path); !errors.Is(err, os.ErrNotExist) {
			t.Fatal("synthetic fixture was not removed")
		}
		return &os.PathError{Op: "remove", Path: path, Err: os.ErrPermission}
	}})
	if !injected || result != (Result{}) || err == nil || err.Error() != "synthetic backup rehearsal failed" {
		t.Fatal("cleanup failure did not suppress evidence and private paths")
	}
}

func TestFailedAttemptsReturnNoEvidence(t *testing.T) {
	for _, tc := range []struct {
		name  string
		hooks testHooks
	}{
		{"changed source", testHooks{changeSource: true}},
		{"corrupt archive", testHooks{corruptArchive: true}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			result, err := run(tc.hooks)
			if err == nil || result != (Result{}) {
				t.Fatal("failure returned evidence")
			}
		})
	}
}
