package workflow

import (
	"context"
	"errors"
	"net/http"
	"sync"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

// AdmissionGate serializes dispatch admission with changes to the caller grants,
// model policy, and connection state (including credential generation and route
// binding). The state owner must hold the same gate when publishing any such
// change; Policy's mutex alone does not coordinate them. Use one zero-value gate
// per service, and do not copy it after first use or hold it over provider I/O.
// Lookup, status and resolution run under the gate and must read local state
// only, without reacquiring the gate or calling a provider.
type AdmissionGate struct{ sync.Mutex }

var errUnauthenticated = errors.New("unauthenticated workflow caller")

// LookupGrant authenticates a bearer token against current server-side app
// grants. Unknown or revoked credentials return false. It is not admin auth.
type LookupGrant func(context.Context, string) (Grant, bool)

// ResolvedRewrite identifies the actual connection binding captured by Run.
// A zero result means no usable connection.
type ResolvedRewrite struct {
	Firm       string
	Connection modelpolicy.ConnectionRef
	Generation string
	Model      string
	Route      string
	Run        Rewrite
}

// ResolveRewrite is a local lookup that binds the approved route without
// calling the provider. It must return the actual bound metadata, not echo the
// requested tuple. Run must use that captured binding, not look it up again or
// fall back to another route.
type ResolveRewrite func(context.Context, string, modelpolicy.Execution) ResolvedRewrite

// NewPolicyHandler serves the descriptor and runs endpoints. Share gate with
// the state owner for lookup, policy (including connection status), and resolve.
// A successful admission releases gate before invoking the bound rewrite.
func NewPolicyHandler(firm string, gate *AdmissionGate, lookup LookupGrant, policy *modelpolicy.Policy, resolve ResolveRewrite) http.Handler {
	if gate == nil {
		return http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			failPolicy(w, modelpolicy.ErrNotApproved)
		})
	}
	return newWorkflowHandler(firm, gate, lookup, func(c modelpolicy.Caller) (modelpolicy.Descriptor, error) {
		if policy == nil {
			return modelpolicy.Descriptor{}, modelpolicy.ErrNotApproved
		}
		return policy.Describe(c, modelpolicy.RewriteSelection)
	}, func(ctx context.Context, c modelpolicy.Caller, revision string) (Rewrite, error) {
		if policy == nil {
			return nil, modelpolicy.ErrNotApproved
		}
		ex, err := policy.Authorize(c, modelpolicy.RewriteSelection, revision)
		if err != nil {
			return nil, err
		}
		if resolve == nil {
			return nil, modelpolicy.ErrDisconnected
		}
		resolved := resolve(ctx, c.Firm, ex)
		if resolved.Run == nil || resolved.Firm != c.Firm || resolved.Connection != ex.Connection ||
			resolved.Generation != ex.ConnectionGeneration || resolved.Model != ex.Model || resolved.Route != ex.Route {
			return nil, modelpolicy.ErrDisconnected
		}
		return resolved.Run, nil
	})
}

func failPolicy(w http.ResponseWriter, err error) {
	switch {
	case errors.Is(err, errUnauthenticated):
		w.Header().Set("WWW-Authenticate", "Bearer")
		fail(w, http.StatusUnauthorized, "unauthenticated")
	case errors.Is(err, modelpolicy.ErrForbidden):
		fail(w, http.StatusForbidden, "forbidden")
	case errors.Is(err, modelpolicy.ErrStalePolicy):
		fail(w, http.StatusConflict, "stale_policy")
	default:
		fail(w, http.StatusServiceUnavailable, "provider_not_approved")
	}
}
