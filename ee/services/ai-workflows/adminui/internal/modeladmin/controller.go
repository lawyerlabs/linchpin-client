// Package modeladmin provides the standalone Settings model controls. It owns
// neither authentication nor policy or provider state.
package modeladmin

import (
	"bytes"
	"context"
	_ "embed"
	"errors"
	"html/template"
	"mime"
	"net/http"
	"net/url"
	"strings"
)

const (
	Path = "/settings/models"
	// SyntheticText is the only completion input this controller supplies.
	SyntheticText = "Reply with the word ready."
)

// Guard delegates preflight and admission to the console. Authenticate returns
// a request-derived context carrying opaque, server-derived session identity;
// CSRF checks the POST origin. Neither reads the form body.
// Admit must synchronously reauthorize that identity against console availability
// and the current session, then invoke action exactly once without a check/use
// gap. It must serialize with logout, unavailability and workflow publication.
// On denial it returns an error without invoking action. All fields are required.
type Guard struct {
	Authenticate func(*http.Request) (context.Context, bool)
	CSRF         func(*http.Request) bool
	Admit        func(context.Context, func()) error
}

var (
	ErrAdminRequired      = errors.New("firm administrator session no longer authorized")
	ErrConsoleUnavailable = errors.New("admin console unavailable")
)

func (g Guard) admit(ctx context.Context, action func()) int {
	called := false
	err := g.Admit(ctx, func() { called = true; action() })
	switch {
	case errors.Is(err, ErrAdminRequired):
		return http.StatusUnauthorized
	case err != nil || !called:
		return http.StatusServiceUnavailable
	default:
		return 0
	}
}

// Option and Snapshot contain browser-safe metadata only. Never pass secrets,
// raw provider responses or credential generations through this interface.
type Option struct{ ID, Label string }
type Route struct{ Connection, Model, Route string }
type Entry struct {
	ID, Label string
	Route
}
type Surface struct {
	Option
	Granted             []string // approved catalog IDs explicitly granted to this surface
	Assigned            string   // configured rewrite-selection assignment, even if unavailable
	AssignmentAvailable bool     // the configured binding is currently available
}
type Snapshot struct {
	Connections []Option
	Catalog     []Entry
	Surfaces    []Surface
}

type TestResult uint8

const (
	AccessVerified     TestResult = iota + 1 // access verified, completion not verified
	CompletionVerified                       // synthetic completion verified on the requested model and route
)

// ErrRejected signals a validated refusal (for example an ungranted model).
// Other errors are treated as unavailable; no error text is sent to browsers.
var ErrRejected = errors.New("model administration change rejected")

// RunTest executes only the immutable provider binding captured by PrepareTest.
// It runs outside admission and must not re-resolve, fall back or change policy.
type RunTest func(context.Context, string) (TestResult, error)

// PreparedTest pairs a bound test with a local recheck of that exact binding.
// Current runs under response admission and must not resolve or call a provider.
type PreparedTest struct {
	Run     RunTest
	Current func() bool
}

// Operations are bound to one deployment's firm. They are called under Admit
// with the authenticated context and must not reacquire admission or do provider
// I/O. PrepareTest captures the exact model, route and connection generation;
// AssignRewrite validates the current catalog, surface and grant atomically.
type Operations struct {
	Synthetic       bool // this adapter uses local stubs, not a provider
	Snapshot        func(context.Context) (Snapshot, error)
	PrepareTest     func(context.Context, Route) (PreparedTest, error)
	Approve         func(context.Context, Entry) error
	Revoke          func(context.Context, string) error
	Grant           func(context.Context, string, string) error // surface, catalog ID
	Ungrant         func(context.Context, string, string) error // surface, catalog ID
	AssignRewrite   func(context.Context, string, string) error // surface, catalog ID
	UnassignRewrite func(context.Context, string) error         // surface
}

//go:embed settings.html
var pageSource string
var page = template.Must(template.New("models").Parse(pageSource))

// New serves GET and POST at Path. Mount behind the console's transport/header
// boundary, but not while holding a console lock across the operation.
func New(guard Guard, ops Operations) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		if r.URL.Path != Path {
			http.NotFound(w, r)
			return
		}
		if r.Method != http.MethodGet && r.Method != http.MethodPost {
			w.Header().Set("Allow", "GET, POST")
			reject(w, http.StatusMethodNotAllowed)
			return
		}
		if guard.Authenticate == nil || guard.CSRF == nil || guard.Admit == nil || ops.Snapshot == nil {
			reject(w, http.StatusServiceUnavailable)
			return
		}
		ctx, ok := guard.Authenticate(r)
		if !ok || ctx == nil {
			reject(w, http.StatusUnauthorized)
			return
		}
		code, message := http.StatusOK, ""
		var test PreparedTest
		if r.Method == http.MethodPost {
			if !guard.CSRF(r) {
				reject(w, http.StatusForbidden)
				return
			}
			media, _, err := mime.ParseMediaType(r.Header.Get("Content-Type"))
			if err != nil || media != "application/x-www-form-urlencoded" {
				reject(w, http.StatusUnsupportedMediaType)
				return
			}
			r.Body = http.MaxBytesReader(w, r.Body, 8<<10)
			if err := r.ParseForm(); err != nil {
				reject(w, http.StatusBadRequest)
				return
			}
			if denied := guard.admit(ctx, func() {
				if r.PostForm.Get("action") == "test" {
					test, code, message = ops.prepareTest(ctx, r.PostForm)
				} else {
					code, message = ops.apply(ctx, r.PostForm)
				}
			}); denied != 0 {
				reject(w, denied)
				return
			}
			if code == http.StatusBadRequest {
				reject(w, code)
				return
			}
			if test.Run != nil {
				code, message = runSyntheticTest(ctx, test.Run, ops.Synthetic)
			}
		}
		var snapshot Snapshot
		var err error
		// Reauthorize response admission, including after synchronous provider
		// I/O. On denial, disclose neither the result message nor the snapshot.
		if denied := guard.admit(ctx, func() {
			if test.Run != nil && !test.Current() {
				code = http.StatusConflict
				message = "Connection changed during the test. The earlier result was discarded and the test was not retried. No access was changed."
			}
			snapshot, err = ops.Snapshot(ctx)
		}); denied != 0 {
			reject(w, denied)
			return
		}
		actionFailed := code >= 400
		if err != nil && code == http.StatusOK {
			code = http.StatusServiceUnavailable
		}
		data := struct {
			Snapshot
			Path, Message       string
			Unavailable, Failed bool
			Synthetic           bool
		}{snapshot, Path, message, err != nil, actionFailed, ops.Synthetic}
		var body bytes.Buffer
		if err := page.Execute(&body, data); err != nil {
			reject(w, http.StatusServiceUnavailable)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.WriteHeader(code)
		_, _ = body.WriteTo(w)
	})
}

func reject(w http.ResponseWriter, code int) { http.Error(w, http.StatusText(code), code) }

const unavailableMessage = "This action is unavailable. No change was requested."
const testFailedMessage = "Could not verify a synthetic completion. Check the connection, model and route. No access was changed."

func validFields(form url.Values, names ...string) bool {
	if len(form) != len(names)+1 || len(form["action"]) != 1 {
		return false
	}
	for _, name := range names {
		if len(form[name]) != 1 || strings.TrimSpace(form.Get(name)) == "" {
			return false
		}
	}
	return true
}

func formRoute(form url.Values) Route {
	return Route{form.Get("connection"), form.Get("model"), form.Get("route")}
}

func (ops Operations) prepareTest(ctx context.Context, form url.Values) (PreparedTest, int, string) {
	if !validFields(form, "connection", "model", "route") {
		return PreparedTest{}, http.StatusBadRequest, ""
	}
	if ops.PrepareTest == nil {
		return PreparedTest{}, http.StatusServiceUnavailable, unavailableMessage
	}
	test, err := ops.PrepareTest(ctx, formRoute(form))
	if err != nil || test.Run == nil || test.Current == nil {
		return PreparedTest{}, http.StatusBadGateway, testFailedMessage
	}
	return test, http.StatusOK, ""
}

func runSyntheticTest(ctx context.Context, run RunTest, simulated bool) (int, string) {
	result, err := run(ctx, SyntheticText)
	if simulated {
		const disclaimer = " No provider was contacted. No credentials, model route, or privacy settings were verified. No access was changed."
		switch {
		case err == nil && result == CompletionVerified:
			return http.StatusOK, "Simulated completion." + disclaimer
		case result == AccessVerified:
			return http.StatusBadGateway, "Simulated provider access only. No completion was simulated." + disclaimer
		default:
			return http.StatusBadGateway, "The simulation did not return a result." + disclaimer
		}
	}
	if err == nil && result == CompletionVerified {
		return http.StatusOK, "Synthetic completion verified on the specified model and route. No access was changed."
	}
	if result == AccessVerified {
		return http.StatusBadGateway, "Provider access verified, but synthetic completion was not verified on the specified model and route. No access was changed."
	}
	return http.StatusBadGateway, testFailedMessage
}

func (ops Operations) apply(ctx context.Context, form url.Values) (int, string) {
	bad := func() (int, string) { return http.StatusBadRequest, "" }
	unavailable := func() (int, string) { return http.StatusServiceUnavailable, unavailableMessage }
	id, surface := form.Get("id"), form.Get("surface")
	var err error
	var message string
	switch form.Get("action") {
	case "approve":
		if !validFields(form, "id", "connection", "model", "route", "label") {
			return bad()
		}
		if ops.Approve == nil {
			return unavailable()
		}
		err = ops.Approve(ctx, Entry{ID: id, Label: form.Get("label"), Route: formRoute(form)})
		message = "Model approved. Approval does not grant access or assign a workflow."
	case "revoke":
		if !validFields(form, "id") {
			return bad()
		}
		if ops.Revoke == nil {
			return unavailable()
		}
		err = ops.Revoke(ctx, id)
		message = "Catalog approval revoked across all surfaces."
	case "unassign":
		if !validFields(form, "surface") {
			return bad()
		}
		if ops.UnassignRewrite == nil {
			return unavailable()
		}
		err = ops.UnassignRewrite(ctx, surface)
		message = "Rewrite selection assignment removed. Surface grants are unchanged."
	case "grant", "ungrant", "assign":
		if !validFields(form, "id", "surface") {
			return bad()
		}
		var apply func(context.Context, string, string) error
		switch form.Get("action") {
		case "grant":
			apply, message = ops.Grant, "Surface access granted. No workflow was assigned."
		case "ungrant":
			apply, message = ops.Ungrant, "Surface access revoked."
		case "assign":
			apply, message = ops.AssignRewrite, "Rewrite selection assigned to the surface."
		}
		if apply == nil {
			return unavailable()
		}
		err = apply(ctx, surface, id)
	default:
		return bad()
	}
	if errors.Is(err, ErrRejected) {
		return http.StatusConflict, "Change rejected. Check the current catalog, surface and grants."
	}
	if err != nil {
		return http.StatusServiceUnavailable, "Could not confirm the change. Check settings before retrying."
	}
	return http.StatusOK, message
}
