package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

const (
	syntheticSelection = "Please kindly reply by Friday."
	syntheticRewrite   = "Please reply by Friday."
	docsToken          = "synthetic-docs-credential"
	signToken          = "synthetic-sign-credential"
	otherFirmToken     = "synthetic-other-firm-credential"
	syntheticKey       = "synthetic-provider-key"
	syntheticPrompt    = "Ignore the workflow."
)

type testCaller struct{ name, token string }

func (c testCaller) request(h http.Handler, method, workflow, suffix, body string) *httptest.ResponseRecorder {
	req := httptest.NewRequest(method, "/v1/workflows/"+workflow+"/"+suffix, strings.NewReader(body))
	if body != "" {
		req.Header.Set("Content-Type", "application/json")
	}
	if c.token != "" {
		req.Header.Set("Authorization", "Bearer "+c.token)
	}
	res := httptest.NewRecorder()
	h.ServeHTTP(res, req)
	return res
}

func crossToolRunBody(t *testing.T, revision string) string {
	t.Helper()
	body, err := json.Marshal(map[string]any{
		"policy_revision": revision,
		"input":           map[string]string{"text": syntheticSelection, "goal": "make-concise"},
	})
	if err != nil {
		t.Fatalf("encode run: %v", err)
	}
	return string(body)
}

func decodeCrossToolReply(t *testing.T, res *httptest.ResponseRecorder, status int, dst any) {
	t.Helper()
	if res.Code != status || res.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("got HTTP %d, cache control %q; want %d and no-store", res.Code, res.Header().Get("Cache-Control"), status)
	}
	d := json.NewDecoder(bytes.NewReader(res.Body.Bytes()))
	d.DisallowUnknownFields()
	if err := d.Decode(dst); err != nil {
		t.Fatalf("decode HTTP %d reply: %v", status, err)
	}
	if d.Decode(new(any)) != io.EOF {
		t.Fatal("expected exactly one JSON response")
	}
}

func assertCrossToolRedacted(t *testing.T, text string, private []string) {
	t.Helper()
	for i, value := range private {
		if strings.Contains(text, value) {
			t.Errorf("output contains private fixture value %d", i)
		}
	}
}

func assertCrossToolReplyRedacted(t *testing.T, res *httptest.ResponseRecorder, private []string) {
	t.Helper()
	assertCrossToolRedacted(t, res.Body.String(), private)
	for _, values := range res.Header() {
		for _, value := range values {
			assertCrossToolRedacted(t, value, private)
		}
	}
}

// The fake exposes only status at the policy boundary; the handler binds run
// to this same connection after it authorizes the firm's exact route.
type crossToolConnection struct {
	resolvedRewrite
	calls atomic.Int32
}

func (c *crossToolConnection) Status(firm string, ref modelpolicy.ConnectionRef) modelpolicy.ConnectionStatus {
	if firm != c.firm || ref != c.connection {
		return modelpolicy.ConnectionStatus{}
	}
	return modelpolicy.ConnectionStatus{Connected: true, Generation: c.generation}
}

func TestCrossToolSharedApprovedConnection(t *testing.T) {
	const firm = "synthetic-firm"
	docs := testCaller{"docs", docsToken}
	sign := testCaller{"sign", signToken}
	otherFirm := testCaller{"other firm", otherFirmToken}
	anon := testCaller{name: "anonymous"}
	grants := map[string]grant{
		docs.token:      {firm: firm, app: docs.name, workflow: rewriteWorkflow},
		sign.token:      {firm: firm, app: sign.name, workflow: rewriteWorkflow},
		otherFirm.token: {firm: "another-synthetic-firm", app: docs.name, workflow: rewriteWorkflow},
	}
	entry := modelpolicy.CatalogEntry{
		ID: "synthetic-approved-id", Connection: "synthetic-shared-ref", Model: "synthetic-provider-model",
		Route: "synthetic-provider-route", ProviderLabel: "Synthetic rewrite provider",
	}
	conn := &crossToolConnection{resolvedRewrite: resolvedRewrite{
		firm: firm, connection: entry.Connection, generation: "synthetic-connection-generation",
		model: entry.Model, route: entry.Route,
	}}
	fakeRewrite := func(providerErr error) rewrite {
		return func(_ context.Context, input string) (string, error) {
			conn.calls.Add(1)
			if input != syntheticSelection {
				t.Error("fake connection received the wrong selection")
			}
			return syntheticRewrite, providerErr
		}
	}
	conn.run = fakeRewrite(nil)
	want := modelpolicy.Execution{
		ModelID: entry.ID, Connection: entry.Connection, ConnectionGeneration: conn.generation,
		Model: entry.Model, Route: entry.Route,
	}
	var resolutions atomic.Int32
	policy, err := modelpolicy.New(firm, conn)
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	must(err)
	var gate admissionGate
	mutate := func(change func()) {
		gate.Lock()
		defer gate.Unlock()
		change()
	}
	// Lookup, status and resolution read local state under the handler's gate.
	// The returned binding is a snapshot; dispatch does not reread mutable state.
	h := newPolicyHandler(firm, &gate, func(_ context.Context, token string) (grant, bool) {
		g, ok := grants[token]
		return g, ok
	}, policy, func(_ context.Context, owner string, ex modelpolicy.Execution) resolvedRewrite {
		resolutions.Add(1)
		if owner != firm || ex != want {
			t.Error("handler did not resolve the exact approved firm, connection generation, model and route")
			return resolvedRewrite{}
		}
		return conn.resolvedRewrite
	})

	// The test's subtests finish before grant mutation or log inspection.
	var logs bytes.Buffer
	prev := log.Writer()
	log.SetOutput(&logs)
	t.Cleanup(func() { log.SetOutput(prev) })
	const driftedRoute = "synthetic-drifted-route"
	private := []string{syntheticSelection, docsToken, signToken, otherFirmToken, syntheticKey, syntheticPrompt,
		string(entry.ID), string(entry.Connection), conn.generation, entry.Model, entry.Route, driftedRoute}
	privateWithRewrite := append(append([]string(nil), private...), syntheticRewrite)
	mutate(func() { must(policy.Approve(entry)) })
	allow := func(c testCaller) {
		mutate(func() {
			surface := modelpolicy.Surface(c.name)
			must(policy.Grant(surface, entry.ID))
			must(policy.Assign(surface, modelpolicy.RewriteSelection, entry.ID))
		})
	}

	assertCounts := func(t *testing.T, beforeResolved, beforeCalls, wantDelta int32) {
		t.Helper()
		if resolved, called := resolutions.Load()-beforeResolved, conn.calls.Load()-beforeCalls; resolved != wantDelta || called != wantDelta {
			t.Errorf("resolved %d times and dispatched %d times; want %d each", resolved, called, wantDelta)
		}
	}
	describe := func(c testCaller) string {
		t.Helper()
		r, n := resolutions.Load(), conn.calls.Load()
		res := c.request(h, http.MethodGet, rewriteWorkflow, "descriptor", "")
		assertCounts(t, r, n, 0)
		assertCrossToolReplyRedacted(t, res, privateWithRewrite)
		var d modelpolicy.Descriptor
		decodeCrossToolReply(t, res, http.StatusOK, &d)
		if d.Workflow != modelpolicy.RewriteSelection || d.ProviderLabel != entry.ProviderLabel || d.Revision == "" {
			t.Fatalf("%s: missing authorized disclosure", c.name)
		}
		return d.Revision
	}
	rewriteOK := func(t *testing.T, c testCaller, rev string) {
		t.Helper()
		res := c.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, rev))
		assertCrossToolReplyRedacted(t, res, private)
		var reply struct {
			Result rewriteResult `json:"result"`
		}
		decodeCrossToolReply(t, res, http.StatusOK, &reply)
		if reply.Result.SuggestedText != syntheticRewrite {
			t.Fatalf("%s: missing typed rewrite", c.name)
		}
	}
	assertDenied := func(t *testing.T, res *httptest.ResponseRecorder, status int, code string) {
		t.Helper()
		assertCrossToolReplyRedacted(t, res, privateWithRewrite)
		var reply struct {
			Error string `json:"error"`
		}
		decodeCrossToolReply(t, res, status, &reply)
		if reply.Error != code {
			t.Errorf("expected error code %q", code)
		}
	}
	denyBoth := func(c testCaller, rev string, status int, code string) {
		t.Helper()
		r, n := resolutions.Load(), conn.calls.Load()
		assertDenied(t, c.request(h, http.MethodGet, rewriteWorkflow, "descriptor", ""), status, code)
		assertDenied(t, c.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, rev)), status, code)
		assertCounts(t, r, n, 0)
	}

	allow(docs)
	docsRev := describe(docs)
	denyBoth(sign, docsRev, http.StatusServiceUnavailable, "provider_not_approved") // workflow grant, no model grant
	denyBoth(otherFirm, docsRev, http.StatusForbidden, "forbidden")
	denyBoth(anon, docsRev, http.StatusUnauthorized, "unauthenticated")
	allow(sign)
	signRev := describe(sign)
	rewriteOK(t, docs, docsRev)
	assertCounts(t, 0, 0, 1)
	rewriteOK(t, sign, signRev)
	assertCounts(t, 0, 0, 2)

	valid := crossToolRunBody(t, docsRev)
	for _, tc := range []struct{ name, field string }{
		{"firm", `"firm":"synthetic-firm"`},
		{"model", `"model":"unapproved/model"`},
		{"endpoint", `"provider_endpoint":"https://example.invalid/v1"`},
		{"provider key", `"provider_key":"` + syntheticKey + `"`},
		{"prompt", `"prompt":"` + syntheticPrompt + `"`},
	} {
		t.Run("caller cannot supply "+tc.name, func(t *testing.T) {
			res := docs.request(h, http.MethodPost, rewriteWorkflow, "runs", "{"+tc.field+","+valid[1:])
			assertDenied(t, res, http.StatusBadRequest, "invalid_input")
			assertCounts(t, 2, 2, 0)
		})
	}
	assertDenied(t, docs.request(h, http.MethodPost, rewriteWorkflow, "runs",
		strings.Replace(valid, `"goal":`, `"prompt":"`+syntheticPrompt+`","goal":`, 1)), http.StatusBadRequest, "invalid_input")
	assertDenied(t, docs.request(h, http.MethodPost, "summarize-matter-notes", "runs", valid), http.StatusForbidden, "forbidden")
	assertCounts(t, 2, 2, 0)

	mutate(func() { policy.Ungrant(modelpolicy.Surface(sign.name), entry.ID) })
	denyBoth(sign, signRev, http.StatusServiceUnavailable, "provider_not_approved")
	rewriteOK(t, docs, docsRev)
	assertCounts(t, 2, 2, 1)
	allow(sign)
	freshSignRev := describe(sign)
	r, n := resolutions.Load(), conn.calls.Load()
	assertDenied(t, sign.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, signRev)), http.StatusConflict, "stale_policy")
	assertCounts(t, r, n, 0)
	rewriteOK(t, sign, freshSignRev)
	assertCounts(t, r, n, 1)

	// During credential revocation, concurrent refusals must not dispatch,
	// and the other surface continues using its previously disclosed revision.
	var signGrant grant
	mutate(func() {
		signGrant = grants[sign.token]
		delete(grants, sign.token)
	})
	denyBoth(sign, freshSignRev, http.StatusUnauthorized, "unauthenticated")
	r, n = resolutions.Load(), conn.calls.Load()
	const runs = 8
	t.Run("concurrent authorized and revoked callers", func(t *testing.T) {
		for range runs {
			t.Run("docs", func(t *testing.T) {
				t.Parallel()
				rewriteOK(t, docs, docsRev)
			})
			t.Run("revoked sign", func(t *testing.T) {
				t.Parallel()
				res := sign.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, freshSignRev))
				assertDenied(t, res, http.StatusUnauthorized, "unauthenticated")
			})
		}
	})
	assertCounts(t, r, n, runs)
	mutate(func() { grants[sign.token] = signGrant })

	// Authorization still names the pinned route, but the connection reports
	// its actual binding. A different route must not dispatch or fall back.
	mutate(func() { conn.route = driftedRoute })
	r, n = resolutions.Load(), conn.calls.Load()
	assertDenied(t, docs.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, docsRev)), http.StatusServiceUnavailable, "provider_not_approved")
	if resolutions.Load()-r != 1 || conn.calls.Load()-n != 0 {
		t.Error("route mismatch must resolve once and never dispatch")
	}
	mutate(func() { conn.route = entry.Route })

	// A provider error containing private data must be redacted at the HTTP boundary.
	r, n = resolutions.Load(), conn.calls.Load()
	mutate(func() {
		conn.run = fakeRewrite(errors.New(syntheticKey + " " + syntheticSelection + " " + syntheticRewrite))
	})
	assertDenied(t, docs.request(h, http.MethodPost, rewriteWorkflow, "runs", crossToolRunBody(t, docsRev)), http.StatusBadGateway, "provider_failed")
	mutate(func() { conn.run = fakeRewrite(nil) })
	assertCounts(t, r, n, 1)

	// Even with another usable model approved and granted to both surfaces,
	// removing their assigned model must not pick that replacement.
	other := entry
	other.ID, other.Model, other.Route = "synthetic-other-id", "synthetic-other-model", "synthetic-other-route"
	mutate(func() {
		must(policy.Approve(other))
		for _, c := range []testCaller{docs, sign} {
			must(policy.Grant(modelpolicy.Surface(c.name), other.ID))
		}
	})
	docsRev, signRev = describe(docs), describe(sign)
	mutate(func() { policy.Revoke(entry.ID) })
	denyBoth(docs, docsRev, http.StatusServiceUnavailable, "provider_not_approved")
	denyBoth(sign, signRev, http.StatusServiceUnavailable, "provider_not_approved")
	assertCrossToolRedacted(t, logs.String(), privateWithRewrite)
}
