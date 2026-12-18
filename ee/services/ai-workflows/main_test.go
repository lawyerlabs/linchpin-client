package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

const validBody = `{"policy_revision":"test-revision","input":{"text":"Please kindly reply by Friday.","goal":"make-concise"}}`

func TestProviderErrorsAreRedacted(t *testing.T) {
	for _, tc := range []struct {
		err    error
		status int
		body   string
	}{
		{context.DeadlineExceeded, http.StatusGatewayTimeout, `{"error":"provider_timeout"}`},
		{errors.New("private provider response"), http.StatusBadGateway, `{"error":"provider_failed"}`},
	} {
		h := newHandler("firm-a", grant{"test-token", "firm-a", "test-caller", rewriteWorkflow}, "test-revision", func(context.Context, string) (string, error) {
			return "", tc.err
		})
		req := httptest.NewRequest(http.MethodPost, "/v1/workflows/rewrite-selection/runs", strings.NewReader(validBody))
		req.Header.Set("Authorization", "Bearer test-token")
		res := httptest.NewRecorder()
		h.ServeHTTP(res, req)
		if res.Code != tc.status || strings.TrimSpace(res.Body.String()) != tc.body {
			t.Fatalf("unexpected response for %v: %d %s", tc.err, res.Code, res.Body)
		}
	}
}

func TestRewriteSelection(t *testing.T) {
	for _, tc := range []struct {
		name, token, firm, workflow, revision, body, code string
		status                                            int
	}{
		{"success", "test-token", "firm-a", "rewrite-selection", "test-revision", validBody, "", 200},
		{"invalid credential", "wrong", "firm-a", "rewrite-selection", "test-revision", validBody, "unauthenticated", 401},
		{"cross-firm credential", "test-token", "firm-b", "rewrite-selection", "test-revision", validBody, "forbidden", 403},
		{"unauthorized workflow", "test-token", "firm-a", "other", "test-revision", validBody, "forbidden", 403},
		{"request cannot assert firm", "test-token", "firm-a", "rewrite-selection", "test-revision", strings.Replace(validBody, `{`, `{"firm":"firm-a",`, 1), "invalid_input", 400},
		{"invalid input", "test-token", "firm-a", "rewrite-selection", "test-revision", strings.Replace(validBody, "make-concise", "unknown", 1), "invalid_input", 400},
		{"oversized input", "test-token", "firm-a", "rewrite-selection", "test-revision", strings.Replace(validBody, "Please kindly reply by Friday.", strings.Repeat("x", 100_000), 1), "invalid_input", 400},
		{"no approved provider", "test-token", "firm-a", "rewrite-selection", "", validBody, "provider_not_approved", 503},
		{"stale policy", "test-token", "firm-a", "rewrite-selection", "new-revision", validBody, "stale_policy", 409},
	} {
		t.Run(tc.name, func(t *testing.T) {
			calls := 0
			model := func(_ context.Context, text string) (string, error) {
				calls++
				if text != "Please kindly reply by Friday." {
					t.Errorf("unexpected provider input: %q", text)
				}
				return "Please reply by Friday.", nil
			}
			h := newHandler("firm-a", grant{token: "test-token", firm: tc.firm, app: "test-caller", workflow: tc.workflow}, tc.revision, model)
			req := httptest.NewRequest(http.MethodPost, "/v1/workflows/rewrite-selection/runs", strings.NewReader(tc.body))
			req.Header.Set("Authorization", "Bearer "+tc.token)
			req.Header.Set("Content-Type", "application/json")
			res := httptest.NewRecorder()
			h.ServeHTTP(res, req)
			if res.Code != tc.status {
				t.Fatalf("status %d: %s", res.Code, res.Body)
			}
			var reply struct {
				Error  string `json:"error"`
				Result struct {
					SuggestedText string `json:"suggested_text"`
				} `json:"result"`
			}
			if err := json.Unmarshal(res.Body.Bytes(), &reply); err != nil {
				t.Fatal(err)
			}
			if tc.status == http.StatusOK {
				if calls != 1 || reply.Result.SuggestedText != "Please reply by Friday." {
					t.Fatalf("calls %d, result %#v", calls, reply.Result)
				}
			} else if calls != 0 || reply.Error != tc.code || strings.Contains(res.Body.String(), "Please kindly") {
				t.Fatalf("calls %d, response %s", calls, res.Body)
			}
		})
	}
}
