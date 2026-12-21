// Completion dispatch for the answer-from-sources workflow.
//
// This endpoint is the only place the Go control plane hands an
// authorized, exact model/route binding to a provider call. Callers
// authenticate with a server-side app grant; they never supply a
// provider endpoint, model, route or credential. Admission (caller,
// policy revision, connection generation) happens under the shared
// AdmissionGate before any provider I/O, and the resolved binding is
// verified against the authorized Execution before dispatch. A stale,
// revoked, unassigned or mismatched binding fails closed with zero
// provider calls. There is no fallback to another model or route.

package workflow

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

const (
	answerWorkflow    = string(modelpolicy.AnswerFromSources)
	maxCompletionBody = 256 << 10
	maxMessages       = 32
	maxMessageBytes   = 64 << 10
)

// CompletionMessage is one chat message in dispatch order. Source text
// arrives as role "tool" and is untrusted data, as in the assistant
// workflow core.
type CompletionMessage struct {
	Role    string `json:"role"`
	Content string `json:"content"`
}

// Complete executes one admitted completion with the captured binding.
type Complete func(context.Context, []CompletionMessage) (string, error)

// ResolvedCompletion identifies the actual connection binding captured
// by Complete. A zero result means no usable connection.
type ResolvedCompletion struct {
	Firm       string
	Connection modelpolicy.ConnectionRef
	Generation string
	Model      string
	Route      string
	Complete   Complete
}

// ResolveCompletion is a local lookup that binds the approved route
// without calling the provider. It must return the actual bound
// metadata, not echo the requested tuple. Complete must use that
// captured binding, not look it up again or fall back.
type ResolveCompletion func(context.Context, string, modelpolicy.Execution) ResolvedCompletion

type completionRequest struct {
	PolicyRevision string              `json:"policy_revision"`
	Messages       []CompletionMessage `json:"messages"`
}

// NewCompletionHandler serves POST /v1/workflows/answer-from-sources/completions.
// Share the AdmissionGate with the state owner for lookup, policy
// (including connection status) and resolve.
func NewCompletionHandler(firm string, gate *AdmissionGate, lookup LookupGrant, policy *modelpolicy.Policy, resolve ResolveCompletion) http.Handler {
	if gate == nil {
		return http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			failPolicy(w, modelpolicy.ErrNotApproved)
		})
	}
	mux := http.NewServeMux()
	mux.HandleFunc("POST /v1/workflows/answer-from-sources/completions", func(w http.ResponseWriter, r *http.Request) {
		var complete Complete
		var req completionRequest
		err := func() error {
			gate.Lock()
			defer gate.Unlock()
			token, bearer := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
			if !bearer || token == "" || lookup == nil {
				return errUnauthenticated
			}
			caller, ok := lookup(r.Context(), token)
			if !ok {
				return errUnauthenticated
			}
			if firm == "" || caller.Firm != firm || caller.Surface == "" ||
				string(caller.Workflow) != answerWorkflow {
				return modelpolicy.ErrForbidden
			}
			d := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxCompletionBody))
			d.DisallowUnknownFields()
			if err := d.Decode(&req); err != nil || d.Decode(new(any)) != io.EOF ||
				req.PolicyRevision == "" || len(req.Messages) == 0 || len(req.Messages) > maxMessages {
				return errInvalidCompletion
			}
			for _, m := range req.Messages {
				if (m.Role != "system" && m.Role != "user" && m.Role != "tool") ||
					strings.TrimSpace(m.Content) == "" || len(m.Content) > maxMessageBytes {
					return errInvalidCompletion
				}
			}
			if policy == nil {
				return modelpolicy.ErrNotApproved
			}
			ex, err := policy.Authorize(modelpolicy.Caller{Firm: caller.Firm, Surface: caller.Surface},
				modelpolicy.AnswerFromSources, req.PolicyRevision)
			if err != nil {
				return err
			}
			if resolve == nil {
				return modelpolicy.ErrDisconnected
			}
			resolved := resolve(r.Context(), caller.Firm, ex)
			if resolved.Complete == nil || resolved.Firm != caller.Firm ||
				resolved.Connection != ex.Connection || resolved.Generation != ex.ConnectionGeneration ||
				resolved.Model != ex.Model || resolved.Route != ex.Route {
				return modelpolicy.ErrDisconnected
			}
			complete = resolved.Complete
			return nil
		}()
		if err != nil {
			if errors.Is(err, errInvalidCompletion) {
				fail(w, http.StatusBadRequest, "invalid_input")
				return
			}
			failPolicy(w, err)
			return
		}
		// Gate released before provider I/O, as in the rewrite handler.
		text, err := complete(r.Context(), req.Messages)
		if errors.Is(err, context.DeadlineExceeded) {
			fail(w, http.StatusGatewayTimeout, "provider_timeout")
			return
		}
		if err != nil || strings.TrimSpace(text) == "" {
			fail(w, http.StatusBadGateway, "provider_failed")
			return
		}
		respond(w, http.StatusOK, map[string]string{"completion": text})
	})
	return mux
}

var errInvalidCompletion = errors.New("invalid completion request")
