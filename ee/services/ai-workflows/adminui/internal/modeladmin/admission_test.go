package modeladmin

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"testing"
)

type beforeBody struct {
	io.Reader
	once   sync.Once
	before func()
}

func (b *beforeBody) Read(p []byte) (int, error) {
	b.once.Do(b.before)
	return b.Reader.Read(p)
}

func TestWithdrawalAtModelAdminAdmission(t *testing.T) {
	type sessionKey struct{}
	identity := new(int)
	for _, tc := range []struct {
		name, action string
		duringRun    bool
		denied       error
		status       int
	}{
		{"logout while reading mutation", "revoke", false, ErrAdminRequired, 401},
		{"console unavailable while reading test", "test", false, ErrConsoleUnavailable, 503},
		{"logout before rendering synthetic result", "test", true, ErrAdminRequired, 401},
		{"console unavailable before rendering synthetic result", "test", true, ErrConsoleUnavailable, 503},
		{"console unavailable before capturing settings", "get", false, ErrConsoleUnavailable, 503},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var gate sync.Mutex
			var denial error
			withdraw := func() { gate.Lock(); defer gate.Unlock(); denial = tc.denied }
			var snapshots, mutations, bindings, calls int
			guard := Guard{
				Authenticate: func(r *http.Request) (context.Context, bool) {
					ctx := context.WithValue(r.Context(), sessionKey{}, identity)
					if tc.action == "get" {
						withdraw()
					}
					return ctx, true
				},
				CSRF: func(*http.Request) bool { return true },
				Admit: func(ctx context.Context, action func()) error {
					gate.Lock()
					defer gate.Unlock()
					if ctx.Value(sessionKey{}) != identity {
						t.Fatal("admission did not receive the authenticated identity")
					}
					if denial != nil {
						return denial
					}
					action()
					return nil
				},
			}
			ops := Operations{
				Synthetic: true,
				Snapshot: func(context.Context) (Snapshot, error) {
					snapshots++
					return Snapshot{Connections: []Option{{ID: "test", Label: "private synthetic snapshot"}}}, nil
				},
				Revoke: func(context.Context, string) error { mutations++; return nil },
				PrepareTest: func(context.Context, Route) (PreparedTest, error) {
					bindings++
					if gate.TryLock() {
						gate.Unlock()
						t.Error("test binding captured outside admission")
					}
					return PreparedTest{Current: func() bool {
						t.Error("binding rechecked after denied response admission")
						return false
					}, Run: func(context.Context, string) (TestResult, error) {
						calls++
						if !gate.TryLock() {
							t.Fatal("provider ran inside admission")
						}
						gate.Unlock()
						withdraw()
						return CompletionVerified, nil
					}}, nil
				},
			}
			method := http.MethodPost
			form := url.Values{"action": {tc.action}}
			switch tc.action {
			case "get":
				method = http.MethodGet
			case "revoke":
				form.Set("id", "test")
			case "test":
				form.Set("connection", "test")
				form.Set("model", "test")
				form.Set("route", "test")
			}
			body := &beforeBody{Reader: strings.NewReader(form.Encode()), before: func() {
				if !tc.duringRun {
					withdraw()
				}
			}}
			req := httptest.NewRequest(method, Path, body)
			req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
			res := httptest.NewRecorder()
			New(guard, ops).ServeHTTP(res, req)
			expected := 0
			if tc.duringRun {
				expected = 1
			}
			if res.Code != tc.status || snapshots != 0 || mutations != 0 || bindings != expected || calls != expected || strings.Contains(res.Body.String(), "Simulated completion.") || strings.Contains(res.Body.String(), "private synthetic snapshot") {
				t.Fatalf("status %d, snapshots %d, mutations %d, bindings %d, calls %d, body %s", res.Code, snapshots, mutations, bindings, calls, res.Body)
			}
		})
	}
}
