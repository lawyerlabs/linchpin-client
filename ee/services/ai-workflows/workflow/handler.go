// Package workflow serves the named AI workflow API for one firm.
package workflow

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

const (
	rewriteWorkflow = string(modelpolicy.RewriteSelection)
	maxRequestBytes = 64 << 10
	maxTextBytes    = 16 << 10
)

// Grant is configured by the service, not supplied by the request.
type Grant struct {
	Firm     string
	Surface  modelpolicy.Surface
	Workflow modelpolicy.Workflow
}

// Rewrite executes an already bound provider operation with the selected text.
type Rewrite func(context.Context, string) (string, error)

type runRequest struct {
	PolicyRevision string `json:"policy_revision"`
	Input          struct {
		Text string `json:"text"`
		Goal string `json:"goal"`
	} `json:"input"`
}

type rewriteResult struct {
	SuggestedText string `json:"suggested_text"`
}

// NewFixtureHandler is for the synthetic command only. It has no dynamic
// state or descriptor. Standalone services must use NewPolicyHandler.
func NewFixtureHandler(firm string, caller Grant, credential, approvedRevision string, model Rewrite) http.Handler {
	return newWorkflowHandler(firm, nil, func(_ context.Context, token string) (Grant, bool) {
		return caller, subtle.ConstantTimeCompare([]byte(token), []byte(credential)) == 1
	}, nil, func(_ context.Context, _ modelpolicy.Caller, revision string) (Rewrite, error) {
		if approvedRevision == "" || model == nil {
			return nil, modelpolicy.ErrNotApproved
		}
		if revision != approvedRevision {
			return nil, modelpolicy.ErrStalePolicy
		}
		return model, nil
	})
}

func newWorkflowHandler(firm string, gate *AdmissionGate, lookup LookupGrant,
	describe func(modelpolicy.Caller) (modelpolicy.Descriptor, error),
	prepare func(context.Context, modelpolicy.Caller, string) (Rewrite, error),
) http.Handler {
	withCaller := func(r *http.Request, action func(modelpolicy.Caller) error) error {
		// The immutable fixture is the only caller without a gate.
		if gate != nil {
			gate.Lock()
			defer gate.Unlock()
		}
		token, bearer := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
		if !bearer || token == "" || lookup == nil {
			return errUnauthenticated
		}
		caller, ok := lookup(r.Context(), token)
		if !ok {
			return errUnauthenticated
		}
		workflow := r.PathValue("workflow")
		if firm == "" || caller.Firm != firm || caller.Surface == "" || string(caller.Workflow) != workflow || workflow != rewriteWorkflow {
			return modelpolicy.ErrForbidden
		}
		if action == nil {
			return nil
		}
		return action(modelpolicy.Caller{Firm: caller.Firm, Surface: caller.Surface})
	}
	mux := http.NewServeMux()
	if describe != nil {
		mux.HandleFunc("GET /v1/workflows/{workflow}/descriptor", func(w http.ResponseWriter, r *http.Request) {
			var descriptor modelpolicy.Descriptor
			if err := withCaller(r, func(c modelpolicy.Caller) error {
				var err error
				descriptor, err = describe(c)
				return err
			}); err != nil {
				failPolicy(w, err)
				return
			}
			respond(w, http.StatusOK, descriptor)
		})
	}
	mux.HandleFunc("POST /v1/workflows/{workflow}/runs", func(w http.ResponseWriter, r *http.Request) {
		// Preflight avoids reading requests from unauthorized callers. It is
		// not admission: credentials can be revoked while we read the body.
		if err := withCaller(r, nil); err != nil {
			failPolicy(w, err)
			return
		}
		var req runRequest
		d := json.NewDecoder(http.MaxBytesReader(w, r.Body, maxRequestBytes))
		d.DisallowUnknownFields()
		if err := d.Decode(&req); err != nil || d.Decode(new(any)) != io.EOF ||
			req.PolicyRevision == "" || req.Input.Goal != "make-concise" ||
			strings.TrimSpace(req.Input.Text) == "" || len(req.Input.Text) > maxTextBytes {
			fail(w, http.StatusBadRequest, "invalid_input")
			return
		}
		var model Rewrite
		// A successful prepare under the gate is dispatch admission. Caller,
		// policy and connection binding are checked in the same operation.
		if err := withCaller(r, func(c modelpolicy.Caller) error {
			var err error
			model, err = prepare(r.Context(), c, req.PolicyRevision)
			return err
		}); err != nil {
			failPolicy(w, err)
			return
		}
		// Do not hold the gate over provider I/O. A later revocation can
		// block new admissions but does not cancel this admitted request.
		text, err := model(r.Context(), req.Input.Text)
		if errors.Is(err, context.DeadlineExceeded) {
			fail(w, http.StatusGatewayTimeout, "provider_timeout")
			return
		}
		if err != nil || strings.TrimSpace(text) == "" {
			fail(w, http.StatusBadGateway, "provider_failed")
			return
		}
		respond(w, http.StatusOK, struct {
			Result rewriteResult `json:"result"`
		}{rewriteResult{text}})
	})
	return mux
}

func fail(w http.ResponseWriter, status int, code string) {
	respond(w, status, map[string]string{"error": code})
}

func respond(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(body)
}
