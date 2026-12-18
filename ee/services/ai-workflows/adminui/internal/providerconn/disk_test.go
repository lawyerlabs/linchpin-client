package providerconn

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestPartialLossAndCrossInstallationRestoreFailClosed(t *testing.T) {
	for _, lost := range []string{dataFile, installFile} {
		t.Run(lost, func(t *testing.T) {
			cfg := testConfig(t)
			s := openTest(t, cfg)
			if _, err := s.Put(testActor, OpenAI, "synthetic-provider-key", DisclosureVersion); err != nil {
				t.Fatal(err)
			}
			if err := s.Close(); err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(cfg.Dir, lost)
			original, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			if err := os.Remove(path); err != nil {
				t.Fatal(err)
			}
			if _, err := Open(cfg); err == nil {
				t.Fatal("Open accepted partial state loss")
			}
			if err := Initialize(cfg); err == nil {
				t.Fatal("Initialize replaced an established installation")
			}
			if err := os.WriteFile(path, original, 0600); err != nil {
				t.Fatal(err)
			}
			other := cfg
			other.Installation = randomToken()
			if _, err := Open(other); err == nil {
				t.Fatal("accepted state restored under a different admin installation")
			}
			s = openTest(t, cfg)
			status, err := s.Status(testActor, OpenAI)
			if err != nil || !status.Connected {
				t.Fatal("restoring the original pair did not restore the credential")
			}
		})
	}
}

func TestSnapshotDoesNotRestoreUnderAnotherProviderMarker(t *testing.T) {
	cfg := testConfig(t)
	original, err := os.ReadFile(filepath.Join(cfg.Dir, dataFile))
	if err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{installFile, dataFile} {
		if err := os.Remove(filepath.Join(cfg.Dir, name)); err != nil {
			t.Fatal(err)
		}
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(cfg.Dir, dataFile), original, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Open(cfg); err == nil {
		t.Fatal("old snapshot authenticated under a different provider installation marker")
	}
}

func TestAuthenticatedMalformedSnapshotsAreNotOpened(t *testing.T) {
	for name, mutate := range map[string]func(*snapshot){
		"schema version":         func(s *snapshot) { s.Version++ },
		"empty credential":       func(s *snapshot) { r := s.Connections[OpenAI]; r.Key = ""; s.Connections[OpenAI] = r },
		"unapproved provider":    func(s *snapshot) { s.Connections["unknown"] = s.Connections[OpenAI] },
		"missing reference":      func(s *snapshot) { r := s.Connections[OpenAI]; r.Ref = ""; s.Connections[OpenAI] = r },
		"bad generation":         func(s *snapshot) { r := s.Connections[OpenAI]; r.Generation = "invalid"; s.Connections[OpenAI] = r },
		"missing acknowledgment": func(s *snapshot) { r := s.Connections[OpenAI]; r.AcknowledgedVersion = ""; s.Connections[OpenAI] = r },
		"unreviewed acknowledgment": func(s *snapshot) {
			r := s.Connections[OpenAI]
			r.AcknowledgedVersion = "provider-data-sharing-v2"
			s.Connections[OpenAI] = r
			s.Audit[0].AcknowledgedVersion = r.AcknowledgedVersion
		},
		"unreviewed historical audit": func(s *snapshot) {
			s.Audit[0].AcknowledgedVersion = "provider-data-sharing-v0"
			current := s.Audit[0]
			current.Action, current.AcknowledgedVersion = "rotate", DisclosureVersion
			s.Audit = append(s.Audit, current)
		},
		"inconsistent audit": func(s *snapshot) { s.Audit[0].Ref = randomToken() },
		"malformed audit":    func(s *snapshot) { s.Audit[0].At = time.Time{} },
	} {
		t.Run(name, func(t *testing.T) {
			cfg := testConfig(t)
			s := openTest(t, cfg)
			if _, err := s.Put(testActor, OpenAI, "synthetic-provider-key", DisclosureVersion); err != nil {
				t.Fatal(err)
			}
			mutate(&s.data)
			if _, err := s.persist(s.data); err != nil {
				t.Fatal("could not write authenticated test fixture")
			}
			if err := s.Close(); err != nil {
				t.Fatal(err)
			}
			if _, err := Open(cfg); err == nil {
				t.Fatal("malformed authenticated snapshot was accepted")
			}
		})
	}
}
