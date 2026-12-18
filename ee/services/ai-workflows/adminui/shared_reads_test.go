//go:build linux

package adminui

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"encoding/pem"
	"errors"
	"flag"
	"io"
	"math/big"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

var nativeActivityProbe = flag.String("native-activity-probe", "", "absolute path to the optional Rust synthetic TLS probe")

type fixtureReadGrant struct {
	actor   AIActor
	read    AIRead
	revoked bool
	expires time.Time
	canTest bool
}

type fixtureReadAuthority struct {
	mu          sync.Mutex
	grants      map[string]fixtureReadGrant
	unavailable bool
	omitAdmit   bool
	now         time.Time
}

func (a *fixtureReadAuthority) IdentifyAIActor(_ context.Context, token string) (AIActor, error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.unavailable {
		return AIActor{}, errors.New("synthetic authority unavailable")
	}
	g, ok := a.grants[token]
	if !ok {
		return AIActor{}, ErrAIUnauthenticated
	}
	return g.actor, nil
}

func (a *fixtureReadAuthority) AdmitAIRead(actor AIActor, operation AIRead, read func() error) error {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.omitAdmit {
		return nil
	}
	for _, grant := range a.grants {
		if grant.actor == actor && !grant.revoked && grant.read == operation && a.now.Before(grant.expires) {
			return read()
		}
	}
	return ErrAIDenied
}

func (a *fixtureReadAuthority) AdmitSyntheticModelTest(actor AIActor, op func() error) error {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.unavailable {
		return errors.New("synthetic authority unavailable")
	}
	for _, grant := range a.grants {
		if grant.actor == actor && grant.canTest && !grant.revoked && a.now.Before(grant.expires) {
			return op()
		}
	}
	return ErrAIDenied
}

func TestSharedAIReadsEnforcePermissionsAcrossRestart(t *testing.T) {
	f := newRecoveryFixture(t, "synthetic-firm")
	key, handle := f.enrollFirst()
	enableProviderFixture(t, f)
	const fixtureKey = "synthetic-provider-key-never-returned"
	if err := f.c.Close(); err != nil {
		t.Fatal(err)
	}
	cfg := AIInstallation{
		Firm: f.cfg.Firm, StateDir: f.cfg.StateDir, ProviderKeyFile: f.cfg.ProviderKeyFile,
		Origin: f.cfg.Origin, LegacyRPID: f.cfg.RPID,
	}
	actor := AIActor{Firm: cfg.Firm, User: "synthetic-actor", Session: "synthetic-session"}
	now := time.Unix(100, 0)
	expires := now.Add(time.Minute)
	auth := &fixtureReadAuthority{now: now, grants: map[string]fixtureReadGrant{
		"model-reader":    {actor: AIActor{cfg.Firm, actor.User, "model-session"}, read: ReadAIModels, expires: expires},
		"authorized":      {actor: actor, read: ReadAIActivity, expires: expires},
		"provider-reader": {actor: AIActor{cfg.Firm, actor.User, "provider-session"}, read: ReadAIProviders, expires: expires},
		"no-read":         {actor: AIActor{cfg.Firm, actor.User, "no-read-session"}, expires: expires},
		"other-firm":      {actor: AIActor{"other-firm", actor.User, "other-session"}, read: ReadAIActivity, expires: expires},
		"expired":         {actor: AIActor{cfg.Firm, actor.User, "expired-session"}, read: ReadAIActivity, expires: now},
		"revoked":         {actor: AIActor{cfg.Firm, actor.User, "revoked-session"}, read: ReadAIActivity, expires: expires, revoked: true},
	}}
	if endpoint, err := OpenSharedAIReads(cfg, nil); err == nil {
		_ = endpoint.Close()
		t.Fatal("activity opened without an authority")
	}
	open := func() *SharedAIReads {
		t.Helper()
		endpoint, err := OpenSharedAIReads(cfg, auth)
		if err != nil {
			t.Fatal(err)
		}
		return endpoint
	}
	call := func(endpoint *httptest.Server, method, path, token string, want int) string {
		t.Helper()
		request, err := http.NewRequest(method, endpoint.URL+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		if token != "" {
			request.Header.Set("Authorization", "Bearer "+token)
		}
		// Caller headers cannot select the firm or grant access.
		request.Header.Set("X-Firm-ID", cfg.Firm)
		request.Header.Set("X-Role", "admin")
		response, err := endpoint.Client().Do(request)
		if err != nil {
			t.Fatal(err)
		}
		defer response.Body.Close()
		if response.StatusCode != want || response.Header.Get("Cache-Control") != "no-store" {
			t.Fatalf("%s %s: got HTTP %d, want %d with no-store", method, path, response.StatusCode, want)
		}
		body, err := io.ReadAll(response.Body)
		if err != nil {
			t.Fatal(err)
		}
		return string(body)
	}
	read := func(endpoint *httptest.Server) []activityEvent {
		t.Helper()
		body := call(endpoint, http.MethodGet, SharedActivityPath, "authorized", http.StatusOK)
		for _, forbidden := range []string{fixtureKey, actor.User, actor.Session, "generation", "prompt", "response", "attachment", "cost", "tokens"} {
			if strings.Contains(body, forbidden) {
				t.Fatal("activity response contains unapproved metadata")
			}
		}
		var payload struct{ Events []activityEvent }
		decoder := json.NewDecoder(strings.NewReader(body))
		decoder.DisallowUnknownFields()
		if err := decoder.Decode(&payload); err != nil {
			t.Fatal(err)
		}
		if len(payload.Events) != 1 || payload.Events[0].Action != "connect" || payload.Events[0].Provider != providerconn.OpenAI || payload.Events[0].At.IsZero() {
			t.Fatal("activity response did not preserve the original lifecycle event")
		}
		return payload.Events
	}

	empty := open()
	emptyServer := httptest.NewTLSServer(empty)
	if body := call(emptyServer, http.MethodGet, SharedProvidersPath, "provider-reader", http.StatusOK); strings.TrimSpace(body) != `{"providers":[]}` {
		t.Fatal("an empty provider installation must return an empty array")
	}
	if *nativeActivityProbe != "" {
		runNativeAIProbeTLS(t, empty, "providers-empty")
	}
	emptyServer.Close()
	if err := empty.Close(); err != nil {
		t.Fatal(err)
	}
	f.c = nil
	f.reopen()
	session := f.login(key, handle)
	fields := url.Values{"provider": {"openai"}, "key": {fixtureKey}, "disclosure": {providerconn.DisclosureVersion}}
	providerRequest(t, f.c, "POST", providerSave, origin, fields, http.StatusSeeOther, session)
	if err := f.c.Close(); err != nil {
		t.Fatal(err)
	}
	first := open()
	originalServer := httptest.NewTLSServer(first)
	defer originalServer.Close()
	if duplicate, err := OpenSharedAIReads(cfg, auth); err == nil {
		_ = duplicate.Close()
		t.Fatal("two endpoints simultaneously opened the same provider installation")
	}
	for token, want := range map[string]int{"": 401, "unknown": 401, "no-read": 403, "other-firm": 403, "expired": 403} {
		call(originalServer, http.MethodGet, SharedActivityPath, token, want)
	}
	call(originalServer, http.MethodPost, SharedActivityPath, "authorized", http.StatusMethodNotAllowed)
	call(originalServer, http.MethodGet, "/auth/signin", "authorized", http.StatusNotFound)
	auth.mu.Lock()
	auth.unavailable = true
	auth.mu.Unlock()
	call(originalServer, http.MethodGet, SharedActivityPath, "authorized", http.StatusServiceUnavailable)
	auth.mu.Lock()
	auth.unavailable = false
	auth.mu.Unlock()
	call(originalServer, http.MethodGet, SharedProvidersPath, "authorized", http.StatusForbidden)
	call(originalServer, http.MethodGet, SharedModelsPath, "authorized", http.StatusForbidden)
	call(originalServer, http.MethodGet, SharedModelsPath, "model-reader", http.StatusServiceUnavailable)
	call(originalServer, http.MethodGet, SharedActivityPath, "provider-reader", http.StatusForbidden)
	call(originalServer, http.MethodGet, SharedProvidersPath, "other-firm", http.StatusForbidden)
	call(originalServer, http.MethodGet, SharedProvidersPath, "expired", http.StatusForbidden)
	call(originalServer, http.MethodPost, SharedProvidersPath, "provider-reader", http.StatusMethodNotAllowed)
	providers := call(originalServer, http.MethodGet, SharedProvidersPath, "provider-reader", http.StatusOK)
	if strings.TrimSpace(providers) != `{"providers":["openai"]}` {
		t.Fatal("provider status did not return only the expected provider name")
	}
	auth.mu.Lock()
	auth.omitAdmit = true
	auth.mu.Unlock()
	call(originalServer, http.MethodGet, SharedProvidersPath, "provider-reader", http.StatusServiceUnavailable)
	call(originalServer, http.MethodGet, SharedActivityPath, "authorized", http.StatusServiceUnavailable)
	auth.mu.Lock()
	auth.omitAdmit = false
	auth.mu.Unlock()
	before := read(originalServer)
	if *nativeActivityProbe != "" {
		checkNativeActivityTLS(t, first)
	}
	originalServer.Close()
	if err := first.Close(); err != nil {
		t.Fatal(err)
	}
	second := open()
	t.Cleanup(func() { _ = second.Close() })
	server := httptest.NewTLSServer(second)
	defer server.Close()
	after := read(server)
	if before[0] != after[0] {
		t.Fatal("the persisted event changed after reopening the installation")
	}
	auth.mu.Lock()
	auth.grants["authorized"] = fixtureReadGrant{actor: actor, read: ReadAIActivity, revoked: true, expires: expires}
	grant := auth.grants["provider-reader"]
	grant.revoked = true
	auth.grants["provider-reader"] = grant
	auth.mu.Unlock()
	call(server, http.MethodGet, SharedActivityPath, "authorized", http.StatusForbidden)
	call(server, http.MethodGet, SharedProvidersPath, "provider-reader", http.StatusForbidden)
}

func checkNativeActivityTLS(t *testing.T, handler http.Handler) {
	t.Helper()
	var redirectFollowed atomic.Bool
	faults := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/unexpected-redirect" {
			redirectFollowed.Store(true)
			http.NotFound(w, r)
			return
		}
		switch r.Header.Get("Authorization") {
		case "Bearer test-redirect":
			http.Redirect(w, r, "/unexpected-redirect", http.StatusTemporaryRedirect)
		case "Bearer test-invalid-response":
			w.Header().Set("Content-Type", "application/json")
			_, _ = io.WriteString(w, `{"events":[],"secret":"synthetic"}`)
		case "Bearer test-too-large":
			w.Header().Set("Content-Type", "application/json")
			_, _ = io.WriteString(w, `{"events":[]}`+strings.Repeat(" ", 512*1024))
		case "Bearer test-unavailable":
			http.Error(w, "synthetic failure", http.StatusServiceUnavailable)
		default:
			handler.ServeHTTP(w, r)
		}
	})
	runNativeAIProbeTLS(t, faults, "trusted", "untrusted")
	if redirectFollowed.Load() {
		t.Fatal("native activity probe followed a redirect")
	}
}

func runNativeAIProbeTLS(t *testing.T, handler http.Handler, scenarios ...string) {
	t.Helper()
	if !filepath.IsAbs(*nativeActivityProbe) {
		t.Fatal("native AI probe must be an absolute path")
	}
	server := httptest.NewUnstartedServer(handler)
	cert, ca := nativeProbeCertificates(t)
	server.TLS = &tls.Config{Certificates: []tls.Certificate{cert}, MinVersion: tls.VersionTLS12}
	server.StartTLS()
	defer server.Close()

	dir := t.TempDir()
	emptyCertDir := filepath.Join(dir, "empty-cert-directory")
	if err := os.Mkdir(emptyCertDir, 0700); err != nil {
		t.Fatal(err)
	}
	root := filepath.Join(dir, "fixture.pem")
	if err := os.WriteFile(root, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: ca}), 0600); err != nil {
		t.Fatal(err)
	}
	empty := filepath.Join(dir, "untrusted.pem")
	if err := os.WriteFile(empty, nil, 0600); err != nil {
		t.Fatal(err)
	}
	for _, scenario := range scenarios {
		certFile := root
		if scenario == "untrusted" {
			certFile = empty
		}
		ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
		probe := exec.CommandContext(ctx, *nativeActivityProbe, server.URL, scenario)
		probe.Env = []string{
			"SSL_CERT_FILE=" + certFile,
			"SSL_CERT_DIR=" + emptyCertDir,
			"HTTPS_PROXY=http://127.0.0.1:1",
		}
		out, err := probe.CombinedOutput()
		cancel()
		if err != nil {
			t.Fatalf("native AI probe (%s) failed: %v: %s", scenario, err, out)
		}
	}
}

// Use a separate ephemeral CA and leaf: the default httptest certificate
// doubles as a CA, which strict native verifiers can reject as a TLS leaf.
func nativeProbeCertificates(t *testing.T) (tls.Certificate, []byte) {
	t.Helper()
	caKey, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	leafKey, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now()
	ca := &x509.Certificate{
		SerialNumber: big.NewInt(1), NotBefore: now.Add(-time.Minute), NotAfter: now.Add(time.Hour),
		IsCA: true, BasicConstraintsValid: true, KeyUsage: x509.KeyUsageCertSign,
	}
	// The issuer needs a non-empty subject for native path building.
	ca.Subject.CommonName = "Synthetic Linchpin test CA"
	caDER, err := x509.CreateCertificate(rand.Reader, ca, ca, caKey.Public(), caKey)
	if err != nil {
		t.Fatal(err)
	}
	leaf := &x509.Certificate{
		SerialNumber: big.NewInt(2), NotBefore: ca.NotBefore, NotAfter: ca.NotAfter,
		IPAddresses: []net.IP{net.IPv4(127, 0, 0, 1), net.IPv6loopback},
		KeyUsage:    x509.KeyUsageDigitalSignature, ExtKeyUsage: []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
	}
	leafDER, err := x509.CreateCertificate(rand.Reader, leaf, ca, leafKey.Public(), caKey)
	if err != nil {
		t.Fatal(err)
	}
	return tls.Certificate{Certificate: [][]byte{leafDER}, PrivateKey: leafKey}, caDER
}
