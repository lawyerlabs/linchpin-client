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

func TestCompletionDispatchRequiresExactBinding(t *testing.T) {
	var gate workflow.AdmissionGate
	conn := &connection{generation: "g1"}
	policy, err := modelpolicy.New("firm", conn)
	if err != nil {
		t.Fatal(err)
	}
	grants := map[string]workflow.Grant{
		"assistant-token": {Firm: "firm", Surface: modelpolicy.StaffAssistant, Workflow: modelpolicy.AnswerFromSources},
	}
	var calls int
	bind := func(_ context.Context, _ string, ex modelpolicy.Execution) workflow.ResolvedCompletion {
		return workflow.ResolvedCompletion{Firm: "firm", Connection: ex.Connection, Generation: ex.ConnectionGeneration,
			Model: ex.Model, Route: ex.Route,
			Complete: func(_ context.Context, msgs []workflow.CompletionMessage) (string, error) {
				calls++
				if len(msgs) != 2 || msgs[1].Role != "user" {
					t.Errorf("unexpected messages: %+v", msgs)
				}
				return "The lease ends on 31 March 2027 [1].", nil
			}}
	}
	h := workflow.NewCompletionHandler("firm", &gate, func(_ context.Context, token string) (workflow.Grant, bool) {
		g, ok := grants[token]
		return g, ok
	}, policy, bind)
	func() {
		gate.Lock()
		defer gate.Unlock()
		if err := policy.Approve(modelpolicy.CatalogEntry{ID: "approved", Connection: "connection", Model: "test-model", Route: "test-route", ProviderLabel: "Synthetic provider"}); err != nil {
			t.Fatal(err)
		}
		if err := policy.Grant(modelpolicy.StaffAssistant, "approved"); err != nil {
			t.Fatal(err)
		}
		if err := policy.Assign(modelpolicy.StaffAssistant, modelpolicy.AnswerFromSources, "approved"); err != nil {
			t.Fatal(err)
		}
	}()
	post := func(token, body string) *httptest.ResponseRecorder {
		t.Helper()
		r := httptest.NewRequest(http.MethodPost, "/v1/workflows/answer-from-sources/completions", strings.NewReader(body))
		r.Header.Set("Authorization", "Bearer "+token)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		return w
	}
	// Stale revision: zero provider calls.
	w := post("assistant-token", `{"policy_revision":"mp1-stale","messages":[{"role":"user","content":"When does the lease end?"}]}`)
	if w.Code != http.StatusConflict || calls != 0 {
		t.Fatalf("stale: status %d calls %d body %s", w.Code, calls, w.Body)
	}
	// Unknown caller: zero provider calls.
	w = post("nope", `{"policy_revision":"x","messages":[{"role":"user","content":"hi"}]}`)
	if w.Code != http.StatusUnauthorized || calls != 0 {
		t.Fatalf("unauthenticated: status %d calls %d", w.Code, calls)
	}
	// Unknown field: rejected before admission.
	w = post("assistant-token", `{"policy_revision":"x","messages":[{"role":"user","content":"hi"}],"model":"other"}`)
	if w.Code != http.StatusBadRequest || calls != 0 {
		t.Fatalf("unknown field: status %d calls %d", w.Code, calls)
	}
	// Happy path uses the descriptor revision.
	d, err := policy.Describe(modelpolicy.Caller{Firm: "firm", Surface: modelpolicy.StaffAssistant}, modelpolicy.AnswerFromSources)
	if err != nil {
		t.Fatal(err)
	}
	w = post("assistant-token", `{"policy_revision":"`+d.Revision+`","messages":[{"role":"tool","content":"The lease ends on 31 March 2027."},{"role":"user","content":"When does the lease end?"}]}`)
	if w.Code != http.StatusOK || calls != 1 {
		t.Fatalf("dispatch: status %d calls %d body %s", w.Code, calls, w.Body)
	}
	var out map[string]string
	if err := json.Unmarshal(w.Body.Bytes(), &out); err != nil || !strings.Contains(out["completion"], "[1]") {
		t.Fatalf("bad completion response: %v %s", err, w.Body)
	}
	// Generation rotation makes the old revision stale: zero new calls.
	conn.generation = "g2"
	w = post("assistant-token", `{"policy_revision":"`+d.Revision+`","messages":[{"role":"user","content":"When does the lease end?"}]}`)
	if w.Code != http.StatusConflict || calls != 1 {
		t.Fatalf("rotated: status %d calls %d", w.Code, calls)
	}
	// A resolver echoing a different route fails closed.
	badBind := func(_ context.Context, _ string, ex modelpolicy.Execution) workflow.ResolvedCompletion {
		r := bind(context.Background(), "firm", ex)
		r.Route = "other-route"
		return r
	}
	h2 := workflow.NewCompletionHandler("firm", &gate, func(_ context.Context, token string) (workflow.Grant, bool) {
		g, ok := grants[token]
		return g, ok
	}, policy, badBind)
	d2, err := policy.Describe(modelpolicy.Caller{Firm: "firm", Surface: modelpolicy.StaffAssistant}, modelpolicy.AnswerFromSources)
	if err != nil {
		t.Fatal(err)
	}
	r := httptest.NewRequest(http.MethodPost, "/v1/workflows/answer-from-sources/completions",
		strings.NewReader(`{"policy_revision":"`+d2.Revision+`","messages":[{"role":"user","content":"hi"}]}`))
	r.Header.Set("Authorization", "Bearer assistant-token")
	w2 := httptest.NewRecorder()
	h2.ServeHTTP(w2, r)
	if w2.Code != http.StatusServiceUnavailable || calls != 1 {
		t.Fatalf("route mismatch: status %d calls %d", w2.Code, calls)
	}
}

func TestCompletionMissingGateFailsClosed(t *testing.T) {
	h := workflow.NewCompletionHandler("firm", nil, nil, nil, nil)
	r := httptest.NewRequest(http.MethodPost, "/v1/workflows/answer-from-sources/completions", strings.NewReader(`{}`))
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != http.StatusServiceUnavailable {
		t.Fatalf("status %d, want 503", w.Code)
	}
}
