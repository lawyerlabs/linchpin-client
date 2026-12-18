package providerconn

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func fakeExchange(t *testing.T, s *Store, f http.HandlerFunc) {
	t.Helper()
	server := httptest.NewTLSServer(f)
	t.Cleanup(server.Close)
	local, _ := url.Parse(server.URL)
	s.exchangeTransport = roundTripFunc(func(req *http.Request) (*http.Response, error) {
		if req.URL.String() != "https://openrouter.ai/api/v1/auth/keys" || req.Method != http.MethodPost {
			t.Error("attempted a non-approved exchange request or followed a redirect")
			return nil, errors.New("unexpected exchange destination")
		}
		req = req.Clone(req.Context())
		req.URL.Host = local.Host
		return server.Client().Transport.RoundTrip(req)
	})
}

func TestOpenRouterConnectBindsAndConsumesState(t *testing.T) {
	s := openTest(t, testConfig(t))
	var calls atomic.Int32
	const key = "synthetic-openrouter-key"
	var challenge string
	fakeExchange(t, s, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		var body struct {
			Code     string `json:"code"`
			Verifier string `json:"code_verifier"`
			Method   string `json:"code_challenge_method"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			t.Error(err)
		}
		derived := sha256.Sum256([]byte(body.Verifier))
		if body.Code != "synthetic-code" || body.Method != "S256" || base64.RawURLEncoding.EncodeToString(derived[:]) != challenge {
			t.Error("exchange not bound to initiating PKCE challenge")
		}
		fmt.Fprintf(w, `{"key":%q}`, key)
	})
	if _, err := s.BeginOpenRouter(testActor, ""); !errors.Is(err, ErrDisclosure) {
		t.Fatalf("start without acknowledgment: %v", err)
	}
	start, err := s.BeginOpenRouter(testActor, DisclosureVersion)
	if err != nil {
		t.Fatal(err)
	}
	auth, err := url.Parse(start.AuthorizationURL)
	if err != nil || auth.Scheme != "https" || auth.Host != "openrouter.ai" || auth.Path != "/auth" ||
		auth.Query().Get("callback_url") != "https://admin.example.test/settings/providers/openrouter/callback" ||
		auth.Query().Get("code_challenge_method") != "S256" || strings.Contains(start.AuthorizationURL, start.State) {
		t.Fatal("authorization URL did not use the fixed provider and deployment callback")
	}
	challenge = auth.Query().Get("code_challenge")
	for _, wrong := range []Actor{{"firm-b", testActor.Admin, testActor.Session}, {testActor.Firm, "admin-b", testActor.Session}, {testActor.Firm, testActor.Admin, "session-b"}} {
		if _, err := s.CompleteOpenRouter(context.Background(), wrong, start.State, "synthetic-code"); err == nil {
			t.Fatal("another actor completed the exchange")
		}
	}
	if calls.Load() != 0 {
		t.Fatal("wrong actor triggered an exchange")
	}
	// At most one concurrent callback gets to exchange or persist a result.
	var wg sync.WaitGroup
	var successes atomic.Int32
	for range 2 {
		wg.Go(func() {
			status, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code")
			if err == nil && status.Connected {
				successes.Add(1)
			}
		})
	}
	wg.Wait()
	if successes.Load() != 1 || calls.Load() != 1 {
		t.Fatal("state was not consumed exactly once")
	}
	status, _ := s.Status(testActor, OpenRouter)
	_, actual, err := s.Resolve(testActor.Firm, status.Ref, status.Generation)
	if err != nil || actual != key || status.AcknowledgedVersion != DisclosureVersion {
		t.Fatal("exchange did not save the key and its acknowledgment")
	}
}

func TestExpiredAndFailedExchangesDoNotSaveKeys(t *testing.T) {
	s := openTest(t, testConfig(t))
	now := time.Now()
	s.now = func() time.Time { return now }
	var calls atomic.Int32
	fakeExchange(t, s, func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		w.Header().Set("Location", "https://unexpected.example.test/should-not-be-called")
		w.WriteHeader(http.StatusTemporaryRedirect)
		fmt.Fprint(w, "synthetic-sensitive-upstream-body")
	})
	start, err := s.BeginOpenRouter(testActor, DisclosureVersion)
	if err != nil {
		t.Fatal(err)
	}
	now = start.ExpiresAt
	if _, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code"); !errors.Is(err, ErrConnectState) || calls.Load() != 0 {
		t.Fatalf("expired state got past validation: %v", err)
	}
	start, err = s.BeginOpenRouter(testActor, DisclosureVersion)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code"); !errors.Is(err, ErrExchange) || calls.Load() != 1 {
		t.Fatalf("redirect was not rejected with a safe error: %v", err)
	}
	if _, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code"); !errors.Is(err, ErrConnectState) || calls.Load() != 1 {
		t.Fatalf("failure allowed retry with a consumed ceremony: %v", err)
	}
	status, _ := s.Status(testActor, OpenRouter)
	if status.Connected {
		t.Fatal("invalid exchange saved a key")
	}
}

func TestOpenRouterRejectsOversizedSuccessResponse(t *testing.T) {
	s := openTest(t, testConfig(t))
	fakeExchange(t, s, func(w http.ResponseWriter, _ *http.Request) {
		fmt.Fprint(w, `{"key":"synthetic-would-be-key"}`+strings.Repeat(" ", 16<<10))
	})
	start, err := s.BeginOpenRouter(testActor, DisclosureVersion)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code"); !errors.Is(err, ErrOutcomeUnknown) {
		t.Fatalf("oversized response should be rejected with issuance warning: %v", err)
	}
	status, err := s.Status(testActor, OpenRouter)
	if err != nil || status.Connected {
		t.Fatal("oversized response activated a credential")
	}
}

func TestOpenRouterDoesNotUndoDisconnectOrSessionRevocationDuringExchange(t *testing.T) {
	for _, action := range []string{"disconnect", "revoke"} {
		t.Run(action, func(t *testing.T) {
			cfg := testConfig(t)
			var revoked atomic.Bool
			var admission sync.Mutex
			cfg.Admit = func(a Actor, op func() error) error {
				admission.Lock()
				defer admission.Unlock()
				if revoked.Load() && a.Session == testActor.Session {
					return ErrForbidden
				}
				return op()
			}
			s := openTest(t, cfg)
			fakeExchange(t, s, func(w http.ResponseWriter, r *http.Request) {
				if action == "disconnect" {
					if err := s.Disconnect(testActor, OpenRouter); err != nil {
						t.Error(err)
					}
				} else {
					admission.Lock()
					revoked.Store(true)
					admission.Unlock()
				}
				fmt.Fprint(w, `{"key":"synthetic-openrouter-key"}`)
			})
			start, err := s.BeginOpenRouter(testActor, DisclosureVersion)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := s.CompleteOpenRouter(context.Background(), testActor, start.State, "synthetic-code"); err == nil {
				t.Fatal("late exchange undid disconnect or session revocation")
			}
			other := testActor
			other.Session = "session-b"
			status, err := s.Status(other, OpenRouter)
			if err != nil || status.Connected {
				t.Fatalf("credential persisted after denial: %+v, %v", status, err)
			}
		})
	}
}
