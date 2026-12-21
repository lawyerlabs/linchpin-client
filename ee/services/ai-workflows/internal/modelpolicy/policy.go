// Package modelpolicy decides which firm-approved model a product surface may
// use for a named workflow (#53, ADR 0004).
//
// Access is denied by default. A firm admin approves a model in the catalog,
// grants it to each surface, and assigns one granted model to each workflow.
// Callers of mutation methods must enforce firm-admin authorization first.
// Callers of Describe and Authorize must authenticate the app, derive its firm
// and surface, and check its workflow permission first. Provider connections
// are opaque references; credentials never enter this package.
//
// Execution requires the revision from the current descriptor. Any change to
// the model, grant, assignment, or connection behind a revision makes it
// stale. A denied request never falls back to another model.
package modelpolicy

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"strconv"
	"strings"
	"sync"
)

type (
	ConnectionRef string // opaque handle to a provider connection owned by #52
	ModelID       string // firm catalog identifier, not the provider's model name
	Surface       string // product surface, such as "docs" or "sign"
	Workflow      string
)

// Workflows that can be assigned in this slice. Each is a fixed
// identifier with its own approve, grant and assignment; there is no
// generic provider-selection abstraction.
const (
	RewriteSelection  Workflow = "rewrite-selection"
	AnswerFromSources Workflow = "answer-from-sources"
)

// StaffAssistant is the product surface for the staff assistant.
const StaffAssistant Surface = "staff-assistant"

// assignable reports whether a workflow may be assigned at all.
func assignable(w Workflow) bool {
	switch w {
	case RewriteSelection, AnswerFromSources:
		return true
	}
	return false
}

var (
	ErrInvalid      = errors.New("modelpolicy: invalid policy change")
	ErrForbidden    = errors.New("modelpolicy: caller is not bound to this firm")
	ErrNotApproved  = errors.New("modelpolicy: model is not in the firm catalog")
	ErrNotGranted   = errors.New("modelpolicy: model is not granted to this surface")
	ErrNotAssigned  = errors.New("modelpolicy: workflow has no assigned model for this surface")
	ErrDisconnected = errors.New("modelpolicy: provider connection is not available")
	ErrStalePolicy  = errors.New("modelpolicy: policy revision is stale")
)

// ConnectionStatus reports a connection without exposing its credential.
// A connected status must have a nonempty generation. Never reuse a
// generation for a reference after rotation, replacement or reconnection.
type ConnectionStatus struct {
	Connected  bool
	Generation string
}

// Connections is the read-only view of provider connections the policy needs.
// Status is a local metadata lookup, not a provider call. It reports unknown
// or wrong-firm references as disconnected and must not call back into Policy.
type Connections interface {
	Status(firm string, ref ConnectionRef) ConnectionStatus
}

// CatalogEntry is one approved connection, model, and routing configuration.
type CatalogEntry struct {
	ID            ModelID
	Connection    ConnectionRef
	Model         string // provider model name
	Route         string // explicit single route ID; never a default or list
	ProviderLabel string // shown to users before they invoke an action
}

// Caller is an authenticated firm and product surface.
type Caller struct {
	Firm    string
	Surface Surface
}

// Descriptor is safe to return to an authenticated client.
type Descriptor struct {
	Workflow      Workflow `json:"workflow"`
	ProviderLabel string   `json:"provider_label"`
	Revision      string   `json:"policy_revision"`
}

// Execution is the server-side route authorized at the time of the check, not
// a reusable grant. Before dispatch, the executor must resolve credentials for
// the authorized firm, reference and exact generation; it must not retry with
// a different connection, generation, model or route.
type Execution struct {
	ModelID              ModelID
	Connection           ConnectionRef
	ConnectionGeneration string
	Model                string
	Route                string
}

type approved struct {
	entry   CatalogEntry
	version uint64
}

type pinned struct {
	model   ModelID
	version uint64
}

type slot struct {
	surface  Surface
	workflow Workflow
}

// Policy holds one firm's model policy in memory. It is safe for concurrent use.
type Policy struct {
	firm  string
	conns Connections
	epoch string

	mu       sync.RWMutex
	seq      uint64
	catalog  map[ModelID]approved
	grants   map[Surface]map[ModelID]uint64
	assigned map[slot]pinned
}

func New(firm string, conns Connections) (*Policy, error) {
	// Sequence numbers restart when an in-memory policy is rebuilt. Use a
	// fresh epoch so replaying the same edits cannot revive a stale revision.
	var epoch [16]byte
	if _, err := rand.Read(epoch[:]); err != nil {
		return nil, errors.New("modelpolicy: cannot initialize policy revision")
	}
	return &Policy{
		firm:     firm,
		conns:    conns,
		epoch:    string(epoch[:]),
		catalog:  map[ModelID]approved{},
		grants:   map[Surface]map[ModelID]uint64{},
		assigned: map[slot]pinned{},
	}, nil
}

// Approve adds an entry to the firm catalog. It grants no surface. An existing
// entry cannot be replaced in place; revoke it first.
func (p *Policy) Approve(e CatalogEntry) error {
	if e.ID == "" || e.Connection == "" || strings.TrimSpace(e.Model) == "" || e.ProviderLabel == "" || !ExplicitRoute(e.Route) {
		return ErrInvalid
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if _, ok := p.catalog[e.ID]; ok {
		return ErrInvalid
	}
	p.catalog[e.ID] = approved{e, p.next()}
	return nil
}

// ExplicitRoute reports whether a route names one explicit binding rather than
// a list, routing expression, or a request to let the adapter choose a default.
func ExplicitRoute(route string) bool {
	switch strings.ToLower(route) {
	case "", "auto", "default", "fallback":
		return false
	}
	for i, c := range route {
		if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			(i > 0 && (c == '.' || c == '_' || c == '-')) {
			continue
		}
		return false
	}
	return true
}

// Revoke removes a model from the catalog with every grant and assignment
// that uses it, so re-approval restores no access by itself.
func (p *Policy) Revoke(id ModelID) {
	p.mu.Lock()
	defer p.mu.Unlock()
	delete(p.catalog, id)
	for s := range p.grants {
		p.ungrant(s, id)
	}
}

// Grant allows an approved model on a surface.
func (p *Policy) Grant(s Surface, id ModelID) error {
	if s == "" {
		return ErrInvalid
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if _, ok := p.catalog[id]; !ok {
		return ErrNotApproved
	}
	if _, ok := p.grants[s][id]; ok {
		return nil
	}
	if p.grants[s] == nil {
		p.grants[s] = map[ModelID]uint64{}
	}
	p.grants[s][id] = p.next()
	return nil
}

// Ungrant removes a model from a surface along with assignments that use it.
func (p *Policy) Ungrant(s Surface, id ModelID) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.ungrant(s, id)
}

func (p *Policy) ungrant(s Surface, id ModelID) {
	delete(p.grants[s], id)
	for k, a := range p.assigned {
		if k.surface == s && a.model == id {
			delete(p.assigned, k)
		}
	}
}

// Assign sets the model a surface uses for a workflow. The model must be
// approved and granted to that surface.
func (p *Policy) Assign(s Surface, w Workflow, id ModelID) error {
	if s == "" || !assignable(w) {
		return ErrInvalid
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	if _, ok := p.catalog[id]; !ok {
		return ErrNotApproved
	}
	if _, ok := p.grants[s][id]; !ok {
		return ErrNotGranted
	}
	k := slot{s, w}
	if cur, ok := p.assigned[k]; ok && cur.model == id {
		return nil
	}
	p.assigned[k] = pinned{id, p.next()}
	return nil
}

// Unassign leaves the workflow without a model on that surface.
func (p *Policy) Unassign(s Surface, w Workflow) {
	p.mu.Lock()
	defer p.mu.Unlock()
	delete(p.assigned, slot{s, w})
}

// Describe returns the disclosure a client shows before invoking the workflow.
func (p *Policy) Describe(c Caller, w Workflow) (Descriptor, error) {
	d, _, err := p.current(c, w)
	return d, err
}

// Authorize returns the assigned route only if revision matches current policy.
func (p *Policy) Authorize(c Caller, w Workflow, revision string) (Execution, error) {
	d, ex, err := p.current(c, w)
	if err != nil {
		return Execution{}, err
	}
	if revision != d.Revision {
		return Execution{}, ErrStalePolicy
	}
	return ex, nil
}

func (p *Policy) current(c Caller, w Workflow) (Descriptor, Execution, error) {
	if p.firm == "" || c.Firm != p.firm {
		return Descriptor{}, Execution{}, ErrForbidden
	}
	p.mu.RLock()
	defer p.mu.RUnlock()
	a, ok := p.assigned[slot{c.Surface, w}]
	if !ok {
		return Descriptor{}, Execution{}, ErrNotAssigned
	}
	m, ok := p.catalog[a.model]
	if !ok {
		return Descriptor{}, Execution{}, ErrNotApproved
	}
	g, ok := p.grants[c.Surface][a.model]
	if !ok {
		return Descriptor{}, Execution{}, ErrNotGranted
	}
	if p.conns == nil {
		return Descriptor{}, Execution{}, ErrDisconnected
	}
	e := m.entry
	conn := p.conns.Status(p.firm, e.Connection)
	if !conn.Connected || conn.Generation == "" {
		return Descriptor{}, Execution{}, ErrDisconnected
	}
	rev := revisionOf(p.epoch, p.firm, string(c.Surface), string(w), string(e.ID), string(e.Connection),
		e.Model, e.Route, e.ProviderLabel, conn.Generation,
		strconv.FormatUint(m.version, 10), strconv.FormatUint(g, 10), strconv.FormatUint(a.version, 10))
	d := Descriptor{Workflow: w, ProviderLabel: e.ProviderLabel, Revision: rev}
	return d, Execution{ModelID: e.ID, Connection: e.Connection, ConnectionGeneration: conn.Generation, Model: e.Model, Route: e.Route}, nil
}

func (p *Policy) next() uint64 {
	p.seq++
	return p.seq
}

// revisionOf hashes length-prefixed parts so the revision reveals nothing.
func revisionOf(parts ...string) string {
	h := sha256.New()
	var n [8]byte
	for _, s := range parts {
		binary.BigEndian.PutUint64(n[:], uint64(len(s)))
		h.Write(n[:])
		h.Write([]byte(s))
	}
	return "mp1-" + hex.EncodeToString(h.Sum(nil)[:16])
}
