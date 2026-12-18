// Package providerconn owns server-side credential connections for one firm.
// A connection is not model approval, workflow authorization, or proof that a key works.
package providerconn

import (
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"net/http"
	"net/url"
	"slices"
	"strings"
	"sync"
	"time"
)

type Provider string

const (
	OpenAI            Provider = "openai"
	OpenRouter        Provider = "openrouter"
	DisclosureVersion          = "provider-data-sharing-v1"
)

// A reviewed historical notice may describe a stored fact, but only the
// current notice authorizes a new acknowledgment or use of a credential.
type disclosurePolicy struct {
	current    string
	historical []string
}

func (p disclosurePolicy) known(id string) bool {
	return id != "" && (id == p.current || slices.Contains(p.historical, id))
}

// Actor is populated by the authenticated admin adapter, never by request input.
// Session is an opaque per-session identity; it is neither persisted nor audited.
type Actor struct{ Firm, Admin, Session string }

type Config struct {
	Dir, KeyFile string // absolute paths controlled by the deployment operator
	Firm, Origin string // canonical deployment firm and HTTPS origin, not request headers
	Installation string // immutable identifier from the parent admin installation marker
	// Admit must check that the actor is still an authorized admin, then run op
	// synchronously while holding the same authority that gates workflow dispatch
	// and policy changes. Never run op for a denied actor or reenter it.
	Admit func(actor Actor, op func() error) error
	// ExchangeTransport is a trusted in-process test/deny seam, not a provider
	// endpoint setting. Nil uses direct production TLS to the fixed endpoint.
	ExchangeTransport http.RoundTripper
}

type Status struct {
	Provider            Provider `json:"provider"`
	Connected           bool     `json:"connected"`
	Ref                 string   `json:"ref,omitempty"`
	Generation          string   `json:"generation,omitempty"`
	AcknowledgedVersion string   `json:"acknowledged_version,omitempty"`
}

type AuditEvent struct {
	At                  time.Time
	Admin               string
	Action              string
	Provider            Provider
	Ref                 string
	AcknowledgedVersion string `json:",omitempty"`
}

var (
	ErrInvalid     = errors.New("invalid provider connection request")
	ErrDisclosure  = errors.New("current provider data-sharing acknowledgment required")
	ErrForbidden   = errors.New("provider connection requires an authorized firm admin session")
	ErrUnavailable = errors.New("provider connection unavailable")
)

type record struct {
	Status
	Key string
}

// SyntheticRun records only the result of a stub-backed workflow execution.
type SyntheticRun struct {
	At        time.Time `json:"at"`
	Provider  Provider  `json:"provider"`
	Succeeded bool      `json:"succeeded"`
}

type snapshot struct {
	Version       int
	Connections   map[Provider]record
	Audit         []AuditEvent
	SyntheticRuns []SyntheticRun `json:"synthetic_runs,omitempty"`
}

type Store struct {
	cfg               Config
	mu                sync.Mutex
	disk              *diskStore
	installation      string // independent provider installation ID
	cipher            cipher.AEAD
	data              snapshot
	disclosure        disclosurePolicy
	now               func() time.Time
	pending           map[Actor]connectAttempt
	exchangeTransport http.RoundTripper // private TLS test seam; nil uses the fixed production transport
}

func newStore(cfg Config, disk *diskStore, box cipher.AEAD) *Store {
	return &Store{cfg: cfg, disk: disk, cipher: box, data: snapshot{Version: snapshotVersion, Connections: map[Provider]record{}}, now: time.Now, exchangeTransport: cfg.ExchangeTransport}
}

func validOrigin(raw string) bool {
	u, err := url.Parse(raw)
	return err == nil && u.Scheme == "https" && u.Hostname() != "" && raw == "https://"+u.Host && u.User == nil
}

// Status is for the admin settings adapter. It does not disclose a credential.
func (s *Store) Status(a Actor, p Provider) (Status, error) {
	var result Status
	err := s.withAdmin(a, func() error {
		if endpoint(p) == "" {
			return ErrInvalid
		}
		result = s.safeStatus(p, s.data.Connections[p])
		return nil
	})
	return result, err
}

func (s *Store) safeStatus(p Provider, r record) Status {
	if r.Connected {
		v := r.Status
		v.Connected = v.AcknowledgedVersion == s.disclosure.current
		return v
	}
	return Status{Provider: p}
}

// Put saves or rotates a pasted key and atomically records the acknowledgment.
func (s *Store) Put(a Actor, p Provider, key, disclosure string) (Status, error) {
	var result Status
	err := s.withAdmin(a, func() error {
		if disclosure != s.disclosure.current {
			return ErrDisclosure
		}
		if endpoint(p) == "" || !validKey(key) {
			return ErrInvalid
		}
		var err error
		result, err = s.put(a, p, key)
		return err
	})
	return result, err
}

func (s *Store) put(a Actor, p Provider, key string) (Status, error) {
	previous := s.data.Connections[p]
	ref, action := previous.Ref, "rotate"
	if ref == "" {
		ref, action = randomToken(), "connect"
	}
	v := Status{p, true, ref, randomToken(), s.disclosure.current}
	if err := s.change(p, record{v, key}, AuditEvent{s.now().UTC(), a.Admin, action, p, ref, s.disclosure.current}); err != nil {
		return Status{}, err
	}
	return v, nil
}

func (s *Store) Disconnect(a Actor, p Provider) error {
	return s.withAdmin(a, func() error {
		if endpoint(p) == "" {
			return ErrInvalid
		}
		previous := s.data.Connections[p]
		// Keep an internal change token even if already disconnected, so a
		// pending Connect cannot undo the admin's request to disconnect.
		return s.change(p, record{Status: Status{Provider: p, Generation: randomToken()}},
			AuditEvent{s.now().UTC(), a.Admin, "disconnect", p, previous.Ref, ""})
	})
}

// Audit returns the retained safe lifecycle history, in commit order.
func (s *Store) Audit(a Actor) ([]AuditEvent, error) {
	var result []AuditEvent
	err := s.withAdmin(a, func() error {
		result = slices.Clone(s.data.Audit)
		return nil
	})
	return result, err
}

// Activity returns both retained streams to a trusted caller already holding
// activity-read admission. It does not call the legacy admin Admit hook.
func (s *Store) Activity(firm string) ([]AuditEvent, []SyntheticRun, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.disk == nil || firm != s.cfg.Firm {
		return nil, nil, ErrUnavailable
	}
	return slices.Clone(s.data.Audit), slices.Clone(s.data.SyntheticRuns), nil
}

// RecordSyntheticRun is for the service's admitted stub-backed execution path.
// The caller supplies only the bound provider and the completed outcome.
func (s *Store) RecordSyntheticRun(p Provider, succeeded bool) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.disk == nil || endpoint(p) == "" {
		return ErrUnavailable
	}
	next := s.data
	start := max(0, len(next.SyntheticRuns)-auditLimit+1)
	next.SyntheticRuns = append(slices.Clone(next.SyntheticRuns[start:]), SyntheticRun{
		At: s.now().UTC(), Provider: p, Succeeded: succeeded,
	})
	return s.publish(next)
}

// Connections returns connected metadata to a trusted caller already holding
// admission. It does not call Admit and never opens a provider credential.
func (s *Store) Connections(firm string) ([]Status, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.disk == nil || firm != s.cfg.Firm {
		return nil, ErrUnavailable
	}
	var result []Status
	for provider, r := range s.data.Connections {
		if status := s.safeStatus(provider, r); status.Connected {
			result = append(result, status)
		}
	}
	return result, nil
}

// Lookup is the policy's metadata-only projection; it never calls Admit.
func (s *Store) Lookup(firm, ref string) Status {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.lookup(firm, ref).Status
}

// Resolve is for server-side dispatch preparation, under the same admission
// authority as Put and Disconnect. Never give the return values to a browser
// or log the key. There is no fallback to a different generation or endpoint.
func (s *Store) Resolve(firm, ref, generation string) (baseURL, key string, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	r := s.lookup(firm, ref)
	if !r.Connected || generation != r.Generation {
		return "", "", ErrUnavailable
	}
	return endpoint(r.Provider), r.Key, nil
}

func (s *Store) lookup(firm, ref string) record {
	if s.disk == nil || firm != s.cfg.Firm || ref == "" {
		return record{}
	}
	for _, r := range s.data.Connections {
		if r.Ref == ref && r.Connected && r.AcknowledgedVersion == s.disclosure.current {
			return r
		}
	}
	return record{}
}

func (s *Store) withAdmin(a Actor, op func() error) error {
	if a.Firm != s.cfg.Firm || a.Admin == "" || len(a.Admin) > 128 || a.Session == "" || len(a.Session) > 256 {
		return ErrForbidden
	}
	return s.cfg.Admit(a, func() error {
		s.mu.Lock()
		defer s.mu.Unlock()
		if s.disk == nil {
			return ErrUnavailable
		}
		return op()
	})
}

const auditLimit = 1024

func (s *Store) change(p Provider, r record, event AuditEvent) error {
	next := s.data
	next.Connections = make(map[Provider]record, len(s.data.Connections)+1)
	for k, v := range s.data.Connections {
		next.Connections[k] = v
	}
	next.Connections[p] = r
	start := max(0, len(s.data.Audit)-auditLimit+1)
	next.Audit = append(slices.Clone(s.data.Audit[start:]), event)
	return s.publish(next)
}

func (s *Store) publish(next snapshot) error {
	if replaced, err := s.persist(next); err != nil {
		// A failed directory sync after rename leaves disk durability uncertain.
		// Stop serving rather than resolving keys against the older snapshot.
		if replaced {
			_ = s.closeLocked()
		}
		return ErrUnavailable
	}
	s.data = next
	return nil
}

func endpoint(p Provider) string {
	switch p {
	case OpenAI:
		return "https://api.openai.com/v1"
	case OpenRouter:
		return "https://openrouter.ai/api/v1"
	default:
		return ""
	}
}

func validKey(key string) bool {
	return len(key) > 0 && len(key) <= 4096 && strings.IndexFunc(key, func(c rune) bool { return c < '!' || c > '~' }) < 0
}

func randomToken() string {
	var b [32]byte
	rand.Read(b[:])
	return base64.RawURLEncoding.EncodeToString(b[:])
}
