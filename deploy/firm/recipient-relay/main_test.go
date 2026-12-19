package main

import (
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
)

func TestRelayBoundary(t *testing.T) {
	calls := make(chan *http.Request, 20)
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls <- r.Clone(r.Context())
		w.Header().Set("Content-Security-Policy", "default-src 'none'")
		w.Header().Set("Content-Range", "bytes 0-1/2")
		w.WriteHeader(http.StatusPartialContent)
		_, _ = io.WriteString(w, "ok")
	}))
	defer upstream.Close()
	target, _ := url.Parse(upstream.URL)
	relay := httptest.NewServer(newRelay(target))
	defer relay.Close()
	for _, tc := range []struct {
		method, path string
		allowed      bool
	}{
		{"GET", "/s/abc_-", true}, {"GET", "/assets/boot.js", true},
		{"GET", "/assets/style.css", true}, {"GET", "/assets/viewer.js", true}, {"GET", "/assets/viewer_bg.wasm", true},
		{"POST", "/v1/shares/abc/info", true}, {"POST", "/v1/shares/abc/claim", true},
		{"POST", "/v1/shares/abc/complete", true}, {"GET", "/v1/shares/abc/objects/0", true},
		{"POST", "/v1/shares", false}, {"DELETE", "/v1/shares/abc", false},
		{"GET", "/v1/shares/abc/claim", false}, {"POST", "/v1/shares/abc/objects/0", false},
		{"GET", "/s/%61bc", false}, {"GET", "/s/abc%2Fdef", false}, {"GET", "/s/../assets/boot.js", false},
		{"GET", "/assets/other.js", false}, {"GET", "/s/abc?x=1", false},
		// Staff-only surfaces must not be reachable through the recipient relay.
		{"GET", "/", false}, {"GET", "/login", false}, {"GET", "/app/", false},
		{"GET", "/app/admin/onboarding", false}, {"GET", "/health", false},
		{"GET", "/v1/shares", false}, {"GET", "/v1/shares/abc", false},
	} {
		req, err := http.NewRequest(tc.method, relay.URL+tc.path, strings.NewReader("{}"))
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Cookie", "staff=secret")
		req.Header.Set("Authorization", "Bearer service-secret")
		req.Header.Set("X-Forwarded-For", "1.2.3.4")
		req.Header.Set("Range", "bytes=0-1")
		req.Header.Set("Content-Type", "application/json")
		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		res.Body.Close()
		if tc.allowed {
			if res.StatusCode != http.StatusPartialContent || res.Header.Get("Content-Security-Policy") == "" || res.Header.Get("Content-Range") == "" {
				t.Fatalf("%s %s: response %v", tc.method, tc.path, res)
			}
			got := <-calls
			if got.Header.Get("Cookie") != "" || got.Header.Get("Authorization") != "" || got.Header.Get("X-Forwarded-For") != "" || got.Header.Get("Range") == "" || got.Header.Get("Content-Type") == "" {
				t.Fatalf("unsafe headers: %v", got.Header)
			}
		} else if res.StatusCode != http.StatusNotFound {
			t.Fatalf("%s %s: got %d", tc.method, tc.path, res.StatusCode)
		}
	}
	select {
	case req := <-calls:
		t.Fatalf("unexpected upstream request %s", req.URL)
	default:
	}
	req, _ := http.NewRequest("GET", relay.URL+"/v1/shares/abc/objects/0", nil)
	req.Header.Set("Authorization", "Claim synthetic-token")
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	res.Body.Close()
	if got := (<-calls).Header.Get("Authorization"); got != "Claim synthetic-token" {
		t.Fatalf("claim lost: %q", got)
	}
}

func TestUpstreamValidation(t *testing.T) {
	for _, tc := range []struct {
		value string
		ok    bool
	}{
		{"http://10.1.2.3:8080", true}, {"http://172.16.0.2:80", true}, {"http://192.168.1.2:9", true},
		{"http://127.0.0.1:8080", false}, {"http://8.8.8.8:80", false}, {"http://example.test:80", false},
		{"http://10.0.0.1:80/path", false}, {"http://10.0.0.1:80?x=1", false}, {"http://a@10.0.0.1:80", false},
		{"https://10.0.0.1:80", false}, {"http://10.0.0.1", false}, {"http://10.0.0.1:0", false},
	} {
		_, err := parseUpstream(tc.value)
		if (err == nil) != tc.ok {
			t.Errorf("%q: %v", tc.value, err)
		}
	}
}
