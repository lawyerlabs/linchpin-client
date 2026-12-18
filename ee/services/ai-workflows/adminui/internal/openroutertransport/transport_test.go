package openroutertransport

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

var syntheticRoute = Route{Model: "z-ai/glm-5.3-flash", Upstream: "fireworks"}

const syntheticKey = "synthetic-fixture-key"
const selectedEndpoint = `{"model":"z-ai/glm-5.3-flash","provider":"Fireworks","selected":true}`
const routingMetadata = `"openrouter_metadata":{"attempt":1,"requested":"z-ai/glm-5.3-flash","strategy":"direct","region":null,"summary":"one selected route","is_byok":false,"endpoints":{"available":[` + selectedEndpoint + `],"total":1}},`
const validReply = `{"object":"chat.completion",` + routingMetadata + `"model":"z-ai/glm-5.3-flash","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"Please reply by Friday."}}]}`

// Use the actual production client guards with a local TLS certificate and a
// test-only dialer. The TLS server below is the only possible destination.
func localClient(t *testing.T, handler http.HandlerFunc) *Client {
	t.Helper()
	s := httptest.NewTLSServer(handler)
	t.Cleanup(s.Close)
	u, err := url.Parse(s.URL)
	if err != nil {
		t.Fatal(err)
	}
	c := New()
	tr := c.http.Transport.(*http.Transport)
	tr.TLSClientConfig.RootCAs = s.Client().Transport.(*http.Transport).TLSClientConfig.RootCAs
	tr.TLSClientConfig.ServerName = u.Hostname()
	tr.DialContext = func(ctx context.Context, protocol, addr string) (net.Conn, error) {
		if addr != "openrouter.ai:443" {
			t.Error("unexpected destination (including proxy or redirect)")
			return nil, errors.New("destination rejected by test stub")
		}
		return (&net.Dialer{}).DialContext(ctx, protocol, u.Host)
	}
	return c
}

func TestSyntheticCompletionAndRewriteUseTheSamePinnedRoute(t *testing.T) {
	// A process proxy setting must not get the bearer key or selected text.
	t.Setenv("HTTPS_PROXY", "http://proxy.invalid:8888")
	t.Setenv("NO_PROXY", "")
	t.Setenv("OPENROUTER_API_KEY", "synthetic-environment-key")
	t.Setenv("OPENROUTER_HTTP_REFERER", "https://synthetic-install.invalid")
	t.Setenv("OPENROUTER_X_TITLE", "Synthetic install name")
	var calls atomic.Int32
	c := localClient(t, func(w http.ResponseWriter, r *http.Request) {
		n := calls.Add(1)
		if r.Host != "openrouter.ai" || r.URL.RequestURI() != "/api/v1/chat/completions" || r.Method != http.MethodPost ||
			r.Header.Get("Authorization") != "Bearer "+syntheticKey || r.Header.Get("Content-Type") != "application/json" {
			t.Error("request did not use the fixed authenticated chat route")
		}
		if r.Header.Get("X-OpenRouter-Metadata") != "enabled" {
			t.Error("completion request did not opt in to documented routing metadata")
		}
		if r.Header.Get("HTTP-Referer") != "" || r.Header.Get("X-Title") != "" {
			t.Error("SDK inherited installation metadata from the process environment")
		}
		var request struct {
			Model               string
			Messages            []struct{ Role, Content string }
			Stream              *bool
			Models              json.RawMessage
			Route               json.RawMessage
			MaxCompletionTokens int             `json:"max_completion_tokens"`
			LegacyMaxTokens     json.RawMessage `json:"max_tokens"`
			Provider            struct {
				Only              []string
				AllowFallbacks    *bool  `json:"allow_fallbacks"`
				DataCollection    string `json:"data_collection"`
				ZDR               bool
				RequireParameters bool `json:"require_parameters"`
			}
		}
		if json.NewDecoder(r.Body).Decode(&request) != nil || request.Model != syntheticRoute.Model ||
			request.Stream == nil || *request.Stream || len(request.Models) != 0 || len(request.Route) != 0 ||
			len(request.Provider.Only) != 1 || request.Provider.Only[0] != syntheticRoute.Upstream ||
			request.Provider.AllowFallbacks == nil || *request.Provider.AllowFallbacks || request.Provider.DataCollection != "deny" || !request.Provider.ZDR {
			t.Error("model, provider family, or privacy constraints were not explicitly pinned")
		}
		if request.MaxCompletionTokens != 256 || len(request.LegacyMaxTokens) != 0 || !request.Provider.RequireParameters {
			t.Error("request did not require a compatible provider for the supported completion-token cap")
		}
		if len(request.Messages) != 2 || request.Messages[0].Role != "system" || request.Messages[1].Role != "user" {
			t.Error("request did not use the fixed rewrite workflow")
		} else if (n == 1 && request.Messages[1].Content != "I would be grateful if you could reply by Friday.") ||
			(n == 2 && request.Messages[1].Content != "Second synthetic selection.") {
			t.Error("Test did not use only its built-in synthetic selection, or Rewrite changed its input")
		}
		w.Header().Set("Content-Type", "application/json")
		fmt.Fprint(w, validReply)
	})
	verified, err := c.Test(context.Background(), syntheticKey, syntheticRoute)
	if err != nil || verified.Model != syntheticRoute.Model || verified.Upstream != syntheticRoute.Upstream {
		t.Fatalf("typed synthetic completion was not verified: %v", err)
	}
	result, err := c.Rewrite(context.Background(), syntheticKey, syntheticRoute, "Second synthetic selection.")
	if err != nil || result.SuggestedText != "Please reply by Friday." || calls.Load() != 2 {
		t.Fatalf("typed rewrite did not complete on the selected route: %v", err)
	}
}

func TestRejectsUnconfirmedCompletionsAndSanitizesErrors(t *testing.T) {
	for _, tc := range []struct {
		name, body string
		status     int
		header     bool
		want       error
	}{
		{"privacy refusal", `{"error":{"message":"No endpoints match your data policy (Zero Data Retention). sensitive-upstream-text"}}`, 404, false, ErrPrivacyRefused},
		{"account refusal", `{"error":{"message":"sensitive-upstream-text"}}`, 403, false, ErrAccountRefused},
		{"ordinary not found", `{"error":{"message":"sensitive-upstream-text"}}`, 404, false, ErrProvider},
		{"unsupported completion cap", `{"error":{"message":"Unsupported parameter max_completion_tokens. sensitive-upstream-text"}}`, 400, false, ErrProvider},
		{"no compatible provider", `{"error":{"message":"No endpoints found that support the requested parameters. sensitive-upstream-text"}}`, 404, false, ErrProvider},
		{"redirect", "sensitive-upstream-text", 307, false, ErrProvider},
		{"retriable status", `{"error":{"message":"sensitive-upstream-text"}}`, 503, false, ErrProvider},
		{"missing completion model", strings.Replace(validReply, `"model":"`+syntheticRoute.Model+`","choices"`, `"choices"`, 1), 200, false, ErrCompletion},
		{"embedded error", strings.Replace(validReply, `"object":`, `"error":{"message":"sensitive-upstream-text"},"object":`, 1), 200, false, ErrCompletion},
		{"choice error", strings.Replace(validReply, `"index":0`, `"index":0,"error":{"message":"sensitive-upstream-text"}`, 1), 200, false, ErrCompletion},
		{"missing routing metadata", strings.Replace(validReply, routingMetadata, "", 1), 200, false, ErrCompletion},
		{"legacy label alone", strings.Replace(validReply, routingMetadata, `"provider":"Fireworks",`, 1), 200, false, ErrCompletion},
		{"conflicting legacy label", strings.Replace(validReply, routingMetadata, `"provider":"Together",`+routingMetadata, 1), 200, false, ErrCompletion},
		{"missing selected provider", strings.Replace(validReply, `"provider":"Fireworks",`, "", 1), 200, false, ErrCompletion},
		{"no selected endpoint", strings.Replace(validReply, `"selected":true`, `"selected":false`, 1), 200, false, ErrCompletion},
		{"two selected endpoints", strings.Replace(validReply, selectedEndpoint, selectedEndpoint+`,`+selectedEndpoint, 1), 200, false, ErrCompletion},
		{"reported retry", strings.Replace(validReply, `"attempt":1`, `"attempt":2`, 1), 200, false, ErrCompletion},
		{"conflicting attempt", strings.Replace(validReply, `"attempt":1`, `"attempt":1,"attempts":[{"model":"z-ai/glm-5.3-flash","provider":"Together","status":200}]`, 1), 200, false, ErrCompletion},
		{"wrong provider", strings.Replace(validReply, "Fireworks", "Together", 1), 200, false, ErrCompletion},
		{"unverified provider label", strings.Replace(validReply, "Fireworks", "Fireworks AI", 1), 200, false, ErrCompletion},
		{"unverified provider variant", strings.Replace(validReply, "Fireworks", "Fireworks/fp8", 1), 200, false, ErrCompletion},
		{"unverified model normalization", strings.Replace(validReply, selectedEndpoint, strings.Replace(selectedEndpoint, syntheticRoute.Model, syntheticRoute.Model+"-dated", 1), 1), 200, false, ErrCompletion},
		{"wrong completion model", strings.Replace(validReply, `"model":"`+syntheticRoute.Model+`","choices"`, `"model":"some/other-model","choices"`, 1), 200, false, ErrCompletion},
		{"only catalog", `{"data":[{"id":"z-ai/glm-5.3-flash"}]}`, 200, false, ErrCompletion},
		{"truncated choice", strings.Replace(validReply, `"stop"`, `"length"`, 1), 200, false, ErrCompletion},
		{"tool call", strings.Replace(validReply, `"role":"assistant"`, `"role":"assistant","tool_calls":[{}]`, 1), 200, false, ErrCompletion},
		{"refusal", strings.Replace(validReply, `"role":"assistant"`, `"role":"assistant","refusal":"sensitive-upstream-text"`, 1), 200, false, ErrCompletion},
		{"empty text", strings.Replace(validReply, "Please reply by Friday.", " ", 1), 200, false, ErrCompletion},
		{"oversized body", validReply + strings.Repeat(" ", 64<<10), 200, false, ErrCompletion},
		{"oversized headers", validReply, 200, true, ErrProvider},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var calls atomic.Int32
			c := localClient(t, func(w http.ResponseWriter, r *http.Request) {
				calls.Add(1)
				if tc.status == http.StatusTemporaryRedirect {
					w.Header().Set("Location", "https://other.invalid/secret")
				}
				if tc.header {
					w.Header().Set("X-Too-Large", strings.Repeat("x", 48<<10))
				}
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(tc.status)
				fmt.Fprint(w, tc.body)
			})
			verified, err := c.Test(context.Background(), syntheticKey, syntheticRoute)
			if !errors.Is(err, tc.want) || err == nil || strings.Contains(err.Error(), "sensitive-upstream-text") ||
				strings.Contains(err.Error(), syntheticKey) || verified != (VerifiedCompletion{}) || calls.Load() != 1 {
				t.Fatalf("unverified completion was not safely rejected (calls %d, expected %v)", calls.Load(), tc.want)
			}
		})
	}
}

func TestCancellationDiscardsPartialCompletion(t *testing.T) {
	partial, release := make(chan struct{}), make(chan struct{})
	defer close(release)
	c := localClient(t, func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		fmt.Fprint(w, `{"choices":[{"message":{"content":"sensitive-partial-text"}}`)
		w.(http.Flusher).Flush()
		close(partial)
		<-release
	})
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	type outcome struct {
		result RewriteResult
		err    error
	}
	done := make(chan outcome, 1)
	go func() {
		result, err := c.Rewrite(ctx, syntheticKey, syntheticRoute, "Synthetic selected text.")
		done <- outcome{result, err}
	}()
	select {
	case <-partial:
	case <-time.After(5 * time.Second):
		t.Fatal("local TLS request did not reach its partial response")
	}
	cancel()
	select {
	case got := <-done:
		if got.result != (RewriteResult{}) || got.err != context.Canceled {
			t.Fatal("cancellation exposed a result or raw transport error")
		}
	case <-time.After(5 * time.Second):
		t.Fatal("client did not stop reading canceled response")
	}
}

func TestUnexpectedStreamingResponseIsRejected(t *testing.T) {
	c := localClient(t, func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(w, validReply)
	})
	if got, err := c.Test(context.Background(), syntheticKey, syntheticRoute); err != ErrCompletion || got != (VerifiedCompletion{}) {
		t.Fatal("unexpected response type produced a verified completion")
	}
}

func TestClientTimeoutBoundsResponseRead(t *testing.T) {
	release := make(chan struct{})
	defer close(release)
	c := localClient(t, func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		fmt.Fprint(w, `{"choices":[`)
		w.(http.Flusher).Flush()
		<-release
	})
	c.http.Timeout = 100 * time.Millisecond
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	result, err := c.Rewrite(ctx, syntheticKey, syntheticRoute, "Synthetic selected text.")
	if ctx.Err() != nil || err != context.DeadlineExceeded || result != (RewriteResult{}) {
		t.Fatal("client timeout did not discard the stalled response before the caller deadline")
	}
}

func TestInvalidSelectionOrRouteDoesNotCallProvider(t *testing.T) {
	c := localClient(t, func(w http.ResponseWriter, r *http.Request) { t.Error("invalid request reached the provider") })
	for _, r := range []Route{{syntheticRoute.Model, ""}, {syntheticRoute.Model, "fireworks,together"}, {syntheticRoute.Model, "fireworks/fp8"},
		{"openrouter/auto", "fireworks"}, {syntheticRoute.Model + ":free", "fireworks"}} {
		if _, err := c.Test(context.Background(), syntheticKey, r); !errors.Is(err, ErrInvalid) {
			t.Fatal("invalid route was accepted")
		}
	}
	if _, err := c.Rewrite(context.Background(), syntheticKey, syntheticRoute, strings.Repeat("x", (16<<10)+1)); !errors.Is(err, ErrInvalid) {
		t.Fatal("oversized selection was accepted")
	}
	if _, err := c.Test(context.Background(), "bad\nheader", syntheticRoute); !errors.Is(err, ErrInvalid) {
		t.Fatal("invalid credential was accepted")
	}
}
