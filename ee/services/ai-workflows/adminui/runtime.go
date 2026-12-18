package adminui

import (
	"context"
	"crypto/sha256"
	"errors"
	"log/slog"
	"net/http"
	"sort"
	"strings"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/modeladmin"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/workflow"
)

const modelSettingsPath = modeladmin.Path

// SyntheticApp grants exactly rewrite-selection for one surface in the configured firm.
type SyntheticApp struct{ Token, Surface string }

// SyntheticRoute identifies an allowed explicit route on a provider. It does not
// configure a provider URL or supply a credential.
type SyntheticRoute struct{ Provider, Model, Route string }

// SyntheticBinding is the trusted stub's key-free snapshot of an admitted route.
type SyntheticBinding struct {
	SyntheticRoute
	Connection, Generation string
}

type SyntheticTestResult = modeladmin.TestResult

const (
	SyntheticAccessVerified     = modeladmin.AccessVerified
	SyntheticCompletionVerified = modeladmin.CompletionVerified
)

// SyntheticOptions supplies trusted in-process stubs. Neither callback gets a
// credential or a provider URL; both run outside admission.
type SyntheticOptions struct {
	Apps    []SyntheticApp
	Routes  []SyntheticRoute
	Rewrite func(context.Context, SyntheticBinding, string) (string, error)
	Test    func(context.Context, SyntheticBinding, string) (SyntheticTestResult, error)
}

// SyntheticRuntime keeps grants and policy in memory; it is not a production
// startup. Its Console owns the real encrypted provider store.
type SyntheticRuntime struct {
	*Console
	gate        *workflow.AdmissionGate
	grants      map[[sha256.Size]byte]workflow.Grant
	modelOps    modeladmin.Operations
	modelPolicy *modelpolicy.Policy
}

// OpenSyntheticRuntime mounts the local integration slice. Ordinary startup
// uses Open and does not enable workflow paths.
func OpenSyntheticRuntime(cfg Config, options SyntheticOptions) (*SyntheticRuntime, error) {
	if !cfg.LocalTest || cfg.ProviderKeyFile == "" || cfg.AdmissionGate != nil {
		return nil, errors.New("synthetic runtime requires local HTTPS, encrypted provider state and its own admission gate")
	}
	gate := new(workflow.AdmissionGate)
	cfg.AdmissionGate = gate
	grants := make(map[[sha256.Size]byte]workflow.Grant, len(options.Apps))
	surfaces := map[modelpolicy.Surface]bool{}
	for _, app := range options.Apps {
		token := sha256.Sum256([]byte(app.Token))
		if strings.TrimSpace(app.Token) == "" || strings.TrimSpace(app.Surface) == "" || grants[token].Surface != "" {
			return nil, modelpolicy.ErrInvalid
		}
		surface := modelpolicy.Surface(app.Surface)
		grants[token] = workflow.Grant{Firm: cfg.Firm, Surface: surface, Workflow: modelpolicy.RewriteSelection}
		surfaces[surface] = true
	}
	allowed := map[SyntheticRoute]bool{}
	for _, route := range options.Routes {
		if (route.Provider != string(providerconn.OpenAI) && route.Provider != string(providerconn.OpenRouter)) || strings.TrimSpace(route.Model) == "" || !modelpolicy.ExplicitRoute(route.Route) {
			return nil, modelpolicy.ErrInvalid
		}
		allowed[route] = true
	}
	c, err := Open(cfg)
	if err != nil {
		return nil, err
	}
	runtime := &SyntheticRuntime{Console: c, gate: gate, grants: grants}
	policy, err := modelpolicy.New(cfg.Firm, consoleConnections{c})
	if err != nil {
		_ = c.Close()
		return nil, err
	}
	// Closures retain the stubs, not the original options and plaintext app tokens.
	rewrite, test := options.Rewrite, options.Test
	c.workflowHandler = workflow.NewPolicyHandler(cfg.Firm, gate, func(_ context.Context, token string) (workflow.Grant, bool) {
		grant, ok := grants[sha256.Sum256([]byte(token))]
		return grant, ok
	}, policy, func(_ context.Context, firm string, ex modelpolicy.Execution) workflow.ResolvedRewrite {
		if rewrite == nil {
			return workflow.ResolvedRewrite{}
		}
		c.mu.Lock()
		defer c.mu.Unlock()
		binding, ok := c.syntheticBindingLocked(allowed, modeladmin.Route{Connection: string(ex.Connection), Model: ex.Model, Route: ex.Route}, ex.ConnectionGeneration)
		if !ok || firm != c.config.Firm {
			return workflow.ResolvedRewrite{}
		}
		return workflow.ResolvedRewrite{Firm: cfg.Firm, Connection: modelpolicy.ConnectionRef(binding.Connection), Generation: binding.Generation, Model: binding.Model, Route: binding.Route, Run: func(ctx context.Context, text string) (string, error) {
			result, err := rewrite(ctx, binding, text)
			if recordErr := c.providers.RecordSyntheticRun(providerconn.Provider(binding.Provider), err == nil && strings.TrimSpace(result) != ""); recordErr != nil {
				slog.Warn("could not persist a synthetic AI workflow outcome")
			}
			return result, err
		}}
	})
	operations := c.modelOperations(policy, surfaces, allowed, test)
	runtime.modelOps = operations
	runtime.modelPolicy = policy
	c.modelHandler = modeladmin.New(c.modelGuard(), operations)
	return runtime, nil
}

// SharedReads borrows this synthetic installation's provider store. The host
// supplies staff read authority and mounts the handler separately from legacy
// login and recipient routes. Invoke it outside the workflow gate and Console.mu.
// The runtime remains the sole store owner. Policy writers must hold the
// workflow gate as well as Console.mu. This lets the borrowed model read
// take Console.mu and snapshot policy without taking the workflow gate.
func (r *SyntheticRuntime) SharedReads(authority AIReadAuthority) (http.Handler, error) {
	if authority == nil {
		return nil, errors.New("AI reads require a staff authority")
	}
	return &sharedAIReadHandler{
		firm: r.config.Firm, store: r.providers, authority: authority, modelSnapshot: r.modelOps.Snapshot,
		withStore: func(read func() error) error {
			// The host authority occupies the outer admission slot.
			// Take the console mutex without reacquiring the workflow gate.
			r.mu.Lock()
			defer r.mu.Unlock()
			if r.unavailable {
				return providerconn.ErrUnavailable
			}
			return read()
		},
	}, nil
}

// RevokeApp removes an ephemeral app grant without modifying the model policy.
func (r *SyntheticRuntime) RevokeApp(token string) {
	r.gate.Lock()
	defer r.gate.Unlock()
	delete(r.grants, sha256.Sum256([]byte(token)))
}

type consoleConnections struct{ c *Console }

func (a consoleConnections) Status(firm string, ref modelpolicy.ConnectionRef) modelpolicy.ConnectionStatus {
	connected, generation := a.c.ProviderConnection(firm, string(ref))
	return modelpolicy.ConnectionStatus{Connected: connected, Generation: generation}
}

type modelSessionKey struct{}

func (c *Console) modelGuard() modeladmin.Guard {
	return modeladmin.Guard{
		Authenticate: func(r *http.Request) (context.Context, bool) {
			c.mu.Lock()
			defer c.mu.Unlock()
			id := cookieID(r, sessionCookie)
			if _, err := c.providerActorLocked(id); err != nil {
				return nil, false
			}
			return context.WithValue(r.Context(), modelSessionKey{}, id), true
		},
		CSRF: func(r *http.Request) bool { return c.sameOrigin(r) },
		Admit: func(ctx context.Context, action func()) error {
			unlock := c.lockAdmission()
			defer unlock()
			if c.unavailable || c.providers == nil {
				return modeladmin.ErrConsoleUnavailable
			}
			id, ok := ctx.Value(modelSessionKey{}).([32]byte)
			if _, err := c.providerActorLocked(id); !ok || err != nil {
				return modeladmin.ErrAdminRequired
			}
			if _, err := c.providers.Connections(c.config.Firm); err != nil {
				return modeladmin.ErrConsoleUnavailable
			}
			action()
			return nil
		},
	}
}

// syntheticBindingLocked requires admission then Console.mu. Resolve verifies
// the real stored credential but stub callbacks receive no key or endpoint.
func (c *Console) syntheticBindingLocked(allowed map[SyntheticRoute]bool, route modeladmin.Route, generation string) (SyntheticBinding, bool) {
	if c.unavailable || c.providers == nil {
		return SyntheticBinding{}, false
	}
	status := c.providers.Lookup(c.config.Firm, route.Connection)
	target := SyntheticRoute{Provider: string(status.Provider), Model: route.Model, Route: route.Route}
	if !status.Connected || (generation != "" && status.Generation != generation) || !allowed[target] {
		return SyntheticBinding{}, false
	}
	_, _, err := c.providers.Resolve(c.config.Firm, status.Ref, status.Generation)
	if err != nil {
		return SyntheticBinding{}, false
	}
	return SyntheticBinding{SyntheticRoute: target, Connection: status.Ref, Generation: status.Generation}, true
}

func (c *Console) modelOperations(policy *modelpolicy.Policy, surfaces map[modelpolicy.Surface]bool, allowed map[SyntheticRoute]bool, test func(context.Context, SyntheticBinding, string) (modeladmin.TestResult, error)) modeladmin.Operations {
	surfaceIDs := make([]modelpolicy.Surface, 0, len(surfaces))
	for surface := range surfaces {
		surfaceIDs = append(surfaceIDs, surface)
	}
	sort.Slice(surfaceIDs, func(i, j int) bool { return surfaceIDs[i] < surfaceIDs[j] })
	surfaceChange := func(op func(modelpolicy.Surface, modelpolicy.ModelID) error) func(context.Context, string, string) error {
		return func(_ context.Context, surface, id string) error {
			if !surfaces[modelpolicy.Surface(surface)] || op(modelpolicy.Surface(surface), modelpolicy.ModelID(id)) != nil {
				return modeladmin.ErrRejected
			}
			return nil
		}
	}
	return modeladmin.Operations{
		Synthetic: true,
		Snapshot: func(context.Context) (modeladmin.Snapshot, error) {
			connections, err := c.providers.Connections(c.config.Firm)
			if err != nil {
				return modeladmin.Snapshot{}, err
			}
			catalog, access := policy.AdminSnapshot(surfaceIDs)
			var view modeladmin.Snapshot
			connected := map[modelpolicy.ConnectionRef]bool{}
			for _, conn := range connections {
				label := "OpenAI"
				if conn.Provider == providerconn.OpenRouter {
					label = "OpenRouter"
				}
				view.Connections = append(view.Connections, modeladmin.Option{ID: conn.Ref, Label: label})
				connected[modelpolicy.ConnectionRef(conn.Ref)] = true
			}
			sort.Slice(view.Connections, func(i, j int) bool { return view.Connections[i].Label < view.Connections[j].Label })
			usable := map[modelpolicy.ModelID]bool{}
			for _, m := range catalog {
				usable[m.ID] = connected[m.Connection]
				view.Catalog = append(view.Catalog, modeladmin.Entry{ID: string(m.ID), Label: m.ProviderLabel, Route: modeladmin.Route{Connection: string(m.Connection), Model: m.Model, Route: m.Route}})
			}
			sort.Slice(view.Catalog, func(i, j int) bool { return view.Catalog[i].ID < view.Catalog[j].ID })
			for _, id := range surfaceIDs {
				configured := access[id]
				row := modeladmin.Surface{
					Option:              modeladmin.Option{ID: string(id), Label: string(id)},
					Assigned:            string(configured.Assigned),
					AssignmentAvailable: usable[configured.Assigned],
				}
				for _, m := range configured.Granted {
					row.Granted = append(row.Granted, string(m))
				}
				sort.Strings(row.Granted)
				view.Surfaces = append(view.Surfaces, row)
			}
			return view, nil
		},
		PrepareTest: func(_ context.Context, route modeladmin.Route) (modeladmin.PreparedTest, error) {
			if test == nil {
				return modeladmin.PreparedTest{}, modeladmin.ErrRejected
			}
			binding, ok := c.syntheticBindingLocked(allowed, route, "")
			if !ok {
				return modeladmin.PreparedTest{}, modeladmin.ErrRejected
			}
			return modeladmin.PreparedTest{
				Run: func(ctx context.Context, text string) (modeladmin.TestResult, error) { return test(ctx, binding, text) },
				Current: func() bool {
					status := c.providers.Lookup(c.config.Firm, binding.Connection)
					return status.Connected && status.Ref == binding.Connection && status.Generation == binding.Generation && string(status.Provider) == binding.Provider
				},
			}, nil
		},
		Approve: func(_ context.Context, entry modeladmin.Entry) error {
			conn := c.providers.Lookup(c.config.Firm, entry.Connection)
			if !conn.Connected || !allowed[SyntheticRoute{string(conn.Provider), entry.Model, entry.Route.Route}] {
				return modeladmin.ErrRejected
			}
			if err := policy.Approve(modelpolicy.CatalogEntry{ID: modelpolicy.ModelID(entry.ID), Connection: modelpolicy.ConnectionRef(entry.Connection), Model: entry.Model, Route: entry.Route.Route, ProviderLabel: entry.Label}); err != nil {
				return modeladmin.ErrRejected
			}
			return nil
		},
		Revoke:  func(_ context.Context, id string) error { policy.Revoke(modelpolicy.ModelID(id)); return nil },
		Grant:   surfaceChange(policy.Grant),
		Ungrant: surfaceChange(func(s modelpolicy.Surface, m modelpolicy.ModelID) error { policy.Ungrant(s, m); return nil }),
		AssignRewrite: surfaceChange(func(s modelpolicy.Surface, m modelpolicy.ModelID) error {
			return policy.Assign(s, modelpolicy.RewriteSelection, m)
		}),
		UnassignRewrite: func(_ context.Context, surface string) error {
			s := modelpolicy.Surface(surface)
			if !surfaces[s] {
				return modeladmin.ErrRejected
			}
			policy.Unassign(s, modelpolicy.RewriteSelection)
			return nil
		},
	}
}
