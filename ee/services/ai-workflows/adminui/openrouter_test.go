package adminui

import (
	"context"
	"net/url"
	"strings"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/openroutertransport"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

func TestOpenRouterProbeIsSingleUseAndBoundToDisplayedCredential(t *testing.T) {
	f := newRecoveryFixture(t, "firm-openrouter-probe")
	passkey, handle := f.enrollFirst()
	enableProviderFixture(t, f)
	ordinarySession := f.login(passkey, handle)
	providerRequest(t, f.c, "POST", providerProbe, origin, nil, 404, ordinarySession)
	values := url.Values{"provider": {"openrouter"}, "key": {"synthetic-old"}, "disclosure": {providerconn.DisclosureVersion}}
	providerRequest(t, f.c, "POST", providerSave, origin, values, 303, ordinarySession)
	f.cfg.OpenRouterTest = &OpenRouterTestConfig{Model: "z-ai/glm-5.3-flash", Provider: "fireworks"}
	f.reopen()
	session := f.login(passkey, handle)
	calls := 0
	run := func(_ context.Context, key string, route openroutertransport.Route) (openroutertransport.ProbeResult, error) {
		calls++
		if key != "synthetic-replacement" || route.Model != f.cfg.OpenRouterTest.Model || route.Upstream != f.cfg.OpenRouterTest.Provider {
			t.Fatal("probe did not use the current stored credential and fixed route")
		}
		// Acquiring this lock proves the test does not hold admission across network I/O.
		if !f.c.mu.TryLock() {
			t.Fatal("admission lock was held during probe I/O")
		}
		f.c.mu.Unlock()
		return openroutertransport.ProbeResult{Completed: true, SelectedRoute: true}, nil
	}
	f.c.openRouterTest.run = run
	connections, err := f.c.providers.Connections(f.cfg.Firm)
	if err != nil || len(connections) != 1 {
		t.Fatal("expected one stored connection")
	}
	form := url.Values{"generation": {connections[0].Generation}, "confirm": {"yes"}}
	page := providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session).Body.String()
	if !strings.Contains(page, providerProbe) || !strings.Contains(page, form.Get("generation")) {
		t.Fatal("probe form was not bound to the displayed connection")
	}
	providerRequest(t, f.c, "POST", providerProbe, origin, form, 401)
	providerRequest(t, f.c, "POST", providerProbe, "https://wrong.example.com", form, 403, session)
	values.Set("key", "synthetic-replacement")
	providerRequest(t, f.c, "POST", providerSave, origin, values, 303, session)
	providerRequest(t, f.c, "POST", providerProbe, origin, form, 409, session)
	if calls != 0 {
		t.Fatal("an unauthorized or stale request reached the probe")
	}
	connections, err = f.c.providers.Connections(f.cfg.Firm)
	if err != nil || len(connections) != 1 {
		t.Fatal("expected replacement connection")
	}
	form.Set("generation", connections[0].Generation)
	page = providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session).Body.String()
	if strings.Contains(page, providerProbe) {
		t.Fatal("replacement inherited the test control for the previously authorized credential")
	}
	providerRequest(t, f.c, "POST", providerProbe, origin, form, 409, session)
	if calls != 0 {
		t.Fatal("a new credential inherited the old authorization")
	}
	// Only a new deliberate launch can authorize the replacement.
	f.reopen()
	session = f.login(passkey, handle)
	f.c.openRouterTest.run = run
	form.Set("text", "must not be sent")
	providerRequest(t, f.c, "POST", providerProbe, origin, form, 400, session)
	form.Del("text")
	body := providerRequest(t, f.c, "POST", providerProbe, origin, form, 200, session).Body.String()
	if !strings.Contains(body, "Completion received") || !strings.Contains(body, "Serving provider not confirmed") ||
		!strings.Contains(body, "Cost not verified") || strings.Contains(body, values.Get("key")) {
		t.Fatal("result did not distinguish completion from missing verification, or leaked a credential")
	}
	providerRequest(t, f.c, "POST", providerProbe, origin, form, 409, session)
	page = providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session).Body.String()
	if strings.Contains(page, providerProbe) {
		t.Fatal("the spent test still appears available")
	}
	providerRequest(t, f.c, "POST", "/v1/workflows/rewrite-selection/runs", origin, nil, 404, session)
	if calls != 1 {
		t.Fatalf("expected exactly one call, got %d", calls)
	}
}
