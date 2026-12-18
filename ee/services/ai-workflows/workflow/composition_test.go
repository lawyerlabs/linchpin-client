package workflow_test

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/workflow"
)

type connection struct{ generation string }

func (c *connection) Status(firm string, ref modelpolicy.ConnectionRef) modelpolicy.ConnectionStatus {
	return modelpolicy.ConnectionStatus{Connected: firm == "firm" && ref == "connection", Generation: c.generation}
}

func TestStandaloneComposition(t *testing.T) {
	var gate workflow.AdmissionGate
	conn := &connection{generation: "original"}
	policy, err := modelpolicy.New("firm", conn)
	if err != nil {
		t.Fatal(err)
	}
	grants := map[string]workflow.Grant{
		"docs-token": {Firm: "firm", Surface: "docs", Workflow: modelpolicy.RewriteSelection},
		"sign-token": {Firm: "firm", Surface: "sign", Workflow: modelpolicy.RewriteSelection},
	}
	var calls int
	var dispatchedGeneration string
	h := workflow.NewPolicyHandler("firm", &gate, func(_ context.Context, token string) (workflow.Grant, bool) {
		g, ok := grants[token]
		return g, ok
	}, policy, func(_ context.Context, _ string, _ modelpolicy.Execution) workflow.ResolvedRewrite {
		generation := conn.generation
		return workflow.ResolvedRewrite{Firm: "firm", Connection: "connection", Generation: generation, Model: "test-model", Route: "test-route", Run: func(context.Context, string) (string, error) {
			calls++
			if !gate.TryLock() {
				t.Error("provider was called under the admission gate")
				return "", nil
			}
			defer gate.Unlock()
			// Simulate an admin publication while an admitted operation is running.
			delete(grants, "docs-token")
			conn.generation = "rotated"
			dispatchedGeneration = generation
			return "Reply today.", nil
		}}
	})
	func() {
		gate.Lock()
		defer gate.Unlock()
		if err := policy.Approve(modelpolicy.CatalogEntry{ID: "approved", Connection: "connection", Model: "test-model", Route: "test-route", ProviderLabel: "Synthetic provider"}); err != nil {
			t.Fatal(err)
		}
		for _, surface := range []modelpolicy.Surface{"docs", "sign"} {
			if err := policy.Grant(surface, "approved"); err != nil {
				t.Fatal(err)
			}
			if err := policy.Assign(surface, modelpolicy.RewriteSelection, "approved"); err != nil {
				t.Fatal(err)
			}
		}
	}()
	request := func(method, token, suffix, body string, want int) *httptest.ResponseRecorder {
		t.Helper()
		r := httptest.NewRequest(method, "/v1/workflows/rewrite-selection/"+suffix, strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+token)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != want {
			t.Fatalf("%s %s: status %d, want %d: %s", method, suffix, w.Code, want, w.Body)
		}
		return w
	}
	body := func(token string) string {
		t.Helper()
		w := request(http.MethodGet, token, "descriptor", "", http.StatusOK)
		var d modelpolicy.Descriptor
		if err := json.Unmarshal(w.Body.Bytes(), &d); err != nil || d.Revision == "" {
			t.Fatalf("no disclosure revision: %s", w.Body)
		}
		return `{"policy_revision":"` + d.Revision + `","input":{"text":"Reply today.","goal":"make-concise"}}`
	}
	docsBody, signBody := body("docs-token"), body("sign-token")
	request(http.MethodPost, "docs-token", "runs", docsBody, http.StatusOK)
	if dispatchedGeneration != "original" {
		t.Fatalf("dispatched generation %q, want the admitted binding", dispatchedGeneration)
	}
	request(http.MethodPost, "docs-token", "runs", docsBody, http.StatusUnauthorized)
	request(http.MethodPost, "sign-token", "runs", signBody, http.StatusConflict)
	freshSignBody := body("sign-token")
	gate.Lock()
	policy.Revoke("approved")
	gate.Unlock()
	request(http.MethodPost, "sign-token", "runs", freshSignBody, http.StatusServiceUnavailable)
	if calls != 1 {
		t.Fatalf("provider invocations: %d, want just the admitted run", calls)
	}
}
