package modelpolicy

import (
	"encoding/json"
	"errors"
	"strings"
	"sync"
	"testing"
)

// fakeConnections stands in for #52's provider connections. It holds only
// opaque references and a generation; no credential ever enters this package.
type fakeConnections struct {
	mu    sync.Mutex
	state map[ConnectionRef]ConnectionStatus
}

func (f *fakeConnections) Status(owner string, ref ConnectionRef) ConnectionStatus {
	if owner != firm {
		return ConnectionStatus{}
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.state[ref]
}

func (f *fakeConnections) set(ref ConnectionRef, s ConnectionStatus) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.state[ref] = s
}

const (
	firm   = "firm-a"
	docs   = Surface("docs")
	sign   = Surface("sign")
	connA  = ConnectionRef("conn-openrouter-1")
	connB  = ConnectionRef("conn-omniroute-1")
	modelA = ModelID("glm-fireworks-zdr")
	modelB = ModelID("other-approved")
	routeA = "fireworks-no-fallback-zdr"
)

var (
	docsCaller = Caller{Firm: firm, Surface: docs}
	signCaller = Caller{Firm: firm, Surface: sign}
)

func entry(id ModelID, conn ConnectionRef) CatalogEntry {
	return CatalogEntry{ID: id, Connection: conn, Model: "provider/" + string(id), Route: routeA, ProviderLabel: "OpenRouter via Fireworks"}
}

// setup returns a policy with modelA and modelB approved, granted to docs
// and sign, and modelA assigned to rewrite-selection on both surfaces.
func setup(t *testing.T) (*Policy, *fakeConnections) {
	t.Helper()
	conns := &fakeConnections{state: map[ConnectionRef]ConnectionStatus{
		connA: {Connected: true, Generation: "g1"},
		connB: {Connected: true, Generation: "g1"},
	}}
	p, err := New(firm, conns)
	must(t, err)
	must(t, p.Approve(entry(modelA, connA)))
	must(t, p.Approve(entry(modelB, connB)))
	for _, s := range []Surface{docs, sign} {
		must(t, p.Grant(s, modelA))
		must(t, p.Grant(s, modelB))
		must(t, p.Assign(s, RewriteSelection, modelA))
	}
	return p, conns
}

func must(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func revision(t *testing.T, p *Policy, c Caller) string {
	t.Helper()
	d, err := p.Describe(c, RewriteSelection)
	must(t, err)
	return d.Revision
}

func TestAssignedModelIsAuthorizedWithCurrentRevision(t *testing.T) {
	p, _ := setup(t)
	d, err := p.Describe(docsCaller, RewriteSelection)
	must(t, err)
	if d.ProviderLabel == "" || d.Revision == "" {
		t.Fatalf("descriptor lacks disclosure: %+v", d)
	}
	ex, err := p.Authorize(docsCaller, RewriteSelection, d.Revision)
	must(t, err)
	if ex.Connection != connA || ex.ConnectionGeneration != "g1" || ex.ModelID != modelA || ex.Model != entry(modelA, connA).Model || ex.Route != routeA {
		t.Fatalf("authorized a different route than assigned: %+v", ex)
	}
}

func TestDescriptorExposesNoRoutingDetails(t *testing.T) {
	p, _ := setup(t)
	d, err := p.Describe(docsCaller, RewriteSelection)
	must(t, err)
	raw, err := json.Marshal(d)
	must(t, err)
	for _, hidden := range []string{string(connA), routeA, "provider/" + string(modelA)} {
		if strings.Contains(string(raw), hidden) {
			t.Fatalf("descriptor %s exposes %q", raw, hidden)
		}
	}
}

func TestDefaultDeny(t *testing.T) {
	conns := &fakeConnections{state: map[ConnectionRef]ConnectionStatus{connA: {Connected: true, Generation: "g1"}}}
	p, err := New(firm, conns)
	must(t, err)

	// A connected provider approves nothing.
	if err := p.Grant(docs, modelA); !errors.Is(err, ErrNotApproved) {
		t.Fatalf("grant without approval: %v", err)
	}
	must(t, p.Approve(entry(modelA, connA)))
	// An approved model reaches no surface until granted.
	if err := p.Assign(docs, RewriteSelection, modelA); !errors.Is(err, ErrNotGranted) {
		t.Fatalf("assign without grant: %v", err)
	}
	must(t, p.Grant(docs, modelA))
	// A grant alone does not pick a model for a named workflow.
	if _, err := p.Describe(docsCaller, RewriteSelection); !errors.Is(err, ErrNotAssigned) {
		t.Fatalf("describe without assignment: %v", err)
	}
	if _, err := p.Authorize(docsCaller, RewriteSelection, "anything"); !errors.Is(err, ErrNotAssigned) {
		t.Fatalf("authorize without assignment: %v", err)
	}
	must(t, p.Assign(docs, RewriteSelection, modelA))
	// A new surface still starts with no access.
	if _, err := p.Describe(signCaller, RewriteSelection); !errors.Is(err, ErrNotAssigned) {
		t.Fatalf("new surface inherited access: %v", err)
	}
}

func TestOtherFirmIsForbidden(t *testing.T) {
	p, _ := setup(t)
	rev := revision(t, p, docsCaller)
	other := Caller{Firm: "firm-b", Surface: docs}
	if _, err := p.Describe(other, RewriteSelection); !errors.Is(err, ErrForbidden) {
		t.Fatalf("describe for other firm: %v", err)
	}
	if _, err := p.Authorize(other, RewriteSelection, rev); !errors.Is(err, ErrForbidden) {
		t.Fatalf("authorize for other firm: %v", err)
	}
}

func TestConnectionStatusIsFirmScoped(t *testing.T) {
	_, conns := setup(t)
	other := Caller{Firm: "firm-b", Surface: docs}
	p, err := New(other.Firm, conns)
	must(t, err)
	must(t, p.Approve(entry(modelA, connA)))
	must(t, p.Grant(docs, modelA))
	must(t, p.Assign(docs, RewriteSelection, modelA))
	if _, err := p.Describe(other, RewriteSelection); !errors.Is(err, ErrDisconnected) {
		t.Fatalf("descriptor for another firm's connection: %v", err)
	}
}

func TestPolicyChangesDenyEarlierRevisions(t *testing.T) {
	for _, tc := range []struct {
		name   string
		change func(*Policy, *fakeConnections) error
		want   error
	}{
		{"model revoked", func(p *Policy, _ *fakeConnections) error { p.Revoke(modelA); return nil }, ErrNotAssigned},
		{"surface grant removed", func(p *Policy, _ *fakeConnections) error { p.Ungrant(docs, modelA); return nil }, ErrNotAssigned},
		{"assignment removed", func(p *Policy, _ *fakeConnections) error { p.Unassign(docs, RewriteSelection); return nil }, ErrNotAssigned},
		{"assignment changed", func(p *Policy, _ *fakeConnections) error { return p.Assign(docs, RewriteSelection, modelB) }, ErrStalePolicy},
		{"provider disconnected", func(_ *Policy, c *fakeConnections) error {
			c.set(connA, ConnectionStatus{Generation: "g1"})
			return nil
		}, ErrDisconnected},
		{"provider reconnected", func(_ *Policy, c *fakeConnections) error {
			c.set(connA, ConnectionStatus{Connected: true, Generation: "g2"})
			return nil
		}, ErrStalePolicy},
		{"model revoked and restored", func(p *Policy, _ *fakeConnections) error {
			p.Revoke(modelA)
			for _, err := range []error{p.Approve(entry(modelA, connA)), p.Grant(docs, modelA), p.Assign(docs, RewriteSelection, modelA)} {
				if err != nil {
					return err
				}
			}
			return nil
		}, ErrStalePolicy},
	} {
		t.Run(tc.name, func(t *testing.T) {
			p, conns := setup(t)
			rev := revision(t, p, docsCaller)
			must(t, tc.change(p, conns))
			ex, err := p.Authorize(docsCaller, RewriteSelection, rev)
			if !errors.Is(err, tc.want) {
				t.Fatalf("got %+v, %v; want %v", ex, err, tc.want)
			}
			if ex != (Execution{}) {
				t.Fatalf("denial returned a route: %+v", ex)
			}
		})
	}
}

func TestMissingConnectionGenerationDeniesExecution(t *testing.T) {
	p, conns := setup(t)
	rev := revision(t, p, docsCaller)
	conns.set(connA, ConnectionStatus{Connected: true})
	if _, err := p.Describe(docsCaller, RewriteSelection); !errors.Is(err, ErrDisconnected) {
		t.Fatalf("descriptor for an unversioned connection: %v", err)
	}
	if ex, err := p.Authorize(docsCaller, RewriteSelection, rev); !errors.Is(err, ErrDisconnected) || ex != (Execution{}) {
		t.Fatalf("authorization for an unversioned connection: %+v, %v", ex, err)
	}
}

func TestMissingConnectionStoreDeniesExecution(t *testing.T) {
	p, err := New(firm, nil)
	must(t, err)
	must(t, p.Approve(entry(modelA, connA)))
	must(t, p.Grant(docs, modelA))
	must(t, p.Assign(docs, RewriteSelection, modelA))
	if ex, err := p.Authorize(docsCaller, RewriteSelection, "old"); !errors.Is(err, ErrDisconnected) || ex != (Execution{}) {
		t.Fatalf("authorization without a connection store: %+v, %v", ex, err)
	}
}

func TestRebuiltPolicyRejectsEarlierRevision(t *testing.T) {
	original, _ := setup(t)
	rev := revision(t, original, docsCaller)
	original.Revoke(modelA)
	// A restored catalog can replay the same edits against the same durable
	// connection. Rebuilding the in-memory policy must not revive a revision.
	rebuilt, _ := setup(t)
	if ex, err := rebuilt.Authorize(docsCaller, RewriteSelection, rev); !errors.Is(err, ErrStalePolicy) || ex != (Execution{}) {
		t.Fatalf("authorization with a revision from an earlier policy: %+v, %v", ex, err)
	}
}

func TestStaleRevisionIsDenied(t *testing.T) {
	p, _ := setup(t)
	rev := revision(t, p, docsCaller)
	for _, bad := range []string{"", "p3", rev + "x", revision(t, p, signCaller)} {
		if _, err := p.Authorize(docsCaller, RewriteSelection, bad); !errors.Is(err, ErrStalePolicy) {
			t.Fatalf("revision %q: %v", bad, err)
		}
	}
}

func TestUnrelatedChangesKeepRevision(t *testing.T) {
	p, _ := setup(t)
	before := revision(t, p, docsCaller)
	p.Unassign(sign, RewriteSelection)
	p.Ungrant(docs, modelB)
	if after := revision(t, p, docsCaller); after != before {
		t.Fatalf("unrelated change invalidated docs revision")
	}
	if revision(t, p, docsCaller) == "" {
		t.Fatal("empty revision")
	}
}

func TestRevokedModelIsBlockedEverywhereWithoutReplacement(t *testing.T) {
	p, _ := setup(t)
	revs := map[Caller]string{docsCaller: revision(t, p, docsCaller), signCaller: revision(t, p, signCaller)}
	p.Revoke(modelA)
	for c, rev := range revs {
		if ex, err := p.Authorize(c, RewriteSelection, rev); !errors.Is(err, ErrNotAssigned) || ex != (Execution{}) {
			t.Fatalf("%s: revoked model replaced or allowed: %+v, %v", c.Surface, ex, err)
		}
		if _, err := p.Describe(c, RewriteSelection); !errors.Is(err, ErrNotAssigned) {
			t.Fatalf("%s: describe after revoke: %v", c.Surface, err)
		}
	}
	// Re-approval restores no grant or assignment on its own.
	must(t, p.Approve(entry(modelA, connA)))
	if err := p.Assign(docs, RewriteSelection, modelA); !errors.Is(err, ErrNotGranted) {
		t.Fatalf("re-approval restored a grant: %v", err)
	}
}

func TestCatalogRequiresOneExplicitRoute(t *testing.T) {
	p, _ := setup(t)
	for _, route := range []string{"", " ", "auto", "DEFAULT", "fallback", "route-a,route-b", "route-a|route-b"} {
		e := entry("invalid-route", connA)
		e.Route = route
		if err := p.Approve(e); !errors.Is(err, ErrInvalid) {
			t.Fatalf("approved an implicit or ambiguous route %q: %v", route, err)
		}
	}
}

func TestCatalogRejectsUnsafeChanges(t *testing.T) {
	p, _ := setup(t)
	// Replacing an approved entry in place would silently move its grants.
	if err := p.Approve(entry(modelA, connB)); !errors.Is(err, ErrInvalid) {
		t.Fatalf("in-place replacement: %v", err)
	}
	bad := entry("x", connA)
	bad.Connection = ""
	if err := p.Approve(bad); !errors.Is(err, ErrInvalid) {
		t.Fatalf("missing connection: %v", err)
	}
	if err := p.Assign(docs, "summarize-matter-notes", modelA); !errors.Is(err, ErrInvalid) {
		t.Fatalf("unsupported workflow: %v", err)
	}
	if err := p.Grant("", modelA); !errors.Is(err, ErrInvalid) {
		t.Fatalf("empty surface: %v", err)
	}
}

func TestErrorsCarryNoConnectionDetails(t *testing.T) {
	p, conns := setup(t)
	rev := revision(t, p, docsCaller)
	conns.set(connA, ConnectionStatus{Generation: "g1"})
	_, err := p.Authorize(docsCaller, RewriteSelection, rev)
	if err == nil || strings.Contains(err.Error(), string(connA)) {
		t.Fatalf("unexpected error %v", err)
	}
}

func TestConcurrentUse(t *testing.T) {
	p, conns := setup(t)
	var wg sync.WaitGroup
	for i := 0; i < 8; i++ {
		wg.Add(2)
		go func() {
			defer wg.Done()
			if d, err := p.Describe(docsCaller, RewriteSelection); err == nil {
				_, _ = p.Authorize(docsCaller, RewriteSelection, d.Revision)
			}
		}()
		go func() {
			defer wg.Done()
			_ = p.Assign(docs, RewriteSelection, modelB)
			conns.set(connB, ConnectionStatus{Connected: true, Generation: "g3"})
			_ = p.Assign(docs, RewriteSelection, modelA)
		}()
	}
	wg.Wait()
}

func TestAnswerFromSourcesAssignAuthorize(t *testing.T) {
	p, conns := setup(t)
	caller := Caller{Firm: firm, Surface: StaffAssistant}
	must(t, p.Grant(StaffAssistant, modelA))
	must(t, p.Assign(StaffAssistant, AnswerFromSources, modelA))
	d, err := p.Describe(caller, AnswerFromSources)
	must(t, err)
	if d.Workflow != AnswerFromSources || d.Revision == "" {
		t.Fatalf("unexpected descriptor: %+v", d)
	}
	ex, err := p.Authorize(caller, AnswerFromSources, d.Revision)
	must(t, err)
	if ex.ModelID != modelA || ex.Connection != connA || ex.ConnectionGeneration != "g1" || ex.Route != routeA {
		t.Fatalf("unexpected execution: %+v", ex)
	}
	// Stale revision fails closed.
	if _, err := p.Authorize(caller, AnswerFromSources, "mp1-stale"); !errors.Is(err, ErrStalePolicy) {
		t.Fatalf("stale revision: %v", err)
	}
	// Unassigned surface fails closed.
	if _, err := p.Describe(Caller{Firm: firm, Surface: docs}, AnswerFromSources); !errors.Is(err, ErrNotAssigned) {
		t.Fatalf("unassigned: %v", err)
	}
	// Credential generation change makes the revision stale.
	conns.set(connA, ConnectionStatus{Connected: true, Generation: "g2"})
	if _, err := p.Authorize(caller, AnswerFromSources, d.Revision); !errors.Is(err, ErrStalePolicy) {
		t.Fatalf("generation change: %v", err)
	}
	// Revocation removes the assignment.
	p.Revoke(modelA)
	if _, err := p.Describe(caller, AnswerFromSources); err == nil {
		t.Fatal("revoked model still describes")
	}
}
