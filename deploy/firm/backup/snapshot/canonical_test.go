package snapshot

import (
	"bytes"
	"io"
	"os"
	"testing"

	"filippo.io/age"
)

func TestRejectNoncanonicalAuthenticatedPayload(t *testing.T) {
	source, id, sums, _ := setup(t)
	encrypted, err := Seal(source, id.Recipient(), sums)
	if err != nil {
		t.Fatal(err)
	}
	reader, err := age.Decrypt(bytes.NewReader(encrypted), id)
	if err != nil {
		t.Fatal(err)
	}
	plain, err := io.ReadAll(reader)
	if err != nil {
		t.Fatal(err)
	}
	reordered := append([]byte(nil), plain...)
	copy(reordered[len(header):], "share")
	dest, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer dest.Close()
	for _, payload := range [][]byte{reordered, append(append([]byte(nil), plain...), 0), plain[:len(plain)-1]} {
		var ciphertext bytes.Buffer
		w, err := age.Encrypt(&ciphertext, id.Recipient())
		if err != nil {
			t.Fatal(err)
		}
		if _, err = w.Write(payload); err != nil {
			t.Fatal(err)
		}
		if err = w.Close(); err != nil {
			t.Fatal(err)
		}
		if _, err = Restore(dest, ciphertext.Bytes(), id, sums); err == nil {
			t.Fatal("accepted noncanonical plaintext")
		}
	}
	d, err := dest.Open(".")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	entries, err := d.ReadDir(-1)
	if err != nil || len(entries) != 0 {
		t.Fatalf("invalid restore wrote files: %v %v", entries, err)
	}
}

func TestRejectOversizeSource(t *testing.T) {
	source, id, sums, _ := setup(t)
	f, err := source.OpenFile("auth", os.O_WRONLY|os.O_TRUNC, 0600)
	if err != nil {
		t.Fatal(err)
	}
	if err = f.Truncate(maxContent + 1); err != nil {
		t.Fatal(err)
	}
	if err = f.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err = Seal(source, id.Recipient(), sums); err == nil {
		t.Fatal("accepted oversized source")
	}
}
