package backup

import (
	"errors"
	"testing"
	"time"

	"linchpin.local/firm-backup-fixture/snapshot"
)

func TestVerifyLatestVerifiesNewestArchive(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	status, err := VerifyLatest(dst, id, m, time.Now(), 24*time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	if !status.Verified || status.Stale {
		t.Fatalf("fresh archive not verified cleanly: %+v", status)
	}
	if status.LastVerified.IsZero() {
		t.Fatal("no last-verified time reported")
	}
}

func TestVerifyLatestReportsStaleArchive(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-72 * time.Hour)
	if err := dst.Chtimes(archiveName, old, old); err != nil {
		t.Fatal(err)
	}
	status, err := VerifyLatest(dst, id, m, time.Now(), 24*time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	if !status.Verified || !status.Stale {
		t.Fatalf("old archive not reported stale: %+v", status)
	}
}

func TestVerifyLatestDistinguishesFailures(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)

	if status, err := VerifyLatest(dst, nil, m, time.Now(), time.Hour); !errors.Is(err, ErrNoKey) || status.Verified {
		t.Fatalf("missing key not reported: %+v %v", status, err)
	}
	if status, err := VerifyLatest(dst, id, m, time.Now(), time.Hour); !errors.Is(err, ErrNoArchive) || status.Verified {
		t.Fatalf("no archive not reported: %+v %v", status, err)
	}

	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	archive, err := dst.ReadFile(archiveName)
	if err != nil {
		t.Fatal(err)
	}
	corrupted := append([]byte(nil), archive...)
	corrupted[len(corrupted)/2] ^= 1
	if err := dst.WriteFile(archiveName, corrupted, 0600); err != nil {
		t.Fatal(err)
	}
	if status, err := VerifyLatest(dst, id, m, time.Now(), time.Hour); !errors.Is(err, ErrCorrupt) || status.Verified {
		t.Fatalf("corrupt archive not reported: %+v %v", status, err)
	}
}

func TestVerifyLatestPicksNewestArchive(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	// An older, unreadable archive must not shadow the newest valid one.
	if err := dst.WriteFile("older.age", []byte("garbage"), 0600); err != nil {
		t.Fatal(err)
	}
	older := now.Add(-2 * time.Hour)
	if err := dst.Chtimes("older.age", older, older); err != nil {
		t.Fatal(err)
	}
	if status, err := VerifyLatest(dst, id, m, now, 24*time.Hour); err != nil || !status.Verified {
		t.Fatalf("newest valid archive not chosen: %+v %v", status, err)
	}
	// A newer, unreadable archive is the newest and must fail verification.
	if err := dst.WriteFile("newer.age", []byte("garbage"), 0600); err != nil {
		t.Fatal(err)
	}
	newer := now.Add(2 * time.Hour)
	if err := dst.Chtimes("newer.age", newer, newer); err != nil {
		t.Fatal(err)
	}
	if status, err := VerifyLatest(dst, id, m, now, 24*time.Hour); !errors.Is(err, ErrCorrupt) || status.Verified {
		t.Fatalf("corrupt newest archive accepted: %+v %v", status, err)
	}
}

func TestVerifyLatestRejectsOversizeArchive(t *testing.T) {
	_, dst, id, m, _ := captureFixture(t)
	f, err := dst.Create("huge.age")
	if err != nil {
		t.Fatal(err)
	}
	// Sparse: the size exceeds the bound without writing the bytes.
	if err := errors.Join(f.Truncate(snapshot.MaxCiphertext+1), f.Close()); err != nil {
		t.Fatal(err)
	}
	if status, err := VerifyLatest(dst, id, m, time.Now(), time.Hour); !errors.Is(err, ErrCorrupt) || status.Verified {
		t.Fatalf("oversize archive not refused: %+v %v", status, err)
	}
}

func TestVerifyLatestRefusesTiedNewest(t *testing.T) {
	src, dst, id, m, _ := captureFixture(t)
	if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
		t.Fatal(err)
	}
	if err := dst.WriteFile("twin.age", []byte("garbage"), 0600); err != nil {
		t.Fatal(err)
	}
	same := time.Now().Add(-time.Minute).Truncate(time.Second)
	for _, name := range []string{archiveName, "twin.age"} {
		if err := dst.Chtimes(name, same, same); err != nil {
			t.Fatal(err)
		}
	}
	if status, err := VerifyLatest(dst, id, m, time.Now(), time.Hour); !errors.Is(err, ErrAmbiguous) || status.Verified {
		t.Fatalf("tied newest archives not refused: %+v %v", status, err)
	}
}
