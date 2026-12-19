package backup

import (
	"bytes"
	"crypto/sha256"
	"os"
	"sync"
	"testing"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

// captureFixture builds a synthetic source root holding exactly the manifest's
// entries, plus an empty destination root, a fresh key and the manifest.
func captureFixture(t *testing.T) (*os.Root, *os.Root, *age.X25519Identity, snapshot.Manifest, map[string][]byte) {
	t.Helper()
	src, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { src.Close() })
	dst, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { dst.Close() })
	id, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	values := map[string][]byte{
		"share.sqlite": []byte("synthetic sqlite pages"),
		"stack-secret": []byte("synthetic stack secret"),
	}
	var m snapshot.Manifest
	for _, name := range []string{"share.sqlite", "stack-secret"} {
		if err := src.WriteFile(name, values[name], 0600); err != nil {
			t.Fatal(err)
		}
		m.Names = append(m.Names, name)
		m.Digests = append(m.Digests, sha256.Sum256(values[name]))
	}
	return src, dst, id, m, values
}

func TestCapturePublishesVerifiedArchive(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	evidence, err := Capture(src, dst, id.Recipient(), id, m)
	if err != nil {
		t.Fatal(err)
	}
	if evidence.Archive != archiveName {
		t.Fatalf("unexpected archive name %q", evidence.Archive)
	}
	archive, err := dst.ReadFile(archiveName)
	if err != nil {
		t.Fatal(err)
	}
	if sha256.Sum256(archive) != evidence.SHA256 {
		t.Fatal("evidence digest does not match published archive")
	}
	if err := snapshot.VerifyManifest(dst, archive, id, m); err != nil {
		t.Fatalf("published archive does not verify: %v", err)
	}
	if entries, err := readDir(dst); err != nil || len(entries) != 1 {
		t.Fatalf("capture left scratch or partial files: %v %v", entries, err)
	}
}

func TestInterruptedCapturePublishesNothing(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	evidence, err := capture(captureHooks{beforePublish: func() error { return os.ErrClosed }}, src, dst, id.Recipient(), id, m)
	if err == nil {
		t.Fatal("interrupted capture reported success")
	}
	if evidence != (Evidence{}) {
		t.Fatal("interrupted capture returned evidence")
	}
	if _, err := dst.Stat(archiveName); !os.IsNotExist(err) {
		t.Fatal("interrupted capture published an archive")
	}
	if entries, err := readDir(dst); err != nil || len(entries) != 0 {
		t.Fatalf("interrupted capture left files: %v %v", entries, err)
	}
}

func TestCaptureRefusesChangedSource(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	// The source no longer matches the manifest the caller obtained while
	// quiesced, so capture must refuse rather than publish a mismatched mix.
	if err := src.WriteFile("share.sqlite", []byte("changed after manifest"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Capture(src, dst, id.Recipient(), id, m); err == nil {
		t.Fatal("captured a source that does not match the manifest")
	}
	if _, err := dst.Stat(archiveName); !os.IsNotExist(err) {
		t.Fatal("refused capture still published an archive")
	}
}

func TestCaptureDoesNotReplaceExistingArchive(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if err := dst.WriteFile(archiveName, []byte("existing archive"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Capture(src, dst, id.Recipient(), id, m); err == nil {
		t.Fatal("capture replaced an existing archive")
	}
	after, err := dst.ReadFile(archiveName)
	if err != nil || !bytes.Equal(after, []byte("existing archive")) {
		t.Fatal("existing archive changed")
	}
}

func TestCorruptedArchiveRejected(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	archive, err := dst.ReadFile(archiveName)
	if err != nil {
		t.Fatal(err)
	}
	// Damage a byte in the middle of the ciphertext, as a partial write or
	// disk fault would, and prove the reader rejects it.
	corrupted := bytes.Clone(archive)
	corrupted[len(corrupted)/2] ^= 1
	check, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer check.Close()
	if err := check.WriteFile(archiveName, corrupted, 0600); err != nil {
		t.Fatal(err)
	}
	if err := snapshot.VerifyManifest(check, corrupted, id, m); err == nil {
		t.Fatal("corrupted archive verified")
	}
	if entries, err := readDir(check); err != nil || len(entries) != 1 {
		t.Fatalf("failed verification left files: %v %v", entries, err)
	}
}

// TestCaptureUnderConcurrentWrites asserts the invariant that matters: a
// capture racing a writer either refuses (source changed) or publishes an
// archive that verifies against the manifest. It never publishes a mix.
func TestCaptureUnderConcurrentWrites(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	done := make(chan struct{})
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		for i := 0; ; i++ {
			select {
			case <-done:
				return
			default:
			}
			_ = src.WriteFile("share.sqlite", []byte{byte(i)}, 0600)
		}
	}()
	_, err := Capture(src, dst, id.Recipient(), id, m)
	close(done)
	wg.Wait()
	if err != nil {
		if _, statErr := dst.Stat(archiveName); !os.IsNotExist(statErr) {
			t.Fatal("refused capture published an archive")
		}
		return
	}
	archive, err := dst.ReadFile(archiveName)
	if err != nil {
		t.Fatal(err)
	}
	if err := snapshot.VerifyManifest(dst, archive, id, m); err != nil {
		t.Fatalf("published archive does not verify: %v", err)
	}
}
