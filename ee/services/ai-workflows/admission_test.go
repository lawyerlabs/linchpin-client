package main

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

type admissionConnection struct{ connected bool }

func (c *admissionConnection) Status(firm string, ref modelpolicy.ConnectionRef) modelpolicy.ConnectionStatus {
	return modelpolicy.ConnectionStatus{Connected: c.connected && firm == "firm-a" && ref == "connection-a", Generation: "generation-a"}
}

type admissionFixture struct {
	gate       *admissionGate
	policy     *modelpolicy.Policy
	caller     grant
	connection *admissionConnection
}

func newAdmissionFixture(t *testing.T) *admissionFixture {
	t.Helper()
	c := &admissionConnection{connected: true}
	p, err := modelpolicy.New("firm-a", c)
	if err != nil {
		t.Fatal(err)
	}
	for _, err := range []error{
		p.Approve(modelpolicy.CatalogEntry{ID: "model-a", Connection: "connection-a", Model: "provider/model-a", Route: "pinned-a", ProviderLabel: "Provider A"}),
		p.Grant("docs", "model-a"), p.Assign("docs", modelpolicy.RewriteSelection, "model-a"),
	} {
		if err != nil {
			t.Fatal(err)
		}
	}
	return &admissionFixture{new(admissionGate), p, grant{firm: "firm-a", app: "docs", workflow: rewriteWorkflow}, c}
}

func (f *admissionFixture) handler(run rewrite, resolved func()) http.Handler {
	return newPolicyHandler("firm-a", f.gate, func(_ context.Context, token string) (grant, bool) {
		return f.caller, token == "admission-fixture" && f.caller != (grant{})
	}, f.policy, func(_ context.Context, firm string, ex modelpolicy.Execution) resolvedRewrite {
		resolved()
		return resolvedRewrite{firm: "firm-a", connection: "connection-a", generation: "generation-a", model: "provider/model-a", route: "pinned-a", run: run}
	})
}

func admissionRequest(method, suffix string, body io.Reader) *http.Request {
	r := httptest.NewRequest(method, "/v1/workflows/rewrite-selection/"+suffix, body)
	r.Header.Set("Authorization", "Bearer admission-fixture")
	return r
}

func admissionBody(t *testing.T, h http.Handler) io.Reader {
	t.Helper()
	res := httptest.NewRecorder()
	h.ServeHTTP(res, admissionRequest(http.MethodGet, "descriptor", nil))
	var d modelpolicy.Descriptor
	if err := json.Unmarshal(res.Body.Bytes(), &d); err != nil || res.Code != http.StatusOK || d.Revision == "" {
		t.Fatalf("descriptor failed: %d %s (%v)", res.Code, res.Body, err)
	}
	return strings.NewReader(strings.Replace(validBody, "test-revision", d.Revision, 1))
}

type pausedAdmissionBody struct {
	body    io.Reader
	pause   sync.Once
	entered chan struct{}
	resume  <-chan struct{}
}

func (r *pausedAdmissionBody) Read(p []byte) (int, error) {
	r.pause.Do(func() {
		close(r.entered)
		<-r.resume
	})
	return r.body.Read(p)
}

func awaitAdmissionSignal(t *testing.T, ch <-chan struct{}, stage string) {
	t.Helper()
	select {
	case <-ch:
	case <-time.After(5 * time.Second):
		t.Fatalf("timed out at %s", stage)
	}
}

func TestWithdrawalBeforeDispatchAdmission(t *testing.T) {
	for _, tc := range []struct {
		name   string
		change func(*admissionFixture)
		status int
	}{
		{"caller revoked", func(f *admissionFixture) { f.caller = grant{} }, http.StatusUnauthorized},
		{"workflow permission withdrawn", func(f *admissionFixture) { f.caller.workflow = "other" }, http.StatusForbidden},
		{"caller moved to ungranted surface", func(f *admissionFixture) { f.caller.app = "sign" }, http.StatusServiceUnavailable},
		{"surface grant withdrawn", func(f *admissionFixture) { f.policy.Ungrant("docs", "model-a") }, http.StatusServiceUnavailable},
		{"assignment withdrawn", func(f *admissionFixture) { f.policy.Unassign("docs", modelpolicy.RewriteSelection) }, http.StatusServiceUnavailable},
		{"model revoked", func(f *admissionFixture) { f.policy.Revoke("model-a") }, http.StatusServiceUnavailable},
		{"connection disconnected", func(f *admissionFixture) { f.connection.connected = false }, http.StatusServiceUnavailable},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newAdmissionFixture(t)
			calls, resolutions := 0, 0
			h := f.handler(func(context.Context, string) (string, error) {
				calls++
				return "Unexpected dispatch.", nil
			}, func() { resolutions++ })
			resume := make(chan struct{})
			release := sync.OnceFunc(func() { close(resume) })
			defer release()
			body := &pausedAdmissionBody{body: admissionBody(t, h), entered: make(chan struct{}), resume: resume}
			res, done := httptest.NewRecorder(), make(chan struct{})
			go func() {
				defer close(done)
				h.ServeHTTP(res, admissionRequest(http.MethodPost, "runs", body))
			}()
			awaitAdmissionSignal(t, body.entered, "request body read after initial authentication")
			changed := make(chan struct{})
			go func() {
				f.gate.Lock()
				tc.change(f)
				f.gate.Unlock()
				close(changed)
			}()
			awaitAdmissionSignal(t, changed, "withdrawal before admission")
			release()
			awaitAdmissionSignal(t, done, "request completion")
			if res.Code != tc.status || resolutions != 0 || calls != 0 {
				t.Fatalf("status %d (%s), resolutions %d, provider calls %d", res.Code, res.Body, resolutions, calls)
			}
		})
	}
}

func TestAdmittedRunMayCompleteAfterRevocation(t *testing.T) {
	f := newAdmissionFixture(t)
	entered, resume := make(chan struct{}), make(chan struct{})
	release := sync.OnceFunc(func() { close(resume) })
	defer release()
	h := f.handler(func(context.Context, string) (string, error) {
		close(entered)
		<-resume
		return "Please reply by Friday.", nil
	}, func() {
		if f.gate.TryLock() {
			f.gate.Unlock()
			t.Error("resolved outside the shared admission gate")
		}
	})
	body := admissionBody(t, h)
	res, done := httptest.NewRecorder(), make(chan struct{})
	go func() {
		defer close(done)
		h.ServeHTTP(res, admissionRequest(http.MethodPost, "runs", body))
	}()
	awaitAdmissionSignal(t, entered, "admitted provider call")
	changed := make(chan struct{})
	go func() {
		f.gate.Lock()
		f.caller = grant{}
		f.gate.Unlock()
		close(changed)
	}()
	awaitAdmissionSignal(t, changed, "revocation while provider is blocked")
	release()
	awaitAdmissionSignal(t, done, "admitted request completion")
	if res.Code != http.StatusOK {
		t.Fatalf("admitted request did not complete: %d %s", res.Code, res.Body)
	}
}

func TestMissingAdmissionGateFailsClosed(t *testing.T) {
	f := newAdmissionFixture(t)
	f.gate = nil
	h := f.handler(func(context.Context, string) (string, error) {
		t.Fatal("dispatched without an admission gate")
		return "", nil
	}, func() { t.Fatal("resolved without an admission gate") })
	res := httptest.NewRecorder()
	h.ServeHTTP(res, admissionRequest(http.MethodPost, "runs", strings.NewReader(validBody)))
	if res.Code != http.StatusServiceUnavailable {
		t.Fatalf("request without admission: %d %s", res.Code, res.Body)
	}
}
