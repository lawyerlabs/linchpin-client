package backup

import (
	"os"
	"sync"
	"testing"

	"filippo.io/age"
)

func TestConcurrentPublicationDoesNotReplaceArchive(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	results := make(chan error, 2)
	var wg sync.WaitGroup
	for i := 0; i < 2; i++ {
		wg.Add(1)
		go func() { defer wg.Done(); results <- Create(root, Fixture(), key.Recipient(), key) }()
	}
	wg.Wait()
	close(results)
	success := 0
	for err := range results {
		if err == nil {
			success++
		}
	}
	if success != 1 {
		t.Fatalf("expected one publisher, got %d", success)
	}
	data, err := root.ReadFile("backup.age")
	if err != nil {
		t.Fatal(err)
	}
	if err := Verify(root, data, key); err != nil {
		t.Fatal(err)
	}
	entries, err := readDir(root)
	if err != nil || len(entries) != 1 {
		t.Fatal("temporary files remain")
	}
}
