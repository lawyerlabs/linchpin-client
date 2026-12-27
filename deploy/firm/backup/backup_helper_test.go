package backup

// Test-only helper invoked by the Rust end-to-end test in
// ee/services/plugins/tests/it. It is not a shipped command: it reads a
// config file (paths and manifest digests only), loads the age identity
// from a 0600 file, and runs Capture or Restore. The identity never
// appears in argv, environment, output or the archive.

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"testing"

	"filippo.io/age"

	"linchpin.local/firm-backup-fixture/snapshot"
)

type helperEntry struct {
	Name   string `json:"name"`
	SHA256 string `json:"sha256"`
}

type helperConfig struct {
	Mode         string        `json:"mode"` // "generate", "capture" or "restore"
	Src          string        `json:"src"`
	Dst          string        `json:"dst"`
	Target       string        `json:"target"`
	Archive      string        `json:"archive"`
	IdentityFile string        `json:"identity_file"`
	Entries      []helperEntry `json:"entries"`
}

// The config path arrives after `--`, which terminates Go flag parsing, so
// scan os.Args directly instead of using the flag package.
func helperConfigPath() string {
	for i, a := range os.Args {
		if a == "-helper-config" && i+1 < len(os.Args) {
			return os.Args[i+1]
		}
	}
	return ""
}

func TestBackupHelper(t *testing.T) {
	cfgPath := helperConfigPath()
	if cfgPath == "" {
		t.Skip("helper not invoked")
	}
	raw, err := os.ReadFile(cfgPath)
	if err != nil {
		t.Fatal(err)
	}
	var cfg helperConfig
	if err := json.Unmarshal(raw, &cfg); err != nil {
		t.Fatal(err)
	}
	if cfg.Mode == "generate" {
		gen, err := age.GenerateX25519Identity()
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(cfg.IdentityFile, []byte(gen.String()), 0600); err != nil {
			t.Fatal(err)
		}
		return
	}
	idRaw, err := os.ReadFile(cfg.IdentityFile)
	if err != nil {
		t.Fatal(err)
	}
	id, err := age.ParseX25519Identity(string(idRaw))
	if err != nil {
		t.Fatal("bad identity file")
	}
	var m snapshot.Manifest
	for _, e := range cfg.Entries {
		d, err := hex.DecodeString(e.SHA256)
		if err != nil || len(d) != sha256.Size {
			t.Fatal("bad digest")
		}
		var sum [sha256.Size]byte
		copy(sum[:], d)
		m.Names = append(m.Names, e.Name)
		m.Digests = append(m.Digests, sum)
	}
	switch cfg.Mode {
	case "capture":
		src, err := os.OpenRoot(cfg.Src)
		if err != nil {
			t.Fatal(err)
		}
		defer src.Close()
		dst, err := os.OpenRoot(cfg.Dst)
		if err != nil {
			t.Fatal(err)
		}
		defer dst.Close()
		if _, err := Capture(src, dst, id.Recipient(), id, m); err != nil {
			t.Fatalf("capture failed: %v", err)
		}
	case "restore":
		ct, err := os.ReadFile(cfg.Archive)
		if err != nil {
			t.Fatal(err)
		}
		target, err := os.OpenRoot(cfg.Target)
		if err != nil {
			t.Fatal(err)
		}
		defer target.Close()
		if err := Restore(ct, id, m, target); err != nil {
			t.Fatalf("restore failed: %v", err)
		}
	default:
		t.Fatalf("unknown mode %q", cfg.Mode)
	}
}
