package modeladmin

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
)

func submit(h http.Handler, method string, admin, sameOrigin bool, form url.Values) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, Path, strings.NewReader(form.Encode()))
	r.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	if admin {
		r.Header.Set("X-Test-Admin", "yes")
	}
	if sameOrigin {
		r.Header.Set("Origin", "https://settings.example.test")
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	return w
}

func TestSettingsModelControls(t *testing.T) {
	const private = "synthetic-private-upstream-error"
	var events []string
	completionVerified := false
	guard := Guard{
		Authenticate: func(r *http.Request) (context.Context, bool) {
			return r.Context(), r.Header.Get("X-Test-Admin") == "yes"
		},
		CSRF:  func(r *http.Request) bool { return r.Header.Get("Origin") == "https://settings.example.test" },
		Admit: func(_ context.Context, action func()) error { action(); return nil },
	}
	ops := Operations{
		Synthetic: true,
		Snapshot: func(context.Context) (Snapshot, error) {
			events = append(events, "read")
			return Snapshot{
				Connections: []Option{{ID: "connection", Label: "<Provider>"}},
				Surfaces:    []Surface{{Option: Option{ID: "docs", Label: "Docs"}}},
			}, nil
		},
		PrepareTest: func(_ context.Context, route Route) (PreparedTest, error) {
			if route != (Route{Connection: "connection", Model: "test-model", Route: "test-route"}) {
				t.Fatalf("incorrect test route")
			}
			return PreparedTest{Current: func() bool { return true }, Run: func(_ context.Context, text string) (TestResult, error) {
				events = append(events, "test")
				if text != SyntheticText {
					t.Fatalf("incorrect test payload")
				}
				if completionVerified {
					return CompletionVerified, nil
				}
				return AccessVerified, errors.New(private)
			}}, nil
		},
		Approve: func(_ context.Context, e Entry) error { events = append(events, "approve:"+e.ID); return nil },
		Revoke:  func(_ context.Context, id string) error { events = append(events, "revoke:"+id); return nil },
		Grant: func(_ context.Context, surface, id string) error {
			events = append(events, "grant:"+surface+":"+id)
			return nil
		},
		Ungrant: func(_ context.Context, surface, id string) error {
			events = append(events, "ungrant:"+surface+":"+id)
			return nil
		},
		AssignRewrite: func(_ context.Context, surface, id string) error {
			events = append(events, "assign:"+surface+":"+id)
			if id == "not-granted" {
				return ErrRejected
			}
			return nil
		},
	}
	testForm := url.Values{"action": {"test"}, "connection": {"connection"}, "model": {"test-model"}, "route": {"test-route"}}
	for _, tc := range []struct {
		name, method  string
		guard         Guard
		admin, origin bool
		code          int
	}{
		{"missing admin guard", "GET", Guard{CSRF: guard.CSRF, Admit: guard.Admit}, true, true, 503},
		{"missing CSRF guard", "POST", Guard{Authenticate: guard.Authenticate, Admit: guard.Admit}, true, true, 503},
		{"missing admission", "POST", Guard{Authenticate: guard.Authenticate, CSRF: guard.CSRF}, true, true, 503},
		{"anonymous GET", "GET", guard, false, false, 401},
		{"anonymous POST", "POST", guard, false, true, 401},
		{"cross-site POST", "POST", guard, true, false, 403},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := submit(New(tc.guard, ops), tc.method, tc.admin, tc.origin, testForm)
			if w.Code != tc.code || len(events) != 0 {
				t.Fatalf("status %d, operations: %v", w.Code, events)
			}
		})
	}
	h := New(guard, ops)
	w := submit(h, "GET", true, false, nil)
	if w.Code != 200 || !strings.Contains(w.Body.String(), "&lt;Provider&gt;") || !strings.Contains(w.Body.String(), "No workflow assigned") {
		t.Fatalf("unexpected safe settings view: %d %s", w.Code, w.Body)
	}
	events = nil
	w = submit(h, "POST", true, true, testForm)
	if w.Code != 502 || strings.Contains(w.Body.String(), private) || !strings.Contains(w.Body.String(), `role="alert">Simulated provider access only. No completion was simulated. No provider was contacted. No credentials, model route, or privacy settings were verified. No access was changed.</p>`) || strings.Join(events, ",") != "test,read" {
		t.Fatalf("test result should be sanitized and have no policy effects: %d %v %s", w.Code, events, w.Body)
	}
	events = nil
	completionVerified = true
	w = submit(h, "POST", true, true, testForm)
	if w.Code != 200 || !strings.Contains(w.Body.String(), `role="status">Simulated completion. No provider was contacted. No credentials, model route, or privacy settings were verified. No access was changed.</p>`) || strings.Join(events, ",") != "test,read" {
		t.Fatalf("completion status should not modify policy: %d %v", w.Code, events)
	}
	events = nil
	testForm.Set("text", "must not accept operator supplied test text")
	if w := submit(h, "POST", true, true, testForm); w.Code != 400 || len(events) != 0 {
		t.Fatalf("accepted extra input: %d %v", w.Code, events)
	}
	for _, tc := range []struct {
		form  url.Values
		event string
		code  int
	}{
		{url.Values{"action": {"approve"}, "id": {"entry"}, "connection": {"connection"}, "model": {"test-model"}, "route": {"test-route"}, "label": {"Provider"}}, "approve:entry", 200},
		{url.Values{"action": {"grant"}, "surface": {"docs"}, "id": {"entry"}}, "grant:docs:entry", 200},
		{url.Values{"action": {"assign"}, "surface": {"docs"}, "id": {"entry"}}, "assign:docs:entry", 200},
		{url.Values{"action": {"assign"}, "surface": {"docs"}, "id": {"not-granted"}}, "assign:docs:not-granted", 409},
		{url.Values{"action": {"ungrant"}, "surface": {"docs"}, "id": {"entry"}}, "ungrant:docs:entry", 200},
		{url.Values{"action": {"revoke"}, "id": {"entry"}}, "revoke:entry", 200},
	} {
		events = nil
		w := submit(h, "POST", true, true, tc.form)
		if w.Code != tc.code || strings.Join(events, ",") != tc.event+",read" {
			t.Fatalf("unexpected status or side effects for %v: %d %v", tc.form, w.Code, events)
		}
	}
}
