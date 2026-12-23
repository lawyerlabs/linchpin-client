//go:build linux

package adminui

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"os"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/go-webauthn/webauthn/protocol"
	"github.com/go-webauthn/webauthn/webauthn"
	browserassets "github.com/lawyerlabs/linchpin-client/assets"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

const (
	sessionCookie  = "__Host-linchpin-admin"
	ceremonyCookie = "__Host-linchpin-ceremony"
	codeTTL        = 10 * time.Minute
	ceremonyTTL    = 5 * time.Minute
	sessionTTL     = 8 * time.Hour
)

//go:embed public/settings.css pages/*
var assets embed.FS

// Config identifies one firm and one HTTPS hostname, serving as its own RP.
type Config struct {
	Origin, RPID, Firm, StateDir string
	LocalTest                    bool
	ProviderKeyFile              string                // optional absolute path to the dedicated storage key; never the key itself
	AdmissionGate                sync.Locker           // composing process may supply its existing workflow admission gate
	OpenRouterTest               *OpenRouterTestConfig // optional, one operator-authorized synthetic attempt
}

type Console struct {
	mu                   sync.Mutex
	config               Config
	host                 string
	disk                 state
	marker               installation
	lock                 *os.File
	providers            *providerconn.Store
	openRouterTest       *openRouterTest
	modelHandler         http.Handler // only configured by the synthetic runtime
	workflowHandler      http.Handler // only configured by the synthetic runtime
	unavailable          bool
	operatorWindowClosed bool
	recovery             *recoveryWindow
	wa                   *webauthn.WebAuthn
	now                  func() time.Time
	pending              map[[32]byte]ceremony
	sessions             map[[32]byte]adminSession
	invites              map[string]invitation
	// Global, fixed-size limits apply before verification; no trusted proxy headers.
	attempts map[string]*attemptWindow
}

type ceremony struct {
	purpose              string
	data                 *webauthn.SessionData
	session              [32]byte // exact issuer session for re-verification
	issuer, invitationID string   // reservation for invite enrollment
	recoveryID           string   // audit correlation for operator recovery
}

type adminSession struct {
	until time.Time
	user  []byte
}

const (
	perClientLimit = 8
	globalLimit    = 60
)

type attemptWindow struct {
	until   time.Time
	count   int
	clients map[netip.Addr]int
}
type admin struct {
	id         []byte
	credential *webauthn.Credential
}

func (a admin) WebAuthnID() []byte { return a.id }
func (a admin) WebAuthnName() string {
	return "firm-admin-" + base64.RawURLEncoding.EncodeToString(a.id)
}
func (a admin) WebAuthnDisplayName() string { return "Firm administrator" }
func (a admin) WebAuthnCredentials() []webauthn.Credential {
	if a.credential == nil {
		return nil
	}
	return []webauthn.Credential{*a.credential}
}

var hostname = regexp.MustCompile(`^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$`)

func validateOrigin(cfg Config) (string, error) {
	u, err := url.Parse(cfg.Origin)
	if err != nil || u.Scheme != "https" || cfg.Origin != "https://"+u.Host || u.Hostname() != cfg.RPID ||
		len(cfg.RPID) > 253 || !hostname.MatchString(cfg.RPID) || net.ParseIP(cfg.RPID) != nil || strings.TrimSpace(cfg.Firm) == "" {
		return "", errors.New("require canonical HTTPS origin, matching DNS hostname as RP ID, and a firm identifier")
	}
	if cfg.LocalTest {
		port, err := strconv.Atoi(u.Port())
		if !strings.HasSuffix(cfg.RPID, ".test") || err != nil || port < 1024 || port > 65535 || u.Port() != strconv.Itoa(port) {
			return "", errors.New("local testing requires a .test hostname and explicit HTTPS port 1024–65535")
		}
	} else if u.Host != cfg.RPID || strings.HasSuffix(cfg.RPID, ".test") || strings.HasSuffix(cfg.RPID, ".localhost") || strings.HasSuffix(cfg.RPID, ".local") {
		return "", errors.New("public mode requires a dedicated publicly qualified DNS hostname on default HTTPS port 443")
	}
	return u.Host, nil
}

func Open(cfg Config) (*Console, error) {
	host, err := validateOrigin(cfg)
	if err != nil {
		return nil, err
	}
	probe, err := newOpenRouterTest(cfg)
	if err != nil {
		return nil, err
	}
	timeout := webauthn.TimeoutConfig{Enforce: true, Timeout: ceremonyTTL, TimeoutUVD: ceremonyTTL}
	wa, err := webauthn.New(&webauthn.Config{
		RPID: cfg.RPID, RPDisplayName: "Linchpin AI", RPOrigins: []string{cfg.Origin},
		AttestationPreference:  protocol.PreferNoAttestation,
		AuthenticatorSelection: protocol.AuthenticatorSelection{ResidentKey: protocol.ResidentKeyRequirementRequired, RequireResidentKey: protocol.ResidentKeyRequired(), UserVerification: protocol.VerificationRequired},
		Timeouts:               webauthn.TimeoutsConfig{Login: timeout, Registration: timeout},
	})
	if err != nil {
		return nil, err
	}
	s, marker, lock, err := openStore(cfg)
	if err != nil {
		return nil, err
	}
	c := &Console{config: cfg, host: host, disk: s, marker: marker, lock: lock, wa: wa, now: time.Now, openRouterTest: probe, pending: make(map[[32]byte]ceremony), sessions: make(map[[32]byte]adminSession), invites: make(map[string]invitation), attempts: make(map[string]*attemptWindow)}
	if cfg.ProviderKeyFile != "" {
		p := providerconn.Config{Dir: cfg.StateDir, KeyFile: cfg.ProviderKeyFile, Firm: cfg.Firm, Origin: cfg.Origin, Installation: marker.ID, Admit: c.admitProvider}
		if cfg.LocalTest {
			p.ExchangeTransport = offlineProviderExchange{}
		}
		c.providers, err = providerconn.Open(p)
		if err != nil {
			_ = c.Close()
			return nil, err
		}
	}
	if probe != nil {
		status, err := c.openRouterConnection(cfg.Firm)
		if err != nil {
			_ = c.Close()
			return nil, errors.New("arming an OpenRouter test requires an existing stored OpenRouter credential")
		}
		probe.generation = status.Generation
	}
	return c, nil
}

// lockAdmission is the write-side lock order for console availability and
// provider state. Dispatch already owns the gate and takes only Console.mu.
func (c *Console) lockAdmission() func() {
	gate := c.config.AdmissionGate
	if gate != nil {
		gate.Lock()
	}
	c.mu.Lock()
	return func() {
		c.mu.Unlock()
		if gate != nil {
			gate.Unlock()
		}
	}
}

func (c *Console) Close() error {
	unlock := c.lockAdmission()
	defer unlock()
	if c.lock == nil {
		return nil
	}
	var err error
	if c.providers != nil {
		err = c.providers.Close()
	}
	err = errors.Join(err, c.lock.Close())
	c.lock = nil
	c.unavailable = true
	return err
}

func digest(s string) [32]byte { return sha256.Sum256([]byte(s)) }
func token() string            { return base64.RawURLEncoding.EncodeToString(randomID()) }
func randomID() []byte         { var b [32]byte; rand.Read(b[:]); return b[:] }

// IssueCode is called only by the offline operator command. It replaces any previous code.
func (c *Console) IssueCode() (string, error) {
	unlock := c.lockAdmission()
	defer unlock()
	if c.unavailable || c.disk.Credential != nil {
		return "", errors.New("admin setup is unavailable or already complete")
	}
	code := token()
	next := c.marker
	next.Code = digest(code)
	next.CodeUntil = c.now().Add(codeTTL)
	if err := c.saveMarker(next); err != nil {
		return "", err
	}
	clear(c.pending)
	return code, nil
}

// save and saveMarker run only under lockAdmission: write failure closes
// admissions as well as the admin API.
func (c *Console) save(next state) error {
	if err := writeState(c.config.StateDir, next); err != nil {
		c.unavailable = true
		return err
	}
	c.disk = next
	return nil
}

func (c *Console) saveMarker(next installation) error {
	if err := writeRecord(c.config.StateDir, markerFile, next); err != nil {
		c.unavailable = true
		return err
	}
	c.marker = next
	return nil
}

func (c *Console) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	// Same-origin form navigation must retain Origin for logout CSRF checks.
	w.Header().Set("Referrer-Policy", "same-origin")
	peer, peerErr := netip.ParseAddrPort(r.RemoteAddr)
	if r.TLS == nil || r.TLS.ServerName != c.config.RPID || r.Host != c.host || peerErr != nil || (c.config.LocalTest && !peer.Addr().Unmap().IsLoopback()) {
		reject(w, http.StatusMisdirectedRequest)
		return
	}
	w.Header().Set("Strict-Transport-Security", "max-age=31536000")
	c.mu.Lock()
	c.operatorWindowClosed = true
	if r.URL.Path == modelSettingsPath && c.modelHandler != nil {
		unavailable := c.unavailable
		c.mu.Unlock()
		if unavailable {
			reject(w, http.StatusServiceUnavailable)
			return
		}
		c.modelHandler.ServeHTTP(w, r)
		return
	}
	if strings.HasPrefix(r.URL.Path, "/v1/workflows/") && c.workflowHandler != nil {
		c.mu.Unlock()
		c.workflowHandler.ServeHTTP(w, r)
		return
	}
	if isProviderRoute(r.URL.Path) {
		c.mu.Unlock()
		c.serveProvider(w, r, peer.Addr())
		return
	}
	unlock := c.mu.Unlock
	defer func() { unlock() }()
	if c.unavailable {
		reject(w, 503)
		return
	}
	if r.Method == http.MethodGet {
		switch r.URL.Path {
		case "/":
			asset(w, "pages/signin.html", "text/html; charset=utf-8")
		case "/setup":
			if c.disk.Credential != nil {
				reject(w, 404)
				return
			}
			asset(w, "pages/setup.html", "text/html; charset=utf-8")
		case "/recover":
			if c.recovery == nil || !c.now().Before(c.recovery.until) {
				reject(w, 404)
				return
			}
			asset(w, "pages/recover.html", "text/html; charset=utf-8")
		case "/join":
			if c.disk.Credential == nil {
				reject(w, 404)
				return
			}
			asset(w, "pages/join.html", "text/html; charset=utf-8")
		case "/settings":
			if !c.authorized(r) {
				reject(w, 401)
				return
			}
			renderPage(w, "settings.html", struct{ ModelSettings bool }{c.modelHandler != nil})
		case "/settings.css":
			css, err := assets.ReadFile("public/settings.css")
			if err != nil {
				reject(w, 500)
				return
			}
			w.Header().Set("Content-Type", "text/css; charset=utf-8")
			_, _ = io.WriteString(w, browserassets.BrowserTokens)
			_, _ = w.Write(css)
		case "/passkeys.js":
			asset(w, "pages/passkeys.js", "text/javascript; charset=utf-8")
		default:
			reject(w, 404)
		}
		return
	}
	if r.Method != http.MethodPost {
		reject(w, 405)
		return
	}
	if !c.sameOrigin(r) {
		reject(w, 403)
		return
	}
	if r.URL.Path == "/auth/logout" {
		if !c.authorized(r) {
			reject(w, 401)
			return
		}
		delete(c.sessions, cookieID(r, sessionCookie))
		setCookie(w, sessionCookie, "", -1)
		http.Redirect(w, r, "/", http.StatusSeeOther)
		return
	}
	if r.URL.Path == "/auth/invite/cancel" {
		c.cancelInvite(w, r)
		return
	}
	purpose, step, found := strings.Cut(strings.TrimPrefix(r.URL.Path, "/auth/"), "/")
	if !strings.HasPrefix(r.URL.Path, "/auth/") || !found || (step != "begin" && step != "finish") {
		reject(w, 404)
		return
	}
	switch purpose {
	case "setup", "login", "invite", "recover":
	case "invite-issue":
		if !c.authorized(r) {
			reject(w, 401)
			return
		}
	default:
		reject(w, 404)
		return
	}
	if !c.allow(purpose+step, peer.Addr()) {
		reject(w, 429)
		return
	}
	if r.Header.Get("Content-Type") != "application/json" {
		reject(w, 415)
		return
	}
	// Neither lock covers request I/O. A ceremony may persist admin state;
	// acquire the gate before the console for any resulting failure transition.
	unlock()
	unlock = func() {}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 64<<10))
	if err != nil {
		reject(w, 400)
		return
	}
	if step == "finish" || purpose == "setup" {
		unlock = c.lockAdmission()
	} else {
		c.mu.Lock()
		unlock = c.mu.Unlock
	}
	if c.unavailable {
		reject(w, 503)
		return
	}
	if step == "begin" {
		c.begin(w, r, purpose, body)
		return
	}
	c.finish(w, r, purpose, body)
}

func (c *Console) sameOrigin(r *http.Request) bool {
	origins := r.Header.Values("Origin")
	return len(origins) == 1 && origins[0] == c.config.Origin
}

func reject(w http.ResponseWriter, code int) { http.Error(w, http.StatusText(code), code) }
func asset(w http.ResponseWriter, path, mime string) {
	b, err := assets.ReadFile(path)
	if err != nil {
		reject(w, 500)
		return
	}
	w.Header().Set("Content-Type", mime)
	_, _ = w.Write(b)
}

func (c *Console) allow(key string, addr netip.Addr) bool {
	addr = addr.Unmap().WithZone("")
	if addr.Is6() {
		addr = netip.PrefixFrom(addr, 64).Masked().Addr()
	}
	now := c.now()
	current := c.attempts[key]
	if current == nil || !now.Before(current.until) {
		current = &attemptWindow{until: now.Add(time.Minute), clients: make(map[netip.Addr]int)}
		c.attempts[key] = current
	}
	// Charge the global budget only for attempts that clear the client limit.
	if current.count >= globalLimit || current.clients[addr] >= perClientLimit {
		return false
	}
	current.count++
	current.clients[addr]++
	return true
}

func cookieID(r *http.Request, name string) [32]byte {
	if ck, err := r.Cookie(name); err == nil {
		return digest(ck.Value)
	}
	return [32]byte{}
}
func setCookie(w http.ResponseWriter, name, value string, age time.Duration) {
	maxAge := int(age / time.Second)
	if age < 0 {
		maxAge = -1
	}
	http.SetCookie(w, &http.Cookie{Name: name, Value: value, Path: "/", Secure: true, HttpOnly: true, SameSite: http.SameSiteStrictMode, MaxAge: maxAge})
}
func (c *Console) authorized(r *http.Request) bool {
	_, ok := c.session(r)
	return ok
}

func (c *Console) session(r *http.Request) (adminSession, bool) {
	s := c.sessions[cookieID(r, sessionCookie)]
	return s, c.now().Before(s.until)
}

func (c *Console) begin(w http.ResponseWriter, r *http.Request, purpose string, body []byte) {
	var options any
	var session *webauthn.SessionData
	var err error
	pending := ceremony{purpose: purpose}
	switch purpose {
	case "invite", "invite-issue":
		c.beginInvite(w, r, pending, body)
		return
	case "recover":
		c.beginRecovery(w, r, pending, body)
		return
	case "setup":
		var input struct{ Code string }
		dErr := json.Unmarshal(body, &input)
		hash := digest(input.Code)
		if dErr != nil || c.disk.Credential != nil || !c.now().Before(c.marker.CodeUntil) || subtle.ConstantTimeCompare(hash[:], c.marker.Code[:]) != 1 {
			reject(w, 401)
			return
		}
		options, session, err = c.wa.BeginRegistration(admin{id: randomID()})
		if err == nil {
			next := c.marker
			next.Code = [32]byte{}
			next.CodeUntil = time.Time{}
			if err = c.saveMarker(next); err == nil {
				log.Print("admin bootstrap code redeemed")
			}
		}
	case "login":
		if c.disk.Credential == nil {
			reject(w, 401)
			return
		}
		options, session, err = c.wa.BeginDiscoverableLogin(webauthn.WithUserVerification(protocol.VerificationRequired))
	}
	if err != nil {
		reject(w, 500)
		return
	}
	pending.data = session
	c.startCeremony(w, r, pending, options)
}

func (c *Console) startCeremony(w http.ResponseWriter, r *http.Request, pending ceremony, options any) {
	for k, v := range c.pending {
		if !c.now().Before(v.data.Expires) {
			delete(c.pending, k)
		}
	}
	delete(c.pending, cookieID(r, ceremonyCookie))
	ticket := token()
	c.pending[digest(ticket)] = pending
	setCookie(w, ceremonyCookie, ticket, ceremonyTTL)
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(options)
}

func (c *Console) finish(w http.ResponseWriter, r *http.Request, purpose string, body []byte) {
	id := cookieID(r, ceremonyCookie)
	pending, ok := c.pending[id]
	if !ok || pending.purpose != purpose {
		reject(w, 401)
		return
	}
	if purpose == "invite-issue" && (!c.authorized(r) || pending.session != cookieID(r, sessionCookie)) {
		reject(w, 401)
		return
	}
	delete(c.pending, id)
	setCookie(w, ceremonyCookie, "", -1)
	if !c.now().Before(pending.data.Expires) {
		reject(w, 401)
		return
	}
	if purpose == "invite" || purpose == "invite-issue" {
		c.finishInvite(w, r, pending, body)
		return
	}
	if purpose == "recover" {
		c.finishRecovery(w, pending, body)
		return
	}
	next := c.disk
	if purpose == "setup" {
		if next.Credential != nil {
			reject(w, 401)
			return
		}
		parsed, err := protocol.ParseCredentialCreationResponseBytes(body)
		if err != nil || parsed.Response.CollectedClientData.CrossOrigin {
			reject(w, 401)
			return
		}
		cred, err := c.wa.CreateCredential(admin{id: pending.data.UserID}, *pending.data, parsed)
		if err != nil {
			reject(w, 401)
			return
		}
		next.User = pending.data.UserID
		next.Credential = cred
		// Advance the independent marker before committing the credential. A crash between
		// writes fails closed instead of permitting first-admin enrollment again.
		if err := c.saveMarker(installation{ID: next.Installation, Enrolled: true}); err != nil {
			reject(w, 500)
			return
		}
		if c.save(next) != nil {
			reject(w, 500)
			return
		}
		log.Print("first firm admin enrolled")
	} else {
		if next.Credential == nil {
			reject(w, 401)
			return
		}
		parsed, err := protocol.ParseCredentialRequestResponseBytes(body)
		if err != nil || parsed.Response.CollectedClientData.CrossOrigin {
			reject(w, 401)
			return
		}
		lookup := func(rawID, handle []byte) (webauthn.User, error) {
			_, owner := next.owner(handle)
			if owner.credential == nil || !bytes.Equal(rawID, owner.credential.ID) {
				return nil, errors.New("unknown passkey")
			}
			return owner, nil
		}
		owner, cred, err := c.wa.ValidatePasskeyLogin(lookup, *pending.data, parsed)
		if err != nil || cred.Authenticator.CloneWarning {
			reject(w, 401)
			return
		}
		if c.saveCredential(owner.WebAuthnID(), cred) != nil {
			reject(w, 500)
			return
		}
		now := c.now()
		for k, session := range c.sessions {
			if !now.Before(session.until) {
				delete(c.sessions, k)
			}
		}
		delete(c.sessions, cookieID(r, sessionCookie))
		if len(c.sessions) >= 64 {
			reject(w, 429)
			return
		}
		value := token()
		c.sessions[digest(value)] = adminSession{until: now.Add(sessionTTL), user: owner.WebAuthnID()}
		setCookie(w, sessionCookie, value, sessionTTL)
	}
	w.WriteHeader(http.StatusNoContent)
}
