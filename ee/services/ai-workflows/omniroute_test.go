package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
)

func TestOmniRouteRewrite(t *testing.T) {
	for _, tc := range []struct {
		name     string
		status   int
		response string
		want     string
	}{
		{"success without provider metadata", 200, `{"choices":[{"message":{"content":"Return the form by Friday."},"finish_reason":"stop"}]}`, "Return the form by Friday."},
		{"pinned route unavailable", 404, `{"error":{"message":"no endpoints"}}`, ""},
		{"wrong upstream", 200, `{"provider":"Other","choices":[{"message":{"content":"Return the form by Friday."},"finish_reason":"stop"}]}`, ""},
		{"provider rejection", 429, `{"error":{"message":"do not echo this"}}`, ""},
		{"malformed result", 200, `{"choices":[]}`, ""},
		{"incomplete result", 200, `{"provider":"OpenAI","choices":[{"message":{"content":"Partial"},"finish_reason":"length"}]}`, ""},
		{"oversized result", 200, strings.Repeat(" ", 70_000), ""},
		{"redirect", 307, "", ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var calls atomic.Int32
			upstream := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if calls.Add(1) != 1 || r.Method != http.MethodPost || r.URL.Path != "/v1/chat/completions" || r.Header.Get("Authorization") != "Bearer synthetic-provider-key" {
					t.Error("unexpected upstream request")
					w.WriteHeader(http.StatusBadRequest)
					return
				}
				var req struct {
					Model    string `json:"model"`
					Provider struct {
						Only           []string `json:"only"`
						AllowFallbacks *bool    `json:"allow_fallbacks"`
						DataCollection string   `json:"data_collection"`
						ZDR            bool     `json:"zdr"`
					}
					MaxTokens int `json:"max_tokens"`
					Messages  []struct{ Role, Content string }
				}
				if err := json.NewDecoder(r.Body).Decode(&req); err != nil || req.Model != omniRouteModel || req.MaxTokens == 0 ||
					len(req.Provider.Only) != 1 || req.Provider.Only[0] != omniRouteUpstream ||
					req.Provider.AllowFallbacks == nil || *req.Provider.AllowFallbacks || req.Provider.DataCollection != "deny" || !req.Provider.ZDR ||
					len(req.Messages) != 2 || req.Messages[0].Role != "system" || req.Messages[1].Role != "user" || req.Messages[1].Content != "Please kindly return the form by Friday." {
					t.Error("wrong model request shape")
				}
				if tc.status == 307 {
					w.Header().Set("Location", "/unexpected")
				}
				w.WriteHeader(tc.status)
				_, _ = w.Write([]byte(tc.response))
			}))
			defer upstream.Close()
			model := newOmniRouteRewrite("synthetic-provider-key", upstream.URL+"/v1/chat/completions", upstream.Client().Transport)
			got, err := model(context.Background(), "Please kindly return the form by Friday.")
			if got != tc.want || (tc.want == "" && !errors.Is(err, errProviderResponse)) || (tc.want != "" && err != nil) || calls.Load() != 1 {
				t.Fatalf("result %q, error %v, calls %d", got, err, calls.Load())
			}
		})
	}
}

func TestOmniRouteTimeout(t *testing.T) {
	model := newOmniRouteRewrite("synthetic-provider-key", omniRouteEndpoint, timeoutTransport{})
	_, err := model(context.Background(), "Synthetic input")
	if !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected timeout, got %v", err)
	}
}

type timeoutTransport struct{}

func (timeoutTransport) RoundTrip(*http.Request) (*http.Response, error) {
	return nil, context.DeadlineExceeded
}
