//go:build linux

package adminui

import (
	"context"
	"errors"
	"net/http"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/openroutertransport"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

// OpenRouterTestConfig is trusted operator configuration, never browser input.
// Set it only after verifying retention, approval of the exact route, and an
// external spending ceiling on the dedicated credential.
type OpenRouterTestConfig struct{ Model, Provider string }

const openRouterTestWindow = 10 * time.Minute

var errProbeUnavailable = errors.New("synthetic test is not armed or has already been consumed")

type openRouterTest struct {
	route      openroutertransport.Route
	until      time.Time
	generation string // the stored credential approved when the process was armed
	spent      bool
	run        func(context.Context, string, openroutertransport.Route) (openroutertransport.ProbeResult, error)
}

func newOpenRouterTest(cfg Config) (*openRouterTest, error) {
	if cfg.OpenRouterTest == nil {
		return nil, nil
	}
	route := openroutertransport.Route{Model: cfg.OpenRouterTest.Model, Upstream: cfg.OpenRouterTest.Provider}
	if cfg.LocalTest || cfg.ProviderKeyFile == "" || !route.Valid() {
		return nil, errors.New("an armed OpenRouter test requires ordinary HTTPS admin mode, encrypted provider storage, and an explicit model and provider family")
	}
	return &openRouterTest{route: route, until: time.Now().Add(openRouterTestWindow), run: openroutertransport.New().Probe}, nil
}

// openRouterConnection reads only the firm connection metadata. The caller
// already holds the same admission lock used for credential replacement.
func (c *Console) openRouterConnection(firm string) (providerconn.Status, error) {
	items, err := c.providers.Connections(firm)
	if err != nil {
		return providerconn.Status{}, err
	}
	for _, status := range items {
		if status.Provider == providerconn.OpenRouter {
			return status, nil
		}
	}
	return providerconn.Status{}, errProbeUnavailable
}

func (c *Console) serveOpenRouterProbe(w http.ResponseWriter, r *http.Request, a providerconn.Actor, generation string) {
	probe := c.openRouterTest
	if probe == nil {
		reject(w, http.StatusNotFound)
		return
	}
	var key string
	// Revalidate the exact session and credential generation, and consume the
	// only attempt before releasing admission. No I/O runs under the lock.
	err := c.admitProvider(a, func() error {
		if probe.spent || !c.now().Before(probe.until) {
			return errProbeUnavailable
		}
		status, err := c.openRouterConnection(a.Firm)
		if err != nil {
			return err
		}
		if status.Generation != probe.generation || generation != probe.generation || r.Context().Err() != nil {
			return errProbeUnavailable
		}
		_, key, err = c.providers.Resolve(a.Firm, status.Ref, generation)
		if err == nil {
			probe.spent = true
		}
		return err
	})
	if err != nil {
		if errors.Is(err, errProbeUnavailable) {
			http.Error(w, "Test is expired, already used, or the OpenRouter connection changed. Return to Provider connections.", http.StatusConflict)
			return
		}
		providerError(w, err)
		return
	}
	result, runErr := probe.run(r.Context(), key, probe.route)
	// Do not disclose test evidence to a session that signed out, or present
	// it as a result for a credential that was replaced while the test ran.
	err = c.admitProvider(a, func() error {
		status, err := c.openRouterConnection(a.Firm)
		if err != nil || status.Generation != generation {
			return errProbeUnavailable
		}
		return nil
	})
	if errors.Is(err, errProbeUnavailable) {
		http.Error(w, "The OpenRouter connection changed during the test. The result is unavailable.", http.StatusConflict)
		return
	}
	if err != nil {
		providerError(w, err)
		return
	}
	var failure string
	switch {
	case errors.Is(runErr, openroutertransport.ErrPrivacyRefused):
		failure = "OpenRouter refused the route under its data policy. No retry was attempted."
	case errors.Is(runErr, openroutertransport.ErrAccountRefused):
		failure = "OpenRouter refused credential or account access. No retry was attempted."
	case runErr != nil:
		failure = "No complete result was verified. The request may have reached OpenRouter. No retry was attempted."
	}
	renderPage(w, "openrouter-probe.html", struct {
		Route   openroutertransport.Route
		Result  openroutertransport.ProbeResult
		Failure string
	}{probe.route, result, failure})
}
