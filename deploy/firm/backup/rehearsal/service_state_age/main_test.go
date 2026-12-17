package main

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"filippo.io/age"
)

func TestStdinReadErrorIsOperationalNotRejection(t *testing.T) {
	key, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	keyPath := filepath.Join(dir, "identity")
	if err = os.WriteFile(keyPath, []byte(key.String()), 0600); err != nil {
		t.Fatal(err)
	}
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer w.Close()
	if err = r.Close(); err != nil {
		t.Fatal(err)
	}
	oldArgs, oldInput := os.Args, os.Stdin
	t.Cleanup(func() { os.Args, os.Stdin = oldArgs, oldInput })
	os.Args, os.Stdin = []string{"fixture", "decrypt", keyPath}, r
	if err = run(); err == nil || errors.Is(err, rejected) {
		t.Fatalf("stdin read failure must be an operational error, got %v", err)
	}
}

func TestWrongKeyIsRejectedButMissingIdentityIsAnOperationalError(t *testing.T) {
	first, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	second, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	var ciphertext bytes.Buffer
	w, err := age.Encrypt(&ciphertext, first.Recipient())
	if err != nil {
		t.Fatal(err)
	}
	if _, err = w.Write([]byte("synthetic")); err != nil {
		t.Fatal(err)
	}
	if err = w.Close(); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	key := filepath.Join(dir, "identity")
	if err = os.WriteFile(key, []byte(second.String()), 0600); err != nil {
		t.Fatal(err)
	}
	input := filepath.Join(dir, "ciphertext")
	if err = os.WriteFile(input, ciphertext.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	f, err := os.Open(input)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	oldArgs, oldInput := os.Args, os.Stdin
	t.Cleanup(func() { os.Args, os.Stdin = oldArgs, oldInput })
	os.Args, os.Stdin = []string{"fixture", "decrypt", key}, f
	if err = run(); !errors.Is(err, rejected) {
		t.Fatalf("wrong key must be a rejection, got %v", err)
	}
	os.Args[2] = filepath.Join(dir, "missing")
	if err = run(); err == nil || errors.Is(err, rejected) {
		t.Fatalf("missing identity must be an operational error, got %v", err)
	}
}
