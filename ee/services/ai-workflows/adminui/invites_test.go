//go:build linux

package adminui

import (
	"bytes"
	"crypto/ed25519"
	"encoding/base64"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"testing"
	"time"
)

func TestAdditionalAdminInvitation(t *testing.T) {
	cfg := Config{Origin: origin, RPID: host, Firm: "synthetic-firm", StateDir: t.TempDir()}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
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
	call := func(method, path string, body any, want int, cookies ...*http.Cookie) *httptest.ResponseRecorder {
		t.Helper()
		raw, err := json.Marshal(body)
		if err != nil {
			t.Fatal(err)
		}
		r := httptest.NewRequest(method, origin+path, bytes.NewReader(raw))
		r.TLS.ServerName = host
		r.RemoteAddr = "192.0.2.42:2400"
		r.Header.Set("Content-Type", "application/json")
		r.Header.Set("Origin", origin)
		for _, ck := range cookies {
			r.AddCookie(ck)
		}
		out := httptest.NewRecorder()
		c.ServeHTTP(out, r)
		if out.Code != want {
			t.Fatalf("%s: got %d, want %d", path, out.Code, want)
		}
		return out
	}
	post := func(path string, body any, want int, cookies ...*http.Cookie) *httptest.ResponseRecorder {
		t.Helper()
		return call("POST", "/auth/"+path, body, want, cookies...)
	}
	cookie := func(w *httptest.ResponseRecorder, name string) *http.Cookie {
		t.Helper()
		for _, ck := range w.Result().Cookies() {
			if ck.Name == name && ck.Value != "" {
				return ck
			}
		}
		t.Fatalf("missing %s cookie", name)
		return nil
	}
	options := func(w *httptest.ResponseRecorder) (map[string]any, *http.Cookie) {
		t.Helper()
		var result struct{ PublicKey map[string]any }
		if err := json.Unmarshal(w.Body.Bytes(), &result); err != nil {
			t.Fatal(err)
		}
		return result.PublicKey, cookie(w, ceremonyCookie)
	}
	key := func() ed25519.PrivateKey {
		t.Helper()
		_, k, err := ed25519.GenerateKey(nil)
		if err != nil {
			t.Fatal(err)
		}
		return k
	}
	first, second := key(), key()
	handle := func(pk map[string]any) string { t.Helper(); return pk["user"].(map[string]any)["id"].(string) }
	code, err := c.IssueCode()
	if err != nil {
		t.Fatal(err)
	}
	pk, ticket := options(post("setup/begin", map[string]string{"code": code}, 200))
	firstHandle := handle(pk)
	post("setup/finish", synthetic(t, first, pk, firstHandle, origin, true), 204, ticket)
	login := func(k ed25519.PrivateKey, h string) *http.Cookie {
		t.Helper()
		options, ticket := options(post("login/begin", nil, 200))
		return cookie(post("login/finish", synthetic(t, k, options, h, origin, false), 204, ticket), sessionCookie)
	}
	firstSession := login(first, firstHandle)
	otherSession := login(first, firstHandle)
	post("invite-issue/begin", nil, 401)
	post("invite-issue/finish", nil, 401, firstSession)
	post("invite/cancel", nil, 401)
	issue := func() string {
		t.Helper()
		pk, proof := options(post("invite-issue/begin", nil, 200, firstSession))
		assertion := synthetic(t, first, pk, firstHandle, origin, false)
		post("invite-issue/finish", assertion, 401, otherSession, proof)
		out := post("invite-issue/finish", assertion, 200, firstSession, proof)
		post("invite-issue/finish", assertion, 401, firstSession, proof)
		var result struct{ Code string }
		if err := json.Unmarshal(out.Body.Bytes(), &result); err != nil || result.Code == "" {
			t.Fatal("missing invitation")
		}
		return result.Code
	}
	redeem := func(code string, want int) *httptest.ResponseRecorder {
		t.Helper()
		return post("invite/begin", map[string]string{"code": code}, want)
	}
	cancelled := issue()
	pk, ticket = options(redeem(cancelled, 200))
	post("invite/cancel", nil, 204, firstSession)
	post("invite/finish", synthetic(t, second, pk, handle(pk), origin, true), 401, ticket)
	redeem(cancelled, 401)
	active := issue()
	issuerConsole := c
	otherFirm := cfg
	otherFirm.Firm = "another-synthetic-firm"
	otherFirm.StateDir = t.TempDir()
	if err := os.Chmod(otherFirm.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(otherFirm); err != nil {
		t.Fatal(err)
	}
	foreign, err := Open(otherFirm)
	if err != nil {
		t.Fatal(err)
	}
	defer foreign.Close()
	c = foreign
	redeem(active, 401)
	call("GET", "/settings", nil, 401, firstSession)
	c = issuerConsole
	pk, ticket = options(redeem(active, 200))
	secondHandle := handle(pk)
	redeem(active, 401)
	payload := synthetic(t, second, pk, secondHandle, origin, true)
	post("invite/finish", payload, 401)
	post("invite/finish", payload, 204, ticket)
	post("invite/finish", payload, 401, ticket)
	redeem(active, 401)
	secondSession := login(second, secondHandle)
	identity := func(ck *http.Cookie) []byte { return c.sessions[digest(ck.Value)].user }
	rawFirst, _ := base64.RawURLEncoding.DecodeString(firstHandle)
	rawSecond, _ := base64.RawURLEncoding.DecodeString(secondHandle)
	if bytes.Equal(rawFirst, rawSecond) || !bytes.Equal(identity(firstSession), rawFirst) || !bytes.Equal(identity(secondSession), rawSecond) {
		t.Fatal("sessions do not identify distinct enrolled admins")
	}
	pk, ticket = options(post("invite-issue/begin", nil, 200, secondSession))
	post("invite-issue/finish", synthetic(t, first, pk, firstHandle, origin, false), 401, secondSession, ticket)
	// Advance to a fresh endpoint rate window without sleeping.
	base := time.Now()
	c.now = func() time.Time { return base.Add(time.Minute) }
	pk, ticket = options(post("invite-issue/begin", nil, 200, firstSession))
	post("invite/cancel", nil, 204, firstSession)
	post("invite-issue/finish", synthetic(t, first, pk, firstHandle, origin, false), 401, firstSession, ticket)
	expired := issue()
	c.now = func() time.Time { return base.Add(inviteTTL + time.Minute) }
	redeem(expired, 401)
	// Pending invitations are never restored from disk. Both existing passkeys remain usable.
	c.now = func() time.Time { return base.Add(time.Minute) }
	post("invite/cancel", nil, 204, firstSession)
	pending := issue()
	post("invite/cancel", nil, 204, secondSession)
	redeem(pending, 200)
	if err := c.Close(); err != nil {
		t.Fatal(err)
	}
	c = open()
	redeem(pending, 401)
	call("GET", "/settings", nil, 401, secondSession)
	call("GET", "/settings", nil, 200, login(first, firstHandle))
	call("GET", "/settings", nil, 200, login(second, secondHandle))
}
