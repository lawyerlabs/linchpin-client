package providerconn

import (
	"bytes"
	"crypto/rand"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

var testActor = Actor{Firm: "firm-a", Admin: "admin-a", Session: "session-a"}

func testConfig(t *testing.T) Config {
	t.Helper()
	dir := t.TempDir()
	if err := os.Chmod(dir, 0700); err != nil {
		t.Fatal(err)
	}
	keyFile := filepath.Join(dir, "test-key")
	key := make([]byte, 32)
	rand.Read(key)
	if err := os.WriteFile(keyFile, key, 0600); err != nil {
		t.Fatal(err)
	}
	cfg := Config{Dir: dir, KeyFile: keyFile, Firm: testActor.Firm, Origin: "https://admin.example.test", Installation: randomToken(), Admit: func(a Actor, op func() error) error {
		if a.Firm != testActor.Firm || a.Admin == "" || a.Session == "" {
			return ErrForbidden
		}
		return op()
	}}
	if _, err := Open(cfg); err == nil {
		t.Fatal("Open silently provisioned provider state")
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	return cfg
}

func openTest(t *testing.T, cfg Config) *Store {
	t.Helper()
	s, err := Open(cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func TestCredentialLifecycle(t *testing.T) {
	cfg := testConfig(t)
	s := openTest(t, cfg)
	const firstKey = "synthetic-first-provider-key"
	const secondKey = "synthetic-rotated-provider-key"
	if _, err := s.Put(testActor, OpenAI, firstKey, "old-disclosure"); !errors.Is(err, ErrDisclosure) {
		t.Fatalf("obsolete disclosure: %v", err)
	}
	if _, err := s.Put(testActor, Provider("https://other.example.test"), firstKey, DisclosureVersion); !errors.Is(err, ErrInvalid) {
		t.Fatalf("unapproved provider: %v", err)
	}
	first, err := s.Put(testActor, OpenAI, firstKey, DisclosureVersion)
	if err != nil || !first.Connected || first.Ref == "" || first.Generation == "" || first.AcknowledgedVersion != DisclosureVersion {
		t.Fatalf("first connection metadata: %+v, %v", first, err)
	}
	if _, err := s.Status(Actor{Firm: "firm-b", Admin: testActor.Admin, Session: testActor.Session}, OpenAI); !errors.Is(err, ErrForbidden) {
		t.Fatalf("other firm status: %v", err)
	}
	if s.Lookup("firm-b", first.Ref).Connected {
		t.Fatal("other firm resolved connection metadata")
	}
	if _, _, err := s.Resolve("firm-b", first.Ref, first.Generation); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("other firm resolve: %v", err)
	}
	rotated, err := s.Put(testActor, OpenAI, secondKey, DisclosureVersion)
	if err != nil || rotated.Ref != first.Ref || rotated.Generation == first.Generation {
		t.Fatalf("rotation metadata: %+v, %v", rotated, err)
	}
	if _, _, err := s.Resolve(testActor.Firm, first.Ref, first.Generation); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("old generation resolve: %v", err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	s = openTest(t, cfg)
	status, err := s.Status(testActor, OpenAI)
	if err != nil || status != rotated {
		t.Fatalf("restart lost connection: %+v, %v", status, err)
	}
	endpoint, key, err := s.Resolve(testActor.Firm, status.Ref, status.Generation)
	if err != nil || endpoint != "https://api.openai.com/v1" || key != secondKey {
		t.Fatal("restart did not resolve the exact current credential and fixed endpoint")
	}
	encoded, _ := json.Marshal(status)
	stored, err := os.ReadFile(filepath.Join(cfg.Dir, "providers.enc"))
	if err != nil {
		t.Fatal(err)
	}
	for _, data := range [][]byte{encoded, stored} {
		if bytes.Contains(data, []byte(firstKey)) || bytes.Contains(data, []byte(secondKey)) {
			t.Fatal("credential exposed in status or storage")
		}
	}
	if err := s.Disconnect(testActor, OpenAI); err != nil {
		t.Fatal(err)
	}
	if s.Lookup(testActor.Firm, rotated.Ref).Connected {
		t.Fatal("disconnected reference still available")
	}
	joined, err := s.Put(testActor, OpenAI, firstKey, DisclosureVersion)
	if err != nil || joined.Ref == first.Ref || joined.Generation == first.Generation || joined.Generation == rotated.Generation {
		t.Fatal("reconnection recycled previous identity or generation")
	}
	audit, err := s.Audit(testActor)
	if err != nil || len(audit) != 4 || audit[0].Action != "connect" || audit[1].Action != "rotate" || audit[2].Action != "disconnect" || audit[3].Action != "connect" {
		t.Fatalf("credential lifecycle audit: %+v, %v", audit, err)
	}
}

func TestStoreFailsClosedOnMissingLooseOrIncorrectKey(t *testing.T) {
	cfg := testConfig(t)
	missing := cfg
	missing.KeyFile += ".missing"
	if _, err := Open(missing); err == nil {
		t.Fatal("missing key accepted")
	}
	if err := os.Chmod(cfg.KeyFile, 0644); err != nil {
		t.Fatal(err)
	}
	if _, err := Open(cfg); err == nil {
		t.Fatal("publicly readable key accepted")
	}
	if err := os.Chmod(cfg.KeyFile, 0600); err != nil {
		t.Fatal(err)
	}
	s := openTest(t, cfg)
	if _, err := Open(cfg); err == nil {
		t.Fatal("second store writer admitted")
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	wrongFirm := cfg
	wrongFirm.Firm = "other-firm"
	if _, err := Open(wrongFirm); err == nil {
		t.Fatal("encrypted store opened under another firm")
	}
	wrongKey := make([]byte, 32)
	rand.Read(wrongKey)
	if err := os.WriteFile(cfg.KeyFile, wrongKey, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := Open(cfg); err == nil {
		t.Fatal("incorrect key accepted for existing store")
	}
}

func TestSyntheticOutcomesEvictIndependentlyOfProviderActivity(t *testing.T) {
	cfg := testConfig(t)
	s := openTest(t, cfg)
	if _, err := s.Put(testActor, OpenAI, "synthetic-provider-key", DisclosureVersion); err != nil {
		t.Fatal(err)
	}
	base := time.Unix(100, 0).UTC()
	s.data.SyntheticRuns = make([]SyntheticRun, auditLimit)
	for i := range s.data.SyntheticRuns {
		s.data.SyntheticRuns[i] = SyntheticRun{At: base.Add(time.Duration(i) * time.Second), Provider: OpenAI, Succeeded: true}
	}
	recorded := base.Add(time.Duration(auditLimit) * time.Second)
	s.now = func() time.Time { return recorded }
	if err := s.RecordSyntheticRun(OpenAI, false); err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	reopened := openTest(t, cfg)
	events, runs, err := reopened.Activity(testActor.Firm)
	if err != nil {
		t.Fatal(err)
	}
	if len(events) != 1 || events[0].Action != "connect" {
		t.Fatal("recording a run changed provider lifecycle history")
	}
	if len(runs) != auditLimit || !runs[0].At.Equal(base.Add(time.Second)) {
		t.Fatal("only the oldest synthetic outcome should be evicted")
	}
	last := runs[len(runs)-1]
	if last.Succeeded || !last.At.Equal(recorded) {
		t.Fatal("the latest outcome failed to persist")
	}
}
