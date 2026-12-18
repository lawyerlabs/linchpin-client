package backup

import (
	"bytes"
	"os"
	"testing"

	"filippo.io/age"
)

func TestCreateAndRestore(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	if err := Create(root, Fixture(), key.Recipient(), key); err != nil {
		t.Fatal(err)
	}
	archive, err := root.ReadFile("backup.age")
	if err != nil {
		t.Fatal(err)
	}
	for _, text := range []string{Fixture().Auth, Fixture().Share, Fixture().Stack, key.String()} {
		if bytes.Contains(archive, []byte(text)) {
			t.Fatal("plaintext or key leaked")
		}
	}
	if err := Verify(root, archive, key); err != nil {
		t.Fatal(err)
	}
	if err := Create(root, Fixture(), key.Recipient(), key); err == nil {
		t.Fatal("overwrote existing archive")
	}
	after, err := root.ReadFile("backup.age")
	if err != nil || !bytes.Equal(archive, after) {
		t.Fatal("archive changed")
	}
	if entries, err := readDir(root); err != nil || len(entries) != 1 {
		t.Fatal("scratch or partial file remains")
	}
}

func TestRejectBadInputAndUnauthenticatedCiphertext(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key, _ := age.GenerateX25519Identity()
	wrong, _ := age.GenerateX25519Identity()
	snapshot := Fixture()
	snapshot.Auth = "unknown live input"
	if err := Create(root, snapshot, key.Recipient(), key); err == nil {
		t.Fatal("unverified source accepted")
	}
	if err := Create(root, Fixture(), key.Recipient(), wrong); err == nil {
		t.Fatal("wrong restore identity accepted")
	}
	if _, err := root.Stat("backup.age"); !os.IsNotExist(err) {
		t.Fatal("partial archive published")
	}
	if err := Create(root, Fixture(), key.Recipient(), key); err != nil {
		t.Fatal(err)
	}
	cipher, err := root.ReadFile("backup.age")
	if err != nil {
		t.Fatal(err)
	}
	if err := Verify(root, cipher, wrong); err == nil {
		t.Fatal("wrong identity accepted")
	}
	for _, n := range []int{0, len(cipher) / 2, len(cipher) - 1} {
		damaged := bytes.Clone(cipher)
		damaged[n] ^= 1
		if err := Verify(root, damaged, key); err == nil {
			t.Fatal("tampered ciphertext accepted")
		}
	}
	if err := Verify(root, cipher[:len(cipher)-1], key); err == nil {
		t.Fatal("truncation accepted")
	}
	if err := Verify(root, make([]byte, maxCiphertext+1), key); err == nil {
		t.Fatal("oversize accepted")
	}
	if entries, err := readDir(root); err != nil || len(entries) != 1 {
		t.Fatal("scratch or partial file remains")
	}
}

func TestHostileAuthenticatedPayloads(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	key, _ := age.GenerateX25519Identity()
	for _, payload := range [][]byte{[]byte("../escape"), []byte("auth\x00auth"), []byte("symlink:auth"), append(bytes.Clone(canonical()), 0), canonical()[:4], bytes.Repeat([]byte{1}, maxPlaintext+1)} {
		var cipher bytes.Buffer
		w, err := age.Encrypt(&cipher, key.Recipient())
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(payload); err != nil {
			t.Fatal(err)
		}
		if err := w.Close(); err != nil {
			t.Fatal(err)
		}
		if err := Verify(root, cipher.Bytes(), key); err == nil {
			t.Fatal("hostile payload accepted")
		}
	}
	if entries, err := readDir(root); err != nil || len(entries) != 0 {
		t.Fatal("hostile input wrote files")
	}
}
