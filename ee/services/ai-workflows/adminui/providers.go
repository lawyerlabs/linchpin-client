//go:build linux

package adminui

import (
	"bytes"
	"encoding/base64"
	"errors"
	"html/template"
	"io"
	"mime"
	"net/http"
	"net/netip"
	"net/url"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

const (
	providerPage        = "/settings/providers"
	providerSave        = providerPage + "/save"
	providerDisconnect  = providerPage + "/disconnect"
	providerStart       = providerPage + "/openrouter/start"
	providerComplete    = providerPage + "/openrouter/complete"
	providerProbe       = providerPage + "/openrouter/test"
	providerScript      = "/provider-callback.js"
	providerStateCookie = "__Host-linchpin-provider-connect"
)

// InitializeProviders is for the offline operator command after admin init.
// Holding the existing installation lock prevents a second local authority.
func InitializeProviders(cfg Config) error {
	if _, err := validateOrigin(cfg); err != nil {
		return err
	}
	_, marker, lock, err := openStore(cfg)
	if err != nil {
		return err
	}
	defer lock.Close()
	return providerconn.Initialize(providerconn.Config{Dir: cfg.StateDir, KeyFile: cfg.ProviderKeyFile, Firm: cfg.Firm, Origin: cfg.Origin, Installation: marker.ID})
}

// ProviderConnection is the safe metadata view for single-process policy
// composition. The caller must already hold the shared AdmissionGate. It
// grants no workflow access and does not open a credential.
func (c *Console) ProviderConnection(firm, ref string) (connected bool, generation string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.unavailable || c.providers == nil || c.config.AdmissionGate == nil {
		return false, ""
	}
	status := c.providers.Lookup(firm, ref)
	return status.Connected, status.Generation
}

// ResolveProvider is for trusted dispatch preparation only. The caller must
// already hold the shared AdmissionGate and have authorized the exact firm,
// reference, generation, model and route. Neither value is a client response.
func (c *Console) ResolveProvider(firm, ref, generation string) (baseURL, key string, err error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.unavailable || c.providers == nil || c.config.AdmissionGate == nil {
		return "", "", providerconn.ErrUnavailable
	}
	return c.providers.Resolve(firm, ref, generation)
}

func isProviderRoute(path string) bool {
	switch path {
	case providerPage, providerSave, providerDisconnect, providerStart, providerComplete, providerProbe, providerconn.OpenRouterCallbackPath, providerScript:
		return true
	}
	return false
}

// The console owns the provider store in standalone admin mode. A composing
// process may supply the workflow admission gate instead of adding another
// mutable authority. Lock order is gate -> Console.mu -> provider Store.mu.
func (c *Console) admitProvider(a providerconn.Actor, op func() error) error {
	unlock := c.lockAdmission()
	defer unlock()
	decoded, err := base64.RawURLEncoding.DecodeString(a.Session)
	if err != nil || len(decoded) != 32 {
		return providerconn.ErrForbidden
	}
	current, err := c.providerActorLocked([32]byte(decoded))
	if err != nil {
		return err
	}
	if a != current {
		return providerconn.ErrForbidden
	}
	return op()
}

func (c *Console) providerActorLocked(id [32]byte) (providerconn.Actor, error) {
	if c.unavailable {
		return providerconn.Actor{}, providerconn.ErrUnavailable
	}
	session := c.sessions[id]
	index, _ := c.disk.owner(session.user)
	if index < 0 || !c.now().Before(session.until) {
		return providerconn.Actor{}, providerconn.ErrForbidden
	}
	return providerconn.Actor{Firm: c.config.Firm, Admin: base64.RawURLEncoding.EncodeToString(session.user), Session: base64.RawURLEncoding.EncodeToString(id[:])}, nil
}

func (c *Console) serveProvider(w http.ResponseWriter, r *http.Request, peer netip.Addr) {
	path := r.URL.Path
	switch path {
	case providerconn.OpenRouterCallbackPath, providerScript:
		w.Header().Set("Referrer-Policy", "no-referrer")
		if r.Method != http.MethodGet {
			reject(w, 405)
			return
		}
		if path == providerScript {
			asset(w, "pages/provider-callback.js", "text/javascript; charset=utf-8")
			return
		}
		// Cross-site GET is only a landing document. Never read the query on the server.
		asset(w, "pages/provider-callback.html", "text/html; charset=utf-8")
		return
	case providerPage:
		if r.Method != http.MethodGet {
			reject(w, 405)
			return
		}
	default:
		if r.Method != http.MethodPost {
			reject(w, 405)
			return
		}
		if !c.sameOrigin(r) {
			reject(w, 403)
			return
		}
		if r.URL.RawQuery != "" {
			reject(w, 400)
			return
		}
	}

	c.mu.Lock()
	a, err := c.providerActorLocked(cookieID(r, sessionCookie))
	allowed := err != nil || path == providerPage || c.allow(path, peer)
	c.mu.Unlock()
	if err != nil {
		providerError(w, err)
		return
	}
	if !allowed {
		reject(w, 429)
		return
	}
	if path == providerPage {
		c.renderProviderSettings(w, a)
		return
	}
	if path == providerProbe && c.openRouterTest == nil {
		reject(w, 404)
		return
	}
	if c.providers == nil {
		reject(w, 503)
		return
	}
	form, ok := providerForm(w, r)
	if !ok {
		return
	}

	switch path {
	case providerSave:
		if !formFields(form, "provider", "key", "disclosure") {
			reject(w, 400)
			return
		}
		_, err = c.providers.Put(a, providerconn.Provider(form.Get("provider")), form.Get("key"), form.Get("disclosure"))
	case providerDisconnect:
		if !formFields(form, "provider") {
			reject(w, 400)
			return
		}
		err = c.providers.Disconnect(a, providerconn.Provider(form.Get("provider")))
	case providerStart:
		if c.config.LocalTest {
			reject(w, 503)
			return
		}
		if !formFields(form, "disclosure") {
			reject(w, 400)
			return
		}
		var start providerconn.ConnectStart
		start, err = c.providers.BeginOpenRouter(a, form.Get("disclosure"))
		if err == nil {
			w.Header().Set("Referrer-Policy", "no-referrer")
			setProviderCookie(w, start.State, start.ExpiresAt)
			renderPage(w, "provider-continue.html", start.AuthorizationURL)
			return
		}
	case providerProbe:
		if !formFields(form, "generation", "confirm") || form.Get("generation") == "" || form.Get("confirm") != "yes" {
			reject(w, 400)
			return
		}
		c.serveOpenRouterProbe(w, r, a, form.Get("generation"))
		return
	case providerComplete:
		if !formFields(form, "code") {
			reject(w, 400)
			return
		}
		ck, cookieErr := r.Cookie(providerStateCookie)
		if cookieErr != nil {
			providerError(w, providerconn.ErrConnectState)
			return
		}
		setProviderCookie(w, "", time.Time{})
		_, err = c.providers.CompleteOpenRouter(r.Context(), a, ck.Value, form.Get("code"))
		if err == nil {
			w.WriteHeader(http.StatusNoContent)
			return
		}
	}
	if err != nil {
		providerError(w, err)
		return
	}
	http.Redirect(w, r, providerPage, http.StatusSeeOther)
}

func providerForm(w http.ResponseWriter, r *http.Request) (url.Values, bool) {
	media, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
	if err != nil || media != "application/x-www-form-urlencoded" {
		reject(w, 415)
		return nil, false
	}
	b, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 16<<10))
	if err != nil {
		reject(w, 400)
		return nil, false
	}
	defer clear(b)
	form, err := url.ParseQuery(string(b))
	if err != nil {
		reject(w, 400)
		return nil, false
	}
	return form, true
}

func formFields(form url.Values, names ...string) bool {
	if len(form) != len(names) {
		return false
	}
	for _, name := range names {
		if len(form[name]) != 1 {
			return false
		}
	}
	return true
}

func setProviderCookie(w http.ResponseWriter, value string, expiry time.Time) {
	ck := &http.Cookie{Name: providerStateCookie, Value: value, Path: "/", Secure: true, HttpOnly: true, SameSite: http.SameSiteLaxMode, Expires: expiry}
	if value == "" {
		ck.MaxAge = -1
	}
	http.SetCookie(w, ck)
}

func providerError(w http.ResponseWriter, err error) {
	status, message := 503, "Provider connections are unavailable. Contact your deployment operator."
	switch {
	case errors.Is(err, providerconn.ErrForbidden):
		status, message = 401, "Sign in again with your administrator passkey."
	case errors.Is(err, providerconn.ErrDisclosure):
		status, message = 400, "Accept the current data-sharing notice before saving a credential."
	case errors.Is(err, providerconn.ErrInvalid):
		status, message = 400, "Use a supported provider and a valid API key."
	case errors.Is(err, providerconn.ErrConnectState):
		status, message = 400, "This connection attempt is no longer valid. Start again from Settings."
	}
	if errors.Is(err, providerconn.ErrOutcomeUnknown) {
		message = "Connection outcome unknown. OpenRouter may have issued a key that was not saved here. Inspect your keys at OpenRouter and revoke any unused key from this attempt before trying again."
	}
	http.Error(w, message, status)
}

func (c *Console) renderProviderSettings(w http.ResponseWriter, a providerconn.Actor) {
	type item struct {
		ID     providerconn.Provider
		Label  string
		Status providerconn.Status
		Test   *OpenRouterTestConfig
	}
	data := struct {
		Items         []item
		Disclosure    string
		Offline       bool
		ModelSettings bool
	}{Disclosure: providerconn.DisclosureVersion, Offline: c.config.LocalTest, ModelSettings: c.modelHandler != nil}
	if c.providers != nil {
		for _, p := range []item{{ID: providerconn.OpenAI, Label: "OpenAI"}, {ID: providerconn.OpenRouter, Label: "OpenRouter"}} {
			var err error
			p.Status, err = c.providers.Status(a, p.ID)
			if err != nil {
				providerError(w, err)
				return
			}
			c.mu.Lock()
			if probe := c.openRouterTest; p.ID == providerconn.OpenRouter && p.Status.Connected && probe != nil &&
				p.Status.Generation == probe.generation && !probe.spent && c.now().Before(probe.until) {
				p.Test = &OpenRouterTestConfig{Model: probe.route.Model, Provider: probe.route.Upstream}
			}
			c.mu.Unlock()
			data.Items = append(data.Items, p)
		}
	}
	renderPage(w, "providers.html", data)
}

func renderPage(w http.ResponseWriter, name string, data any) {
	t, err := template.ParseFS(assets, "pages/"+name)
	var b bytes.Buffer
	if err != nil || t.Execute(&b, data) != nil {
		reject(w, 500)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	_, _ = b.WriteTo(w)
}

// Synthetic mode is offline even if somebody manually POSTs a callback code.
type offlineProviderExchange struct{}

func (offlineProviderExchange) RoundTrip(*http.Request) (*http.Response, error) {
	return nil, errors.New("provider exchanges are disabled in local test mode")
}
