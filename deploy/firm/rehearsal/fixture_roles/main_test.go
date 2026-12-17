package main

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"
)

func TestFixedContracts(t *testing.T) {
	for _, args := range [][]string{nil, {"--synthetic-init", "extra"}, {"--synthetic-backup", "/etc"}, {"--help"}} {
		var out bytes.Buffer
		if run(args, &out) == 0 || out.String() != "SYNTHETIC_ROLE_FAILED\n" {
			t.Fatalf("unexpected result for %q: %q", args, out.String())
		}
	}
}

func TestSyntheticRoles(t *testing.T) {
	for _, flag := range []string{"--synthetic-init", "--synthetic-backup"} {
		var out bytes.Buffer
		if run([]string{flag}, &out) != 0 {
			t.Fatalf("%s: %s", flag, out.String())
		}
		if !bytes.Contains(out.Bytes(), []byte("NOT_DEPLOYMENT_READY")) {
			t.Fatal(out.String())
		}
	}
}

func TestInitRejectsUnexpectedState(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "unexpected"), []byte("x"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := validateInit(root); err == nil {
		t.Fatal("accepted unexpected state")
	}
}
