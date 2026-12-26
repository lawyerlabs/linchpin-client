//go:build linux

package adminui

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/fxamacker/cbor/v2"
	browserassets "github.com/lawyerlabs/linchpin-client/assets"
)

const host = "admin.example.com"
const origin = "https://" + host

func TestBootstrapAndSession(t *testing.T) {
	now := time.Now()
	cfg := Config{Origin: origin, RPID: host, Firm: "synthetic-firm", StateDir: t.TempDir()}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if c, err := Open(cfg); err == nil {
		c.Close()
		t.Fatal("opened uninitialized state")
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(cfg); err == nil {
		t.Fatal("initialized twice")
	}
	oldPath := filepath.Join(cfg.StateDir, "admin.json")
	old, err := os.ReadFile(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	open := func() *Console {
		c, err := Open(cfg)
		if err != nil {
			t.Fatal(err)
		}
		c.now = func() time.Time { return now }
		t.Cleanup(func() { _ = c.Close() })
		return c
	}
	c := open()
	if other, err := Open(cfg); err == nil {
		other.Close()
		t.Fatal("second process obtained state lock")
	}
	call := func(method, path, source string, cookie *http.Cookie, body any, want int) *httptest.ResponseRecorder {
		t.Helper()
		raw, err := json.Marshal(body)
		if err != nil {
			t.Fatal(err)
		}
		r := httptest.NewRequest(method, origin+path, bytes.NewReader(raw))
		r.TLS.ServerName = cfg.RPID
		r.RemoteAddr = "192.0.2.20:5000"
		r.Header.Set("Origin", source)
		r.Header.Set("Content-Type", "application/json")
		if cookie != nil {
			r.AddCookie(cookie)
		}
		w := httptest.NewRecorder()
		c.ServeHTTP(w, r)
		if want >= 0 && w.Code != want {
			t.Fatalf("%s %s: got %d want %d: %s", method, path, w.Code, want, w.Body.String())
		}
		return w
	}
	mint := func() string {
		t.Helper()
		code, err := c.IssueCode()
		if err != nil {
			t.Fatal(err)
		}
		return code
	}
	options := func(w *httptest.ResponseRecorder) (map[string]any, *http.Cookie) {
		t.Helper()
		var v struct{ PublicKey map[string]any }
		if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
			t.Fatal(err)
		}
		return v.PublicKey, w.Result().Cookies()[0]
	}
	get := func(cookie *http.Cookie, want int) { call("GET", "/settings", "", cookie, nil, want) }
	begin := func(kind string, body any, want int) *httptest.ResponseRecorder {
		return call("POST", "/auth/"+kind+"/begin", origin, nil, body, want)
	}
	finish := func(kind string, cookie *http.Cookie, body any, want int) *httptest.ResponseRecorder {
		return call("POST", "/auth/"+kind+"/finish", origin, cookie, body, want)
	}
	css := call("GET", "/settings.css", "", nil, nil, 200)
	if css.Header().Get("Content-Type") != "text/css; charset=utf-8" || !strings.HasPrefix(css.Body.String(), browserassets.BrowserTokens) ||
		!strings.Contains(css.Body.String(), "background: var(--surface-page)") {
		t.Fatal("settings stylesheet must serve shared browser tokens before console styles")
	}
	get(nil, 401)
	plain := httptest.NewRequest("GET", "http://admin.example.test/setup", nil)
	plain.Header.Set("X-Forwarded-Proto", "https")
	unauthorized := httptest.NewRecorder()
	c.ServeHTTP(unauthorized, plain)
	if unauthorized.Code != 421 {
		t.Fatal("accepted non-TLS request")
	}
	get(&http.Cookie{Name: sessionCookie, Value: "invalid"}, 401)
	now = now.Add(-time.Hour)
	expired := mint()
	now = now.Add(time.Hour)
	begin("setup", map[string]string{"code": expired}, 401)
	code := mint()
	if err := c.Close(); err != nil {
		t.Fatal(err)
	}
	wrong := cfg
	wrong.Firm = "other-firm"
	if other, err := Open(wrong); err == nil {
		other.Close()
		t.Fatal("accepted state from another firm")
	}
	c = open()
	request := map[string]string{"code": code}
	call("POST", "/auth/setup/begin", "https://other.example.test", nil, request, 403)
	pub, ticket := options(begin("setup", request, 200))
	begin("setup", request, 401)
	_, priv, err := ed25519.GenerateKey(nil)
	if err != nil {
		t.Fatal(err)
	}
	handle := pub["user"].(map[string]any)["id"].(string)
	reg := synthetic(t, priv, pub, handle, origin, true)
	finish("setup", nil, reg, 401)
	finish("login", ticket, reg, 401)
	results := make(chan int, 2)
	for range 2 {
		go func() { results <- finish("setup", ticket, reg, -1).Code }()
	}
	a, b := <-results, <-results
	if !(a == 204 && b == 401 || a == 401 && b == 204) {
		t.Fatalf("concurrent finishes: %d, %d", a, b)
	}
	if _, err := c.IssueCode(); err == nil {
		t.Fatal("operator reopened completed setup")
	}
	if err := c.Close(); err != nil {
		t.Fatal(err)
	}
	c = open()
	begin("setup", request, 401)
	p, tk := options(begin("login", nil, 200))
	now = now.Add(time.Hour)
	finish("login", tk, synthetic(t, priv, p, handle, origin, false), 401)
	now = now.Add(-time.Hour)
	p, tk = options(begin("login", nil, 200))
	finish("login", tk, synthetic(t, priv, p, handle, "https://other.example.test", false), 401)
	finish("login", tk, synthetic(t, priv, p, handle, origin, false), 401)
	p, tk = options(begin("login", nil, 200))
	w := finish("login", tk, synthetic(t, priv, p, handle, origin, false), 204)
	var session *http.Cookie
	for _, ck := range w.Result().Cookies() {
		if ck.Name == sessionCookie {
			session = ck
		}
	}
	if session == nil || !session.Secure || !session.HttpOnly || session.SameSite != http.SameSiteStrictMode || session.Path != "/" || session.Domain != "" {
		t.Fatal("insecure session cookie")
	}
	get(session, 200)
	call("POST", "/auth/logout", "https://other.example.test", session, nil, 403)
	get(session, 200)
	now = now.Add(sessionTTL)
	get(session, 401)
	now = now.Add(-sessionTTL)
	call("POST", "/auth/logout", origin, session, nil, 303)
	get(session, 401)
	call("GET", "/setup", "", nil, nil, 404)

	p, tk = options(begin("login", nil, 200))
	w = finish("login", tk, synthetic(t, priv, p, handle, origin, false), 204)
	for _, ck := range w.Result().Cookies() {
		if ck.Name == sessionCookie {
			session = ck
		}
	}
	get(session, 200)
	if err := c.Close(); err != nil {
		t.Fatal(err)
	}
	c = open()
	get(session, 401)
	if err := c.Close(); err != nil {
		t.Fatal(err)
	}
	for _, rolledBack := range [][]byte{nil, []byte("not json"), old} {
		if rolledBack == nil {
			err = os.Remove(oldPath)
		} else {
			err = os.WriteFile(oldPath, rolledBack, 0600)
		}
		if err != nil {
			t.Fatal(err)
		}
		if other, err := Open(cfg); err == nil {
			other.Close()
			t.Fatal("opened lost, corrupt or rolled-back state")
		}
		if err := Initialize(cfg); err == nil {
			t.Fatal("initialized an existing installation after losing state")
		}
	}
}

func TestCredentialRecordRestoreDoesNotReopenBootstrapCode(t *testing.T) {
	cfg := Config{Origin: origin, RPID: host, Firm: "synthetic-firm", StateDir: t.TempDir()}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(cfg.StateDir, stateFile)
	open := func() *Console {
		t.Helper()
		c, err := Open(cfg)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = c.Close() })
		return c
	}
	c := open()
	issue := func() string {
		t.Helper()
		code, err := c.IssueCode()
		if err != nil {
			t.Fatal(err)
		}
		return code
	}
	snapshot := func() []byte {
		t.Helper()
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		return data
	}
	restore := func(data []byte) {
		t.Helper()
		if err := c.Close(); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, data, 0600); err != nil {
			t.Fatal(err)
		}
		c = open()
	}
	begin := func(code string, want int) {
		t.Helper()
		body, err := json.Marshal(map[string]string{"code": code})
		if err != nil {
			t.Fatal(err)
		}
		r := httptest.NewRequest("POST", origin+"/auth/setup/begin", bytes.NewReader(body))
		r.TLS.ServerName = cfg.RPID
		r.Header.Set("Origin", origin)
		r.Header.Set("Content-Type", "application/json")
		w := httptest.NewRecorder()
		c.ServeHTTP(w, r)
		if w.Code != want {
			t.Fatalf("setup begin after record restore: got %d, want %d", w.Code, want)
		}
	}
	replaced := issue()
	beforeReplacement := snapshot()
	active := issue()
	beforeRedemption := snapshot()
	restore(beforeReplacement)
	begin(replaced, 401)
	begin(active, 200)
	restore(beforeRedemption)
	begin(active, 401)
	begin(issue(), 200)
}

func TestHostAndAttemptIsolation(t *testing.T) {
	cfg := Config{Origin: origin, RPID: host, Firm: "synthetic-firm", StateDir: t.TempDir()}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	for _, badOrigin := range []string{origin + ":8443", origin + ":443", origin + "/", "http://" + host, "https://other.example.com", "https://user@" + host} {
		bad := cfg
		bad.Origin = badOrigin
		if _, err := validateOrigin(bad); err == nil {
			t.Errorf("accepted invalid public origin %q", badOrigin)
		}
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	c, err := Open(cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer c.Close()
	now := time.Now()
	c.now = func() time.Time { return now }
	call := func(kind, host, sni, peer, forwarded string) int {
		r := httptest.NewRequest("POST", origin+"/auth/"+kind+"/begin", strings.NewReader(`{"code":"wrong"}`))
		r.TLS.ServerName, r.Host, r.RemoteAddr = sni, host, peer
		r.Header.Set("Origin", origin)
		r.Header.Set("Content-Type", "application/json")
		r.Header.Set("X-Forwarded-For", forwarded)
		w := httptest.NewRecorder()
		c.ServeHTTP(w, r)
		return w.Code
	}
	if call("setup", cfg.RPID+":8443", cfg.RPID, "192.0.2.10:5000", "") != 421 || call("setup", cfg.RPID, "other.example.test", "192.0.2.10:5000", "") != 421 {
		t.Fatal("accepted mismatched HTTP authority or TLS name")
	}
	for _, kind := range []string{"setup", "login"} {
		for i := 0; i < perClientLimit; i++ {
			if call(kind, cfg.RPID, cfg.RPID, "192.0.2.10:5000", "") != 401 {
				t.Fatal("limited ordinary client too early")
			}
		}
		for range globalLimit * 2 {
			if call(kind, cfg.RPID, cfg.RPID, "192.0.2.10:5001", "192.0.2.11") != 429 {
				t.Fatal("first client evaded its budget")
			}
		}
		if call(kind, cfg.RPID, cfg.RPID, "192.0.2.11:5000", "") != 401 {
			t.Fatal("first client exhausted second client's budget")
		}
	}
	bucket := c.attempts["setupbegin"]
	for i := 0; i < globalLimit*2; i++ {
		c.allow("setupbegin", netip.AddrFrom4([4]byte{198, 51, byte(i >> 8), byte(i)}))
	}
	if len(bucket.clients) > globalLimit || c.allow("setupbegin", netip.MustParseAddr("203.0.113.2")) {
		t.Fatal("global budget or state is unbounded")
	}
	now = now.Add(time.Minute)
	if !c.allow("setupbegin", netip.MustParseAddr("203.0.113.2")) || len(c.attempts["setupbegin"].clients) != 1 {
		t.Fatal("previous minute's clients retained")
	}
}

func TestLocalModeDoesNotAcceptRemotePeers(t *testing.T) {
	cfg := Config{Origin: "https://admin.example.test:18452", RPID: "admin.example.test", Firm: "synthetic-firm", StateDir: t.TempDir(), LocalTest: true}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	console, err := Open(cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer console.Close()
	for peer, want := range map[string]int{"192.0.2.10:2244": 421, "127.0.0.1:2244": 200} {
		r := httptest.NewRequest("GET", cfg.Origin+"/setup", nil)
		r.TLS.ServerName, r.RemoteAddr = cfg.RPID, peer
		r.Header.Set("X-Forwarded-For", "127.0.0.1")
		w := httptest.NewRecorder()
		console.ServeHTTP(w, r)
		if w.Code != want {
			t.Fatalf("local-mode peer: got %d want %d", w.Code, want)
		}
	}
}

// A synthetic Ed25519 authenticator with no attestation and a zero (unsupported) counter.
// It emits WebAuthn wire messages only; production verifies them with the library.
func synthetic(t *testing.T, key ed25519.PrivateKey, pk map[string]any, handle, source string, create bool) map[string]any {
	t.Helper()
	b64 := base64.RawURLEncoding.EncodeToString
	encode := func(v any) []byte {
		t.Helper()
		b, err := cbor.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	keyID := sha256.Sum256(key.Public().(ed25519.PublicKey))
	id := keyID[:]
	rpID, _ := pk["rpId"].(string)
	if create {
		rpID, _ = pk["rp"].(map[string]any)["id"].(string)
	}
	rp := sha256.Sum256([]byte(rpID))
	data := append(rp[:], 0x05, 0, 0, 0, 0)
	kind := "webauthn.get"
	if create {
		kind = "webauthn.create"
	}
	client, err := json.Marshal(map[string]any{"type": kind, "challenge": pk["challenge"], "origin": source})
	if err != nil {
		t.Fatal(err)
	}
	response := map[string]any{"clientDataJSON": b64(client)}
	if create {
		data[32] |= 0x40
		data = append(data, make([]byte, 16)...)
		data = binary.BigEndian.AppendUint16(data, uint16(len(id)))
		data = append(data, id...)
		data = append(data, encode(map[int]any{1: 1, 3: -8, -1: 6, -2: []byte(key.Public().(ed25519.PublicKey))})...)
		response["attestationObject"] = b64(encode(map[string]any{"fmt": "none", "authData": data, "attStmt": map[string]any{}}))
	} else {
		hash := sha256.Sum256(client)
		response["authenticatorData"] = b64(data)
		response["signature"] = b64(ed25519.Sign(key, append(data, hash[:]...)))
		response["userHandle"] = handle
	}
	return map[string]any{"id": b64(id), "rawId": b64(id), "type": "public-key", "response": response, "clientExtensionResults": map[string]any{}}
}
