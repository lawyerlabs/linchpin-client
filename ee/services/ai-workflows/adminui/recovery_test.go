//go:build linux

package adminui

import (
	"bytes"
	"crypto/ed25519"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestOperatorRecovery(t *testing.T) {
	t.Run("requires operator, persists new credential, retains old credential", func(t *testing.T) {
		f := newRecoveryFixture(t, "synthetic-firm")
		if _, err := f.c.StartRecovery(); err == nil {
			t.Fatal("opened recovery before enrollment")
		}
		oldKey, oldHandle := f.enrollFirst()
		oldSession := f.login(oldKey, oldHandle)
		pk, proof := f.options(f.post("invite-issue/begin", nil, 200, oldSession))
		issued := f.post("invite-issue/finish", synthetic(t, oldKey, pk, oldHandle, origin, false), 200, oldSession, proof)
		var invite struct{ Code string }
		if err := json.Unmarshal(issued.Body.Bytes(), &invite); err != nil || invite.Code == "" {
			t.Fatal("expected outstanding invitation")
		}
		f.call("GET", "/recover", origin, nil, 404)
		f.post("recover/begin", map[string]string{"code": "synthetic-invalid"}, 401)
		if _, err := f.c.StartRecovery(); err == nil {
			t.Fatal("opened recovery inside a running console")
		}
		f.reopen()
		code := f.start()
		f.call("GET", "/settings", origin, nil, 401, oldSession)
		f.post("invite/begin", map[string]string{"code": invite.Code}, 401)
		if _, err := f.c.StartRecovery(); err == nil {
			t.Fatal("opened a second window in the same process")
		}
		for _, filename := range []string{stateFile, markerFile} {
			b, err := os.ReadFile(filepath.Join(f.cfg.StateDir, filename))
			if err != nil {
				t.Fatal(err)
			}
			if bytes.Contains(b, []byte(code)) {
				t.Fatal("raw recovery code persisted")
			}
		}
		f.call("GET", "/recover", origin, nil, 200)
		f.call("POST", "/auth/recover/begin", "https://wrong.example.com", map[string]string{"code": code}, 403)
		foreign := newRecoveryFixture(t, "other-synthetic-firm")
		foreign.enrollFirst()
		foreign.reopen()
		foreign.start()
		foreign.post("recover/begin", map[string]string{"code": code}, 401)
		pk, ticket := f.begin(code)
		newKey := recoveryKey(t)
		handle := recoveryHandle(pk)
		assertion := synthetic(t, newKey, pk, handle, origin, true)
		f.call("GET", "/recover", origin, nil, 404)
		f.post("recover/begin", map[string]string{"code": code}, 401)
		f.post("recover/finish", assertion, 401)
		f.post("setup/finish", assertion, 401, ticket)
		f.post("recover/finish", assertion, 204, ticket)
		f.post("recover/finish", assertion, 401, ticket)
		f.reopen()
		f.post("recover/begin", map[string]string{"code": code}, 401)
		f.call("GET", "/setup", origin, nil, 404)
		if _, err := f.c.IssueCode(); err == nil {
			t.Fatal("reopened first-admin setup")
		}
		f.call("GET", "/settings", origin, nil, 200, f.login(oldKey, oldHandle))
		f.call("GET", "/settings", origin, nil, 200, f.login(newKey, handle))
	})
	t.Run("window and ceremony do not survive restart or expiry", func(t *testing.T) {
		f := newRecoveryFixture(t, "synthetic-firm")
		f.enrollFirst()
		f.reopen()
		unused := f.start()
		f.reopen()
		f.post("recover/begin", map[string]string{"code": unused}, 401)
		f.reopen()
		pendingCode := f.start()
		pk, ticket := f.begin(pendingCode)
		f.reopen()
		f.post("recover/finish", synthetic(t, recoveryKey(t), pk, recoveryHandle(pk), origin, true), 401, ticket)
		f.reopen()
		clock := time.Now()
		f.c.now = func() time.Time { return clock }
		expired := f.start()
		clock = clock.Add(recoveryTTL)
		f.post("recover/begin", map[string]string{"code": expired}, 401)
		f.reopen()
		clock = time.Now()
		f.c.now = func() time.Time { return clock }
		valid := f.start()
		pk, ticket = f.begin(valid)
		clock = clock.Add(recoveryTTL)
		f.post("recover/finish", synthetic(t, recoveryKey(t), pk, recoveryHandle(pk), origin, true), 401, ticket)
		f.reopen()
		valid = f.start()
		pk, ticket = f.begin(valid)
		key := recoveryKey(t)
		f.post("recover/finish", synthetic(t, key, pk, recoveryHandle(pk), "https://wrong.example.com", true), 401, ticket)
		f.post("recover/finish", synthetic(t, key, pk, recoveryHandle(pk), origin, true), 401, ticket)
	})
	t.Run("credential write failure closes recovery", func(t *testing.T) {
		f := newRecoveryFixture(t, "synthetic-firm")
		key, handle := f.enrollFirst()
		f.reopen()
		code := f.start()
		pk, ticket := f.begin(code)
		path := filepath.Join(f.cfg.StateDir, stateFile)
		backup := path + ".saved"
		if err := os.Rename(path, backup); err != nil {
			t.Fatal(err)
		}
		if err := os.Mkdir(path, 0700); err != nil {
			t.Fatal(err)
		}
		f.post("recover/finish", synthetic(t, recoveryKey(t), pk, recoveryHandle(pk), origin, true), 500, ticket)
		f.post("recover/begin", map[string]string{"code": code}, 503)
		if err := f.c.Close(); err != nil {
			t.Fatal(err)
		}
		if c, err := Open(f.cfg); err == nil {
			c.Close()
			t.Fatal("opened console with invalid state")
		}
		if err := os.Remove(path); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(backup, path); err != nil {
			t.Fatal(err)
		}
		f.reopen()
		f.post("recover/begin", map[string]string{"code": code}, 401)
		f.call("GET", "/settings", origin, nil, 200, f.login(key, handle))
	})
}

type recoveryFixture struct {
	t   *testing.T
	cfg Config
	c   *Console
}

func newRecoveryFixture(t *testing.T, firm string) *recoveryFixture {
	t.Helper()
	cfg := Config{Origin: origin, RPID: host, Firm: firm, StateDir: t.TempDir()}
	if err := os.Chmod(cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(cfg); err != nil {
		t.Fatal(err)
	}
	f := &recoveryFixture{t: t, cfg: cfg}
	f.reopen()
	return f
}
func (f *recoveryFixture) reopen() {
	f.t.Helper()
	if f.c != nil {
		if err := f.c.Close(); err != nil {
			f.t.Fatal(err)
		}
	}
	c, err := Open(f.cfg)
	if err != nil {
		f.t.Fatal(err)
	}
	f.c = c
	f.t.Cleanup(func() { _ = c.Close() })
}
func (f *recoveryFixture) start() string {
	f.t.Helper()
	code, err := f.c.StartRecovery()
	if err != nil {
		f.t.Fatal(err)
	}
	return code
}
func (f *recoveryFixture) call(method, path, source string, body any, want int, cookies ...*http.Cookie) *httptest.ResponseRecorder {
	f.t.Helper()
	b, err := json.Marshal(body)
	if err != nil {
		f.t.Fatal(err)
	}
	r := httptest.NewRequest(method, f.cfg.Origin+path, bytes.NewReader(b))
	r.TLS.ServerName = f.cfg.RPID
	r.RemoteAddr = "127.0.0.1:1234"
	r.Header.Set("Origin", source)
	r.Header.Set("Content-Type", "application/json")
	for _, c := range cookies {
		r.AddCookie(c)
	}
	w := httptest.NewRecorder()
	f.c.ServeHTTP(w, r)
	if w.Code != want {
		f.t.Fatalf("%s: got %d, want %d", path, w.Code, want)
	}
	return w
}
func (f *recoveryFixture) post(path string, body any, want int, cookies ...*http.Cookie) *httptest.ResponseRecorder {
	f.t.Helper()
	return f.call("POST", "/auth/"+path, f.cfg.Origin, body, want, cookies...)
}
func (f *recoveryFixture) options(w *httptest.ResponseRecorder) (map[string]any, *http.Cookie) {
	f.t.Helper()
	var result struct{ PublicKey map[string]any }
	if err := json.Unmarshal(w.Body.Bytes(), &result); err != nil {
		f.t.Fatal(err)
	}
	return result.PublicKey, f.cookie(w, ceremonyCookie)
}
func (f *recoveryFixture) cookie(w *httptest.ResponseRecorder, name string) *http.Cookie {
	f.t.Helper()
	for _, c := range w.Result().Cookies() {
		if c.Name == name && c.Value != "" {
			return c
		}
	}
	f.t.Fatalf("missing %s cookie", name)
	return nil
}
func (f *recoveryFixture) begin(code string) (map[string]any, *http.Cookie) {
	f.t.Helper()
	return f.options(f.post("recover/begin", map[string]string{"code": code}, 200))
}
func recoveryKey(t *testing.T) ed25519.PrivateKey {
	t.Helper()
	_, key, err := ed25519.GenerateKey(nil)
	if err != nil {
		t.Fatal(err)
	}
	return key
}
func recoveryHandle(pk map[string]any) string { return pk["user"].(map[string]any)["id"].(string) }
func (f *recoveryFixture) enrollFirst() (ed25519.PrivateKey, string) {
	f.t.Helper()
	code, err := f.c.IssueCode()
	if err != nil {
		f.t.Fatal(err)
	}
	pk, ticket := f.options(f.post("setup/begin", map[string]string{"code": code}, 200))
	key := recoveryKey(f.t)
	handle := recoveryHandle(pk)
	f.post("setup/finish", synthetic(f.t, key, pk, handle, f.cfg.Origin, true), 204, ticket)
	return key, handle
}
func (f *recoveryFixture) login(key ed25519.PrivateKey, handle string) *http.Cookie {
	f.t.Helper()
	pk, ticket := f.options(f.post("login/begin", nil, 200))
	return f.cookie(f.post("login/finish", synthetic(f.t, key, pk, handle, f.cfg.Origin, false), 204, ticket), sessionCookie)
}
