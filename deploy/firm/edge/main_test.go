package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestPrepareStateRoleIsolation(t *testing.T) {
	// A fresh directory is claimed by the first role, and that same role may
	// restart on it without re-enrolling.
	dir := t.TempDir()
	if err := prepareState(dir, "staff"); err != nil {
		t.Fatalf("first use: %v", err)
	}
	if err := prepareState(dir, "staff"); err != nil {
		t.Fatalf("restart: %v", err)
	}
	// The other role, and an unmarked non-empty directory, both fail closed.
	if err := prepareState(dir, "recipient"); err == nil {
		t.Fatal("accepted another role's state directory")
	}
	other := t.TempDir()
	if err := os.WriteFile(filepath.Join(other, "tailscaled.state"), []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := prepareState(other, "staff"); err == nil {
		t.Fatal("accepted an unmarked non-empty state directory")
	}
}

func TestConfiguration(t *testing.T) {
	for _, tc := range []struct {
		input string
		ok    bool
	}{
		{"", false}, {"staff\n", true}, {"recipient\nhttp://10.2.0.4:8080\n", true},
		{"recipient\n", false}, {"staff\nhttp://10.2.0.4:8080\n", false},
		{"recipient\nhttp://127.0.0.1:8080\n", false},
		{"recipient\nhttp://10.2.0.4:8080/path\n", false},
		{"recipient\nhttp://user:pass@10.2.0.4:8080\n", false},
		{"staff\nextra\n", false},
	} {
		_, err := parseConfig([]byte(tc.input))
		if (err == nil) != tc.ok {
			t.Errorf("input %q: unexpected result %v", tc.input, err)
		}
	}
}
