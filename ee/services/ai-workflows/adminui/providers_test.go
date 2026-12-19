//go:build linux

package adminui

import (
	"crypto/rand"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

func enableProviderFixture(t *testing.T, f *recoveryFixture) {
	t.Helper()
	f.cfg.ProviderKeyFile = filepath.Join(t.TempDir(), "test-provider-key")
	key := make([]byte, 32)
	rand.Read(key)
	if err := os.WriteFile(f.cfg.ProviderKeyFile, key, 0600); err != nil {
		t.Fatal(err)
	}
	if err := f.c.Close(); err != nil {
		t.Fatal(err)
	}
	if err := InitializeProviders(f.cfg); err != nil {
		t.Fatal(err)
	}
	f.reopen()
}

func providerRequest(t *testing.T, c *Console, method, path, source string, body url.Values, want int, cookies ...*http.Cookie) *httptest.ResponseRecorder {
	t.Helper()
	r := httptest.NewRequest(method, origin+path, strings.NewReader(body.Encode()))
	r.TLS.ServerName = host
	r.RemoteAddr = "192.0.2.35:5000"
	if source != "" {
		r.Header.Set("Origin", source)
	}
	r.Header.Set("Content-Type", "application/x-www-form-urlencoded;charset=UTF-8")
	for _, ck := range cookies {
		r.AddCookie(ck)
	}
	w := httptest.NewRecorder()
	c.ServeHTTP(w, r)
	if want >= 0 && w.Code != want {
		t.Fatalf("%s %s: got %d, want %d", method, r.URL.Path, w.Code, want)
	}
	return w
}

func TestProviderSettingsManualLifecycleUsesAdminSessionAndOrigin(t *testing.T) {
	f := newRecoveryFixture(t, "firm-provider-test")
	key, handle := f.enrollFirst()
	session := f.login(key, handle)
	providerRequest(t, f.c, "GET", providerPage, "", nil, 401)
	disabled := providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session)
	if !strings.Contains(disabled.Body.String(), "Provider connections are not configured") {
		t.Fatal("disabled provider settings did not explain unavailability")
	}
	enableProviderFixture(t, f)
	session = f.login(key, handle)
	const secret = "synthetic-manual-secret"
	values := url.Values{"provider": {"openai"}, "key": {secret}, "disclosure": {providerconn.DisclosureVersion}}
	providerRequest(t, f.c, "POST", providerPage+"/save", origin, values, 401)
	providerRequest(t, f.c, "POST", providerPage+"/save", "https://sibling.example.com", values, 403, session)
	providerRequest(t, f.c, "POST", providerPage+"/save", "", values, 403, session)
	values.Del("disclosure")
	providerRequest(t, f.c, "POST", providerPage+"/save", origin, values, 400, session)
	values.Set("disclosure", providerconn.DisclosureVersion)
	for _, k := range []string{secret, "synthetic-replacement-secret"} {
		values.Set("key", k)
		saved := providerRequest(t, f.c, "POST", providerPage+"/save", origin, values, 303, session)
		page := providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session)
		if strings.Contains(saved.Body.String()+saved.Header().Get("Location")+page.Body.String(), k) || !strings.Contains(page.Body.String(), "Credential stored") {
			t.Fatal("provider status missing or a credential escaped")
		}
	}
	providerRequest(t, f.c, "POST", providerPage+"/disconnect", origin, url.Values{"provider": {"openai"}}, 303, session)
	page := providerRequest(t, f.c, "GET", providerPage, "", nil, 200, session)
	if strings.Contains(page.Body.String(), "Credential stored") {
		t.Fatal("disconnected provider still shown as connected")
	}
}

type providerTransport func(*http.Request) (*http.Response, error)

func (f providerTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestProviderCallbackChecksSessionAgainAfterHTTPSExchange(t *testing.T) {
	for _, action := range []string{"save", "sign-out", "write-failure"} {
		t.Run(action, func(t *testing.T) {
			f := newRecoveryFixture(t, "firm-callback-test")
			key, handle := f.enrollFirst()
			f.cfg.AdmissionGate = new(sync.Mutex)
			enableProviderFixture(t, f)
			session := f.login(key, handle)
			otherSession := f.login(key, handle)
			if err := f.c.providers.Close(); err != nil {
				t.Fatal(err)
			}
			var calls atomic.Int32
			entered, resume := make(chan struct{}), make(chan struct{})
			stub := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				calls.Add(1)
				close(entered)
				<-resume
				fmt.Fprint(w, `{"key":"synthetic-exchanged-secret","extra":"synthetic-private-upstream-data"}`)
			}))
			defer stub.Close()
			release := sync.OnceFunc(func() { close(resume) })
			defer release()
			fakeURL, _ := url.Parse(stub.URL)
			store, err := providerconn.Open(providerconn.Config{Dir: f.cfg.StateDir, KeyFile: f.cfg.ProviderKeyFile, Firm: f.cfg.Firm, Origin: origin, Installation: f.c.marker.ID, Admit: f.c.admitProvider,
				ExchangeTransport: providerTransport(func(req *http.Request) (*http.Response, error) {
					if req.URL.String() != "https://openrouter.ai/api/v1/auth/keys" {
						t.Error("exchange destination was not fixed")
					}
					req = req.Clone(req.Context())
					req.URL.Host = fakeURL.Host
					return stub.Client().Transport.RoundTrip(req)
				})})
			if err != nil {
				t.Fatal(err)
			}
			f.c.providers = store
			start := providerRequest(t, f.c, "POST", providerPage+"/openrouter/start", origin, url.Values{"disclosure": {providerconn.DisclosureVersion}}, 200, session)
			state := f.cookie(start, providerStateCookie)
			if !state.HttpOnly || !state.Secure || state.Path != "/" || state.SameSite != http.SameSiteLaxMode || strings.Contains(start.Body.String(), state.Value) {
				t.Fatal("state cookie has unsafe attributes or leaked")
			}
			const code = "synthetic-callback-code"
			landing := providerRequest(t, f.c, "GET", providerconn.OpenRouterCallbackPath+"?code="+code, "", nil, 200, state)
			if strings.Contains(landing.Body.String(), code) || landing.Header().Get("Referrer-Policy") != "no-referrer" || landing.Header().Get("Cache-Control") != "no-store" || calls.Load() != 0 {
				t.Fatal("callback landing processed or disclosed the code")
			}
			values := url.Values{"code": {code}}
			complete := providerPage + "/openrouter/complete"
			providerRequest(t, f.c, "POST", complete, "https://sibling.example.com", values, 403, session, state)
			providerRequest(t, f.c, "POST", complete, origin, values, 401, state)
			providerRequest(t, f.c, "POST", complete, origin, values, 400, otherSession, state)
			if calls.Load() != 0 {
				t.Fatal("rejected callback triggered outbound exchange")
			}
			response := make(chan *httptest.ResponseRecorder, 1)
			go func() { response <- providerRequest(t, f.c, "POST", complete, origin, values, -1, session, state) }()
			select {
			case <-entered:
			case early := <-response:
				t.Fatalf("callback rejected unexpectedly before exchange: %d", early.Code)
			case <-time.After(5 * time.Second):
				t.Fatal("local HTTPS exchange did not start")
			}
			want := 204
			switch action {
			case "sign-out":
				want = 401
				providerRequest(t, f.c, "POST", "/auth/logout", origin, nil, 303, session)
			case "write-failure":
				want = 503
				path := filepath.Join(f.cfg.StateDir, "providers.enc")
				if err := os.Rename(path, path+".test-backup"); err != nil {
					t.Fatal(err)
				}
				if err := os.Mkdir(path, 0700); err != nil {
					t.Fatal(err)
				}
			}
			release()
			result := <-response
			cookies := result.Result().Cookies()
			if result.Code != want || strings.Contains(result.Body.String(), "synthetic-") || len(cookies) != 1 || cookies[0].MaxAge >= 0 {
				t.Fatalf("unexpected callback response or cookie: %d", result.Code)
			}
			if action != "save" && !strings.Contains(result.Body.String(), "Inspect your keys at OpenRouter and revoke") {
				t.Fatal("ambiguous issuance did not give safe provider-side revocation guidance")
			}
			page := providerRequest(t, f.c, "GET", providerPage, "", nil, 200, otherSession)
			if strings.Contains(page.Body.String(), "Credential stored") != (action == "save") || calls.Load() != 1 {
				t.Fatal("incorrect outcome after exchange")
			}
		})
	}
}
