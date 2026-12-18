//go:build linux

package adminui

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

type observedAdmission struct {
	sync.Mutex
	contended chan struct{}
}

func (g *observedAdmission) Lock() {
	if g.Mutex.TryLock() {
		return
	}
	g.contended <- struct{}{}
	g.Mutex.Lock()
}

func awaitDispatch[T any](t *testing.T, ch <-chan T) T {
	t.Helper()
	select {
	case v := <-ch:
		return v
	case <-time.After(4 * time.Second):
		t.Fatal("admission operation did not reach its expected checkpoint")
	}
	var zero T
	return zero
}

func TestSetupMarkerWriteFailureWaitsForAdmission(t *testing.T) {
	f := newRecoveryFixture(t, "firm-marker-test")
	g := &observedAdmission{contended: make(chan struct{}, 1)}
	f.cfg.AdmissionGate = g
	f.reopen()
	path := filepath.Join(f.cfg.StateDir, markerFile)
	if err := os.Rename(path, path+".test-backup"); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	g.Lock()
	release := sync.OnceFunc(g.Unlock)
	defer release()
	done := make(chan error, 1)
	go func() { _, err := f.c.IssueCode(); done <- err }()
	awaitDispatch(t, g.contended)
	status := make(chan int, 1)
	go func() {
		r := httptest.NewRequest("GET", origin+"/setup", nil)
		r.TLS.ServerName = host
		w := httptest.NewRecorder()
		f.c.ServeHTTP(w, r)
		status <- w.Code
	}()
	if got := awaitDispatch(t, status); got != 200 {
		t.Fatalf("console closed before ordered write failure: %d", got)
	}
	release()
	if awaitDispatch(t, done) == nil {
		t.Fatal("marker write fault did not fail")
	}
	f.call("GET", "/setup", "", nil, 503)
}

func TestProviderDispatchDeniesAfterConsoleFailure(t *testing.T) {
	for _, action := range []string{"credential-persistence", "close"} {
		t.Run(action, func(t *testing.T) {
			f := newRecoveryFixture(t, "firm-dispatch-test")
			key, handle := f.enrollFirst()
			g := &observedAdmission{contended: make(chan struct{}, 1)}
			f.cfg.AdmissionGate = g
			enableProviderFixture(t, f)
			session := f.login(key, handle)
			providerRequest(t, f.c, "POST", providerSave, origin, url.Values{"provider": {"openai"}, "key": {"synthetic-dispatch-key"}, "disclosure": {providerconn.DisclosureVersion}}, 303, session)
			f.c.mu.Lock()
			actor, err := f.c.providerActorLocked(digest(session.Value))
			f.c.mu.Unlock()
			if err != nil {
				t.Fatal(err)
			}
			status, err := f.c.providers.Status(actor, providerconn.OpenAI)
			if err != nil || !status.Connected {
				t.Fatal("fixture has no active connection")
			}
			var transition func() int
			want := http.StatusInternalServerError
			if action == "credential-persistence" {
				pk, ticket := f.options(f.post("login/begin", nil, 200))
				body, err := json.Marshal(synthetic(t, key, pk, handle, origin, false))
				if err != nil {
					t.Fatal(err)
				}
				r := httptest.NewRequest("POST", origin+"/auth/login/finish", bytes.NewReader(body))
				r.TLS.ServerName = host
				r.Header.Set("Origin", origin)
				r.Header.Set("Content-Type", "application/json")
				r.AddCookie(ticket)
				path := filepath.Join(f.cfg.StateDir, stateFile)
				if err := os.Rename(path, path+".test-backup"); err != nil {
					t.Fatal(err)
				}
				if err := os.Mkdir(path, 0700); err != nil {
					t.Fatal(err)
				}
				transition = func() int { w := httptest.NewRecorder(); f.c.ServeHTTP(w, r); return w.Code }
			} else {
				want = 0
				transition = func() int {
					if f.c.Close() != nil {
						return 1
					}
					return 0
				}
			}

			g.Lock()
			release := sync.OnceFunc(g.Unlock)
			defer release()
			done := make(chan int, 1)
			go func() { done <- transition() }()
			awaitDispatch(t, g.contended)
			// Dispatch owns the gate; the blocked transition must not own the
			// console mutex, nor mark the already-admitted preparation unavailable.
			healthy := make(chan bool, 1)
			go func() {
				connected, generation := f.c.ProviderConnection(f.cfg.Firm, status.Ref)
				_, secret, err := f.c.ResolveProvider(f.cfg.Firm, status.Ref, generation)
				healthy <- connected && generation == status.Generation && err == nil && secret != ""
			}()
			if !awaitDispatch(t, healthy) {
				t.Fatal("admission lost a connection before the ordered transition")
			}
			release()
			if got := awaitDispatch(t, done); got != want {
				t.Fatalf("transition result %d, want %d", got, want)
			}

			g.Lock()
			defer g.Unlock()
			if connected, generation := f.c.ProviderConnection(f.cfg.Firm, status.Ref); connected || generation != "" {
				t.Fatal("unavailable console still projects the connection")
			}
			if endpoint, secret, err := f.c.ResolveProvider(f.cfg.Firm, status.Ref, status.Generation); endpoint != "" || secret != "" || err == nil {
				t.Fatal("unavailable console still resolves a dispatch credential")
			}
		})
	}
}
