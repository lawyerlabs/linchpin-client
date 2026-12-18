package providerconn

import (
	"errors"
	"testing"
)

func TestDisclosureUpgradeRetainsHistoryButDeniesUntilCurrentAcknowledgment(t *testing.T) {
	cfg := testConfig(t)
	s := openTest(t, cfg)
	const key = "synthetic-before-notice-upgrade"
	old, err := s.Put(testActor, OpenAI, key, DisclosureVersion)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	// This fake ID is test-only. Production still ships the first notice.
	next := disclosurePolicy{current: "synthetic-reviewed-next-notice", historical: []string{DisclosureVersion}}
	upgraded, err := openWithDisclosure(cfg, next)
	if err != nil {
		t.Fatalf("known historical acknowledgment prevented startup: %v", err)
	}
	defer upgraded.Close()
	status, err := upgraded.Status(testActor, OpenAI)
	if err != nil || status.Connected || status.AcknowledgedVersion != DisclosureVersion {
		t.Fatal("historical credential was lost or reported active")
	}
	if connections, err := upgraded.Connections(testActor.Firm); err != nil || len(connections) != 0 {
		t.Fatal("historical acknowledgment appeared in available connections")
	}
	if upgraded.Lookup(testActor.Firm, old.Ref).Connected {
		t.Fatal("historical acknowledgment passed the active policy projection")
	}
	if _, key, err := upgraded.Resolve(testActor.Firm, old.Ref, old.Generation); key != "" || !errors.Is(err, ErrUnavailable) {
		t.Fatal("historical acknowledgment resolved a credential")
	}
	if _, err := upgraded.Put(testActor, OpenAI, key, DisclosureVersion); !errors.Is(err, ErrDisclosure) {
		t.Fatal("historical notice could still authorize a write")
	}
	if _, err := upgraded.BeginOpenRouter(testActor, DisclosureVersion); !errors.Is(err, ErrDisclosure) {
		t.Fatal("historical notice could still authorize OpenRouter Connect")
	}
	current, err := upgraded.Put(testActor, OpenAI, key, next.current)
	if err != nil || current.Ref != old.Ref || current.Generation == old.Generation {
		t.Fatal("current acknowledgment failed to rotate the generation")
	}
	if err := upgraded.Close(); err != nil {
		t.Fatal(err)
	}
	reopened, err := openWithDisclosure(cfg, next)
	if err != nil {
		t.Fatalf("historical audit prevented restart: %v", err)
	}
	defer reopened.Close()
	audit, err := reopened.Audit(testActor)
	if err != nil || len(audit) != 2 || audit[0].AcknowledgedVersion != DisclosureVersion || audit[1].AcknowledgedVersion != next.current {
		t.Fatal("audit did not retain both acknowledgment versions")
	}
	if _, got, err := reopened.Resolve(testActor.Firm, current.Ref, current.Generation); err != nil || got != key {
		t.Fatal("active credential did not resolve after current acknowledgment")
	}
	if _, _, err := reopened.Resolve(testActor.Firm, old.Ref, old.Generation); !errors.Is(err, ErrUnavailable) {
		t.Fatal("old generation revived after acknowledgment")
	}
}
