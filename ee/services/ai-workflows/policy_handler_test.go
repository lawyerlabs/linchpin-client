package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

type handlerConnectionStatus struct{}

func (handlerConnectionStatus) Status(firm string, ref modelpolicy.ConnectionRef) modelpolicy.ConnectionStatus {
	if firm == "firm-a" && ref == "private-connection" {
		return modelpolicy.ConnectionStatus{Connected: true, Generation: "private-generation"}
	}
	return modelpolicy.ConnectionStatus{}
}

func TestPolicyHandlerChecksDisclosureBeforeResolvingExactRoute(t *testing.T) {
	p, err := modelpolicy.New("firm-a", handlerConnectionStatus{})
	if err != nil {
		t.Fatal(err)
	}
	entry := modelpolicy.CatalogEntry{
		ID: "approved", Connection: "private-connection", Model: "private-model",
		Route: "private-route", ProviderLabel: "Approved provider",
	}
	for _, err := range []error{
		p.Approve(entry), p.Grant("docs", entry.ID), p.Assign("docs", modelpolicy.RewriteSelection, entry.ID),
	} {
		if err != nil {
			t.Fatal(err)
		}
	}
	resolutions, calls := 0, 0
	available := resolvedRewrite{
		firm: "firm-a", connection: entry.Connection, generation: "private-generation", model: entry.Model, route: entry.Route,
		run: func(_ context.Context, text string) (string, error) {
			calls++
			if text != "Please kindly reply by Friday." {
				t.Errorf("unexpected synthetic input: %q", text)
			}
			return "Please reply by Friday.", nil
		},
	}
	h := newPolicyHandler("firm-a", new(admissionGate), func(_ context.Context, token string) (grant, bool) {
		switch token {
		case "docs-fixture":
			return grant{firm: "firm-a", app: "docs", workflow: rewriteWorkflow}, true
		case "wrong-firm-fixture":
			return grant{firm: "firm-b", app: "docs", workflow: rewriteWorkflow}, true
		case "wrong-workflow-fixture":
			return grant{firm: "firm-a", app: "docs", workflow: "other"}, true
		default:
			return grant{}, false
		}
	}, p, func(_ context.Context, firm string, ex modelpolicy.Execution) resolvedRewrite {
		resolutions++
		if firm != "firm-a" || ex.ModelID != entry.ID || ex.Connection != entry.Connection ||
			ex.ConnectionGeneration != "private-generation" || ex.Model != entry.Model || ex.Route != entry.Route {
			t.Errorf("resolver received the wrong execution: %s %+v", firm, ex)
		}
		return available
	})
	request := func(method, suffix, token, body string, status int) *httptest.ResponseRecorder {
		t.Helper()
		req := httptest.NewRequest(method, "/v1/workflows/rewrite-selection/"+suffix, strings.NewReader(body))
		req.Header.Set("Authorization", "Bearer "+token)
		res := httptest.NewRecorder()
		h.ServeHTTP(res, req)
		if res.Code != status || res.Header().Get("Cache-Control") != "no-store" {
			t.Fatalf("%s %s: %d %s", method, suffix, res.Code, res.Body)
		}
		return res
	}
	for token, status := range map[string]int{
		"unknown-fixture": http.StatusUnauthorized, "wrong-firm-fixture": http.StatusForbidden,
		"wrong-workflow-fixture": http.StatusForbidden,
	} {
		request(http.MethodGet, "descriptor", token, "", status)
		request(http.MethodPost, "runs", token, validBody, status)
	}
	res := request(http.MethodGet, "descriptor", "docs-fixture", "", http.StatusOK)
	var d modelpolicy.Descriptor
	dec := json.NewDecoder(res.Body)
	dec.DisallowUnknownFields()
	if err := dec.Decode(&d); err != nil || d.Workflow != modelpolicy.RewriteSelection ||
		d.ProviderLabel != entry.ProviderLabel || d.Revision == "" {
		t.Fatalf("invalid descriptor: %+v, %v", d, err)
	}
	request(http.MethodPost, "runs", "docs-fixture", validBody, http.StatusConflict)
	if resolutions != 0 || calls != 0 {
		t.Fatalf("resolved %d times, dispatched %d times before authorization", resolutions, calls)
	}

	body := strings.Replace(validBody, "test-revision", d.Revision, 1)
	res = request(http.MethodPost, "runs", "docs-fixture", body, http.StatusOK)
	if got := strings.TrimSpace(res.Body.String()); got != `{"result":{"suggested_text":"Please reply by Friday."}}` {
		t.Fatalf("unexpected rewrite: %s", got)
	}
	// Reject any binding inconsistent with the authorized execution, even if
	// the resolver returns a callable rewrite.
	original := available
	for _, alter := range []func(*resolvedRewrite){
		func(r *resolvedRewrite) { r.generation = "rotated-generation" },
		func(r *resolvedRewrite) { r.connection = "other-connection" },
		func(r *resolvedRewrite) { r.model = "other-model" },
		func(r *resolvedRewrite) { r.route = "other-route" },
		func(r *resolvedRewrite) { *r = resolvedRewrite{} },
	} {
		available = original
		alter(&available)
		res = request(http.MethodPost, "runs", "docs-fixture", body, http.StatusServiceUnavailable)
		if got := strings.TrimSpace(res.Body.String()); got != `{"error":"provider_not_approved"}` {
			t.Fatalf("unexpected resolution error: %s", got)
		}
	}
	if resolutions != 6 || calls != 1 {
		t.Fatalf("resolved %d times, dispatched %d times", resolutions, calls)
	}
}
