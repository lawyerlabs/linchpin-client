//go:build linux

package adminui

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"mime"
	"net/http"
	"net/netip"
	"net/url"
	"strings"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/modeladmin"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/internal/modelpolicy"
)

const SharedModelTestPath = "/v1/admin/ai/model-tests"

var errSharedModelTestStale = errors.New("AI model binding changed")

// SyntheticModelTestAuthority grants the stub-backed test independently of
// model reads, approval, grants and assignments. Its admission callback must
// recheck membership, expiry and revocation, and synchronously call op once
// while the permission is held. It must not hold the runtime's workflow gate.
type SyntheticModelTestAuthority interface {
	IdentifyAIActor(context.Context, string) (AIActor, error)
	AdmitSyntheticModelTest(AIActor, func() error) error
}

// SharedModelTests is available only on the explicitly synthetic runtime. The
// host mounts it on its private staff surface. The handler only exercises the
// existing stub-backed model test and cannot change policy or provider state.
func (r *SyntheticRuntime) SharedModelTests(authority SyntheticModelTestAuthority) (http.Handler, error) {
	if authority == nil || r.Console == nil || !r.config.LocalTest || !r.modelOps.Synthetic || r.modelPolicy == nil || r.modelOps.PrepareTest == nil {
		return nil, errors.New("synthetic AI model tests require a synthetic runtime and staff authority")
	}
	return http.HandlerFunc(func(w http.ResponseWriter, req *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		if req.URL.Path != SharedModelTestPath {
			http.NotFound(w, req)
			return
		}
		peer, err := netip.ParseAddrPort(req.RemoteAddr)
		if req.TLS == nil || err != nil || !peer.Addr().Unmap().IsLoopback() {
			http.Error(w, "synthetic model tests require local HTTPS", http.StatusForbidden)
			return
		}
		if req.Method != http.MethodPost {
			w.Header().Set("Allow", http.MethodPost)
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		actor, ok := identifyAIStaff(w, req, r.config.Firm, authority.IdentifyAIActor)
		if !ok {
			return
		}
		// Refuse unauthorized callers before reading the request body.
		admit := func(op func() error) error {
			return admitOnce(func(run func() error) error { return authority.AdmitSyntheticModelTest(actor, run) }, op)
		}
		if err := admit(func() error { return nil }); err != nil {
			modelTestError(w, err)
			return
		}
		t, _, err := mime.ParseMediaType(req.Header.Get("Content-Type"))
		if err != nil || t != "application/x-www-form-urlencoded" {
			http.Error(w, "unsupported media type", http.StatusUnsupportedMediaType)
			return
		}
		body, err := io.ReadAll(http.MaxBytesReader(w, req.Body, 4096))
		if err != nil {
			http.Error(w, "invalid model test", http.StatusBadRequest)
			return
		}
		input, err := url.ParseQuery(string(body))
		if err != nil || len(input) != 1 || len(input["model_id"]) != 1 || strings.TrimSpace(input.Get("model_id")) == "" {
			http.Error(w, "invalid model test", http.StatusBadRequest)
			return
		}
		modelID := input.Get("model_id")
		ctx := req.Context()
		underAdmission := func(op func() error) error {
			return admit(func() error {
				unlock := r.lockAdmission()
				defer unlock()
				if r.unavailable || ctx.Err() != nil {
					return providerconn.ErrUnavailable
				}
				return op()
			})
		}
		var version uint64
		var test modeladmin.PreparedTest
		err = underAdmission(func() error {
			entry, approvedVersion, ok := r.modelPolicy.ApprovedModel(modelpolicy.ModelID(modelID))
			if !ok {
				return modeladmin.ErrRejected
			}
			version = approvedVersion
			var err error
			test, err = r.modelOps.PrepareTest(ctx, modeladmin.Route{Connection: string(entry.Connection), Model: entry.Model, Route: entry.Route})
			if err == nil && (test.Run == nil || test.Current == nil) {
				return providerconn.ErrUnavailable
			}
			return err
		})
		if err != nil {
			modelTestError(w, err)
			return
		}

		// Stub work never runs while admission or a console/store lock is held.
		result, runErr := test.Run(ctx, modeladmin.SyntheticText)
		err = underAdmission(func() error {
			_, currentVersion, ok := r.modelPolicy.ApprovedModel(modelpolicy.ModelID(modelID))
			if !ok || currentVersion != version || !test.Current() {
				return errSharedModelTestStale
			}
			return nil
		})
		if err != nil {
			modelTestError(w, err)
			return
		}

		code, outcome := http.StatusBadGateway, "simulation_failed"
		if runErr == nil && result == modeladmin.CompletionVerified {
			code, outcome = http.StatusOK, "simulated_completion"
		} else if runErr == nil && result == modeladmin.AccessVerified {
			outcome = "simulated_access_only"
		}
		writeModelTestOutcome(w, code, outcome)
	}), nil
}

func writeModelTestOutcome(w http.ResponseWriter, code int, outcome string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(struct {
		Synthetic bool   `json:"synthetic"`
		Outcome   string `json:"outcome"`
	}{Synthetic: true, Outcome: outcome})
}

func modelTestError(w http.ResponseWriter, err error) {
	switch {
	case errors.Is(err, ErrAIUnauthenticated):
		w.Header().Set("WWW-Authenticate", "Bearer")
		http.Error(w, "authentication required", http.StatusUnauthorized)
	case errors.Is(err, ErrAIDenied):
		http.Error(w, "access denied", http.StatusForbidden)
	case errors.Is(err, errSharedModelTestStale):
		writeModelTestOutcome(w, http.StatusConflict, "stale_result")
	case errors.Is(err, modeladmin.ErrRejected):
		writeModelTestOutcome(w, http.StatusConflict, "target_unavailable")
	default:
		http.Error(w, "model test unavailable", http.StatusServiceUnavailable)
	}
}
