//go:build linux

package adminui

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"slices"
	"strings"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/modeladmin"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

const (
	SharedActivityPath  = "/v1/admin/ai/activity"
	SharedProvidersPath = "/v1/admin/ai/providers"
	SharedModelsPath    = "/v1/admin/ai/models"
)

type AIRead uint8

const (
	ReadAIActivity AIRead = iota + 1
	ReadAIProviders
	ReadAIModels
)

var (
	ErrAIUnauthenticated = errors.New("AI administration authentication required")
	ErrAIDenied          = errors.New("AI administration access denied")
)

// AIActor is an opaque, server-derived identity. It is never returned by
// this endpoint, and the session is never written to storage.
type AIActor struct{ Firm, User, Session string }

// AIReadAuthority is supplied by a shared Auth host. AdmitAIRead must
// revalidate active membership, session expiry and revocation, and the
// permission for the requested read. It holds that authority until read returns
// and invokes read exactly once on admission and never on denial. Identify alone
// grants no permission.
type AIReadAuthority interface {
	IdentifyAIActor(context.Context, string) (AIActor, error)
	AdmitAIRead(AIActor, AIRead, func() error) error
}

// AIInstallation identifies existing encrypted provider state. Origin and
// LegacyRPID are storage bindings, not the shared Auth browser configuration.
type AIInstallation struct {
	StateDir, ProviderKeyFile string
	Firm, Origin, LegacyRPID  string
}

// SharedAIReads reads provider status and retained activity. It provides no legacy
// login routes, owns no identity store, and exposes no provider transport.
type SharedAIReads struct {
	*sharedAIReadHandler
	lock *os.File
}

// A handler borrows the store from an installation owner. It cannot close it.
type sharedAIReadHandler struct {
	firm          string
	store         *providerconn.Store
	authority     AIReadAuthority
	withStore     func(func() error) error
	modelSnapshot func(context.Context) (modeladmin.Snapshot, error)
}

// OpenSharedAIReads adapts an existing installation without importing or
// rewriting any state. Only one process may own that installation at a time.
// The host must mount this handler on its private staff surface.
func OpenSharedAIReads(installation AIInstallation, authority AIReadAuthority) (*SharedAIReads, error) {
	if authority == nil || installation.ProviderKeyFile == "" || strings.TrimSpace(installation.Firm) == "" {
		return nil, errors.New("AI reads require an authority and an existing provider installation")
	}
	_, marker, lock, err := openStore(Config{
		StateDir: installation.StateDir, Firm: installation.Firm, Origin: installation.Origin, RPID: installation.LegacyRPID,
	})
	if err != nil {
		return nil, err
	}
	store, err := providerconn.Open(providerconn.Config{
		Dir: installation.StateDir, KeyFile: installation.ProviderKeyFile,
		Firm: installation.Firm, Origin: installation.Origin, Installation: marker.ID,
		// The read-only owner has no legacy admin operations.
		Admit: func(providerconn.Actor, func() error) error { return providerconn.ErrForbidden },
	})
	if err != nil {
		_ = lock.Close()
		return nil, err
	}
	handler := &sharedAIReadHandler{firm: installation.Firm, store: store, authority: authority, withStore: func(read func() error) error { return read() }}
	return &SharedAIReads{sharedAIReadHandler: handler, lock: lock}, nil
}

func (a *SharedAIReads) Close() error {
	if a.lock == nil {
		return nil
	}
	return errors.Join(a.store.Close(), a.lock.Close())
}

// The projection deliberately has no slots for free-form content, connection
// references, identity credentials or guesses about cost.
type activityEvent struct {
	At       time.Time             `json:"at"`
	Action   string                `json:"action"`
	Provider providerconn.Provider `json:"provider"`
}

type syntheticOutcome struct {
	At        time.Time             `json:"at"`
	Provider  providerconn.Provider `json:"provider"`
	Succeeded bool                  `json:"succeeded"`
}

func (a *sharedAIReadHandler) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	if r.URL.Path != SharedActivityPath && r.URL.Path != SharedProvidersPath && r.URL.Path != SharedModelsPath {
		http.NotFound(w, r)
		return
	}
	if r.Method != http.MethodGet {
		w.Header().Set("Allow", http.MethodGet)
		http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
		return
	}
	actor, ok := identifyAIStaff(w, r, a.firm, a.authority.IdentifyAIActor)
	if !ok {
		return
	}
	switch r.URL.Path {
	case SharedProvidersPath:
		a.providers(w, actor)
	case SharedModelsPath:
		a.models(w, r.Context(), actor)
	case SharedActivityPath:
		a.activity(w, actor)
	}
}

func (a *sharedAIReadHandler) activity(w http.ResponseWriter, actor AIActor) {
	var audit []providerconn.AuditEvent
	var runs []providerconn.SyntheticRun
	err := a.admit(actor, ReadAIActivity, func() error {
		var err error
		audit, runs, err = a.store.Activity(actor.Firm)
		return err
	})
	if errors.Is(err, ErrAIDenied) {
		http.Error(w, "access denied", http.StatusForbidden)
		return
	}
	if err != nil {
		http.Error(w, "AI activity unavailable", http.StatusServiceUnavailable)
		return
	}
	events := make([]activityEvent, 0, len(audit))
	for _, event := range audit {
		if !knownActivity(event) {
			http.Error(w, "AI activity unavailable", http.StatusServiceUnavailable)
			return
		}
		events = append(events, activityEvent{At: event.At, Action: event.Action, Provider: event.Provider})
	}
	outcomes := make([]syntheticOutcome, 0, len(runs))
	for _, run := range runs {
		outcomes = append(outcomes, syntheticOutcome{At: run.At, Provider: run.Provider, Succeeded: run.Succeeded})
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		Events        []activityEvent    `json:"events"`
		SyntheticRuns []syntheticOutcome `json:"synthetic_runs,omitempty"`
	}{Events: events, SyntheticRuns: outcomes})
}

// providers publishes the usable connections only. Disclosure and generation
// checks remain in the store and no provider I/O occurs during admission.
func (a *sharedAIReadHandler) providers(w http.ResponseWriter, actor AIActor) {
	providers := make([]providerconn.Provider, 0, 2)
	err := a.admit(actor, ReadAIProviders, func() error {
		connections, err := a.store.Connections(actor.Firm)
		if err != nil {
			return err
		}
		for _, connection := range connections {
			providers = append(providers, connection.Provider)
		}
		return nil
	})
	if errors.Is(err, ErrAIDenied) {
		http.Error(w, "access denied", http.StatusForbidden)
		return
	}
	if err != nil {
		http.Error(w, "AI provider status unavailable", http.StatusServiceUnavailable)
		return
	}
	slices.Sort(providers)
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		Providers []providerconn.Provider `json:"providers"`
	}{Providers: providers})
}

type modelRecord struct {
	ID    string `json:"id"`
	Label string `json:"label"`
	Model string `json:"model"`
}

type modelAssignment struct {
	ModelID             string `json:"model_id"`
	ConnectionAvailable bool   `json:"connection_available"`
}

type modelSurface struct {
	ID         string           `json:"id"`
	Granted    []string         `json:"granted"`
	Assignment *modelAssignment `json:"assignment"`
}

func (a *sharedAIReadHandler) models(w http.ResponseWriter, ctx context.Context, actor AIActor) {
	var snapshot modeladmin.Snapshot
	err := a.admit(actor, ReadAIModels, func() error {
		if a.modelSnapshot == nil {
			return providerconn.ErrUnavailable
		}
		var err error
		snapshot, err = a.modelSnapshot(ctx)
		return err
	})
	if errors.Is(err, ErrAIDenied) {
		http.Error(w, "access denied", http.StatusForbidden)
		return
	}
	if err != nil {
		http.Error(w, "AI model configuration unavailable", http.StatusServiceUnavailable)
		return
	}
	catalog := make([]modelRecord, 0, len(snapshot.Catalog))
	for _, entry := range snapshot.Catalog {
		catalog = append(catalog, modelRecord{ID: entry.ID, Label: entry.Label, Model: entry.Model})
	}
	surfaces := make([]modelSurface, 0, len(snapshot.Surfaces))
	for _, surface := range snapshot.Surfaces {
		row := modelSurface{ID: surface.ID, Granted: append([]string{}, surface.Granted...)}
		if surface.Assigned != "" {
			row.Assignment = &modelAssignment{ModelID: surface.Assigned, ConnectionAvailable: surface.AssignmentAvailable}
		}
		surfaces = append(surfaces, row)
	}
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(struct {
		Synthetic bool           `json:"synthetic"`
		Catalog   []modelRecord  `json:"catalog"`
		Surfaces  []modelSurface `json:"surfaces"`
	}{Synthetic: true, Catalog: catalog, Surfaces: surfaces})
}

func knownActivity(event providerconn.AuditEvent) bool {
	if event.Provider != providerconn.OpenAI && event.Provider != providerconn.OpenRouter {
		return false
	}
	switch event.Action {
	case "connect", "rotate", "disconnect":
		return true
	default:
		return false
	}
}

func (a *sharedAIReadHandler) admit(actor AIActor, operation AIRead, read func() error) error {
	return admitOnce(func(run func() error) error {
		return a.authority.AdmitAIRead(actor, operation, run)
	}, func() error { return a.withStore(read) })
}

func admitOnce(admit func(func() error) error, operation func() error) error {
	result := providerconn.ErrUnavailable
	called := false
	err := admit(func() error {
		if called {
			result = providerconn.ErrUnavailable
			return result
		}
		called = true
		result = operation()
		return result
	})
	if err != nil {
		return err
	}
	return result
}

func identifyAIStaff(w http.ResponseWriter, r *http.Request, firm string, identify func(context.Context, string) (AIActor, error)) (AIActor, bool) {
	token, ok := readBearer(r.Header.Values("Authorization"))
	if !ok {
		w.Header().Set("WWW-Authenticate", "Bearer")
		http.Error(w, "authentication required", http.StatusUnauthorized)
		return AIActor{}, false
	}
	actor, err := identify(r.Context(), token)
	if errors.Is(err, ErrAIUnauthenticated) {
		w.Header().Set("WWW-Authenticate", "Bearer")
		http.Error(w, "authentication required", http.StatusUnauthorized)
		return AIActor{}, false
	}
	if err != nil {
		http.Error(w, "AI administration unavailable", http.StatusServiceUnavailable)
		return AIActor{}, false
	}
	// Match Store.withAdmin limits for staff operations.
	if actor.Firm != firm || actor.User == "" || len(actor.User) > 128 || actor.Session == "" || len(actor.Session) > 256 {
		http.Error(w, "access denied", http.StatusForbidden)
		return AIActor{}, false
	}
	return actor, true
}

func readBearer(headers []string) (string, bool) {
	if len(headers) != 1 {
		return "", false
	}
	scheme, token, ok := strings.Cut(headers[0], " ")
	if !ok || !strings.EqualFold(scheme, "Bearer") || len(token) == 0 || len(token) > 4096 || strings.ContainsAny(token, " \t\r\n,") {
		return "", false
	}
	return token, true
}
