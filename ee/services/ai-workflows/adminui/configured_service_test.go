package adminui

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"log"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"regexp"
	"strings"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

func openConfiguredService(t *testing.T, host, firm string, options SyntheticOptions) (*SyntheticRuntime, *http.Cookie) {
	t.Helper()
	f := &recoveryFixture{t: t, cfg: Config{Origin: "https://" + host + ":9443", RPID: host, Firm: firm, StateDir: t.TempDir(), LocalTest: true}}
	if err := os.Chmod(f.cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(f.cfg); err != nil {
		t.Fatal(err)
	}
	f.reopen()
	passkey, handle := f.enrollFirst()
	enableProviderFixture(t, f)
	if err := f.c.Close(); err != nil {
		t.Fatal(err)
	}
	runtime, err := OpenSyntheticRuntime(f.cfg, options)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = runtime.Close() })
	f.c = runtime.Console
	return runtime, f.login(passkey, handle)
}

func configuredServiceRequest(runtime *SyntheticRuntime, host, method, path, token, body string, session *http.Cookie) *httptest.ResponseRecorder {
	origin := "https://" + host + ":9443"
	req := httptest.NewRequest(method, origin+path, strings.NewReader(body))
	req.TLS.ServerName, req.RemoteAddr = host, "127.0.0.1:5000"
	if session != nil {
		req.AddCookie(session)
		if method == http.MethodPost {
			req.Header.Set("Origin", origin)
			req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		}
	} else {
		req.Header.Set("Authorization", "Bearer "+token)
		if method == http.MethodPost {
			req.Header.Set("Content-Type", "application/json")
		}
	}
	res := httptest.NewRecorder()
	runtime.ServeHTTP(res, req)
	return res
}

func configuredConnectionRef(t *testing.T, res *httptest.ResponseRecorder) string {
	t.Helper()
	option := regexp.MustCompile(`<option value="([A-Za-z0-9_-]+)">OpenAI</option>`).FindStringSubmatch(res.Body.String())
	if len(option) != 2 {
		t.Fatal("settings did not offer the stored provider connection")
	}
	return option[1]
}

func decodeConfiguredWorkflow(t *testing.T, res *httptest.ResponseRecorder, dst any) {
	t.Helper()
	d := json.NewDecoder(res.Body)
	d.DisallowUnknownFields()
	if err := d.Decode(dst); err != nil || d.Decode(new(any)) != io.EOF {
		t.Fatal("unexpected workflow response schema")
	}
}

func configuredRunBody(t *testing.T, revision, input string) string {
	t.Helper()
	data, err := json.Marshal(map[string]any{"policy_revision": revision, "input": map[string]string{"text": input, "goal": "make-concise"}})
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

// This exercises the assembled Console and its encrypted provider store, not
// provider transport or durable app grants/model policy.
func TestConfiguredServiceTwoApps(t *testing.T) {
	const (
		firm     = "synthetic-configured-service"
		host     = "configured-service.example.test"
		desc     = "/v1/workflows/rewrite-selection/descriptor"
		run      = "/v1/workflows/rewrite-selection/runs"
		key      = "synthetic-configured-provider-key"
		rotated  = "synthetic-rotated-provider-key"
		input    = "Please kindly reply this afternoon."
		output   = "Please reply this afternoon."
		approved = "shared-rewrite"
		label    = "Synthetic shared provider"
	)
	docs := SyntheticApp{Token: "synthetic-configured-docs-token", Surface: "docs"}
	sign := SyntheticApp{Token: "synthetic-configured-sign-token", Surface: "sign"}
	unknown := SyntheticApp{Token: "synthetic-configured-unknown-token"}
	apps := []SyntheticApp{docs, sign}
	shared := SyntheticRoute{Provider: "openai", Model: "shared-model", Route: "shared-pinned-route"}
	alternate := SyntheticRoute{Provider: "openai", Model: "alternate-model", Route: "alternate-pinned-route"}

	var logs bytes.Buffer
	previous := log.Writer()
	log.SetOutput(&logs)
	t.Cleanup(func() { log.SetOutput(previous) })
	var calls []SyntheticBinding
	var providerErr error
	runtime, session := openConfiguredService(t, host, firm, SyntheticOptions{
		Apps: apps, Routes: []SyntheticRoute{shared, alternate},
		Rewrite: func(_ context.Context, binding SyntheticBinding, text string) (string, error) {
			calls = append(calls, binding)
			if text != input {
				t.Error("stub received the wrong synthetic selection")
			}
			return output, providerErr
		},
	})
	private := []string{key, rotated, docs.Token, sign.Token, unknown.Token, session.Value, input}
	appPrivate := []string{shared.Model, shared.Route, alternate.Model, alternate.Route}
	assertRedacted := func(text string, markers ...string) {
		t.Helper()
		for _, marker := range markers {
			if strings.Contains(text, marker) {
				t.Fatal("private fixture data escaped the response or log")
			}
		}
	}
	request := func(method, path, token, body string, admin bool, want int) *httptest.ResponseRecorder {
		t.Helper()
		var cookie *http.Cookie
		if admin {
			cookie = session
		}
		res := configuredServiceRequest(runtime, host, method, path, token, body, cookie)
		check := func(text string) {
			assertRedacted(text, private...)
			if path != run || want != http.StatusOK {
				assertRedacted(text, output)
			}
			if !admin {
				assertRedacted(text, appPrivate...)
			}
		}
		check(res.Body.String())
		for _, values := range res.Header() {
			for _, value := range values {
				check(value)
			}
		}
		if res.Code != want || (!admin && res.Header().Get("Cache-Control") != "no-store") {
			t.Fatalf("%s %s: got HTTP %d and cache control %q, want HTTP %d", method, path, res.Code, res.Header().Get("Cache-Control"), want)
		}
		return res
	}
	adminPost := func(path string, form url.Values, status int) {
		t.Helper()
		before := len(calls)
		request(http.MethodPost, path, "", form.Encode(), true, status)
		if len(calls) != before {
			t.Fatal("admin settings mutation unexpectedly called the rewrite stub")
		}
	}
	save := func(value string) {
		adminPost(providerSave, url.Values{"provider": {shared.Provider}, "key": {value}, "disclosure": {providerconn.DisclosureVersion}}, http.StatusSeeOther)
	}
	save(key)
	ref := configuredConnectionRef(t, request(http.MethodGet, modelSettingsPath, "", "", true, http.StatusOK))
	binding := func() SyntheticBinding {
		t.Helper()
		runtime.gate.Lock()
		defer runtime.gate.Unlock()
		connected, generation := runtime.ProviderConnection(firm, ref)
		if !connected || generation == "" {
			t.Fatal("configured provider connection is not available")
		}
		return SyntheticBinding{SyntheticRoute: shared, Connection: ref, Generation: generation}
	}
	initialBinding := binding()
	appPrivate = append(appPrivate, ref, initialBinding.Generation)
	approve := func(id string, route SyntheticRoute) {
		adminPost(modelSettingsPath, url.Values{"action": {"approve"}, "id": {id}, "label": {label}, "connection": {ref}, "model": {route.Model}, "route": {route.Route}}, http.StatusOK)
	}
	access := func(action, id string, app SyntheticApp) {
		adminPost(modelSettingsPath, url.Values{"action": {action}, "id": {id}, "surface": {app.Surface}}, http.StatusOK)
	}
	assign := func(app SyntheticApp) {
		access("grant", approved, app)
		access("assign", approved, app)
	}
	disclose := func(app SyntheticApp) string {
		t.Helper()
		before := len(calls)
		var reply struct {
			Workflow string `json:"workflow"`
			Label    string `json:"provider_label"`
			Revision string `json:"policy_revision"`
		}
		decodeConfiguredWorkflow(t, request(http.MethodGet, desc, app.Token, "", false, http.StatusOK), &reply)
		if reply.Workflow != "rewrite-selection" || reply.Label != label || reply.Revision == "" || len(calls) != before {
			t.Fatalf("%s: expected an authorized descriptor without a provider call", app.Surface)
		}
		return reply.Revision
	}
	rewrite := func(app SyntheticApp, revision string, want SyntheticBinding) {
		t.Helper()
		before := len(calls)
		var reply struct {
			Result struct {
				SuggestedText string `json:"suggested_text"`
			} `json:"result"`
		}
		decodeConfiguredWorkflow(t, request(http.MethodPost, run, app.Token, configuredRunBody(t, revision, input), false, http.StatusOK), &reply)
		if reply.Result.SuggestedText != output || len(calls) != before+1 || calls[before] != want {
			t.Fatalf("%s: expected a typed rewrite through the exact shared binding", app.Surface)
		}
	}
	assertError := func(res *httptest.ResponseRecorder, code string) {
		t.Helper()
		var reply struct {
			Error string `json:"error"`
		}
		decodeConfiguredWorkflow(t, res, &reply)
		if reply.Error != code {
			t.Fatalf("expected workflow error %q", code)
		}
	}
	deny := func(app SyntheticApp, revision string, status int, code string, descriptor bool) {
		t.Helper()
		before := len(calls)
		if descriptor {
			assertError(request(http.MethodGet, desc, app.Token, "", false, status), code)
		}
		assertError(request(http.MethodPost, run, app.Token, configuredRunBody(t, revision, input), false, status), code)
		if len(calls) != before {
			t.Fatal("denied workflow called the rewrite stub")
		}
	}

	approve(approved, shared)
	assign(docs)
	docsRev := disclose(docs)
	deny(sign, docsRev, http.StatusServiceUnavailable, "provider_not_approved", true)
	deny(unknown, docsRev, http.StatusUnauthorized, "unauthenticated", true)
	assign(sign)
	signRev := disclose(sign)
	rewrite(docs, docsRev, initialBinding)
	rewrite(sign, signRev, initialBinding)

	access("ungrant", approved, sign)
	deny(sign, signRev, http.StatusServiceUnavailable, "provider_not_approved", true)
	rewrite(docs, docsRev, initialBinding)
	assign(sign)
	signRev = disclose(sign)

	save(rotated)
	rotatedBinding := binding()
	if rotatedBinding.Generation == initialBinding.Generation {
		t.Fatal("rotating the provider key reused its generation")
	}
	appPrivate = append(appPrivate, rotatedBinding.Generation)
	deny(docs, docsRev, http.StatusConflict, "stale_policy", false)
	deny(sign, signRev, http.StatusConflict, "stale_policy", false)
	docsRev, signRev = disclose(docs), disclose(sign)
	rewrite(docs, docsRev, rotatedBinding)
	rewrite(sign, signRev, rotatedBinding)

	providerErr = errors.New(rotated + " " + input + " " + output)
	before := len(calls)
	assertError(request(http.MethodPost, run, docs.Token, configuredRunBody(t, docsRev, input), false, http.StatusBadGateway), "provider_failed")
	if len(calls) != before+1 || calls[before] != rotatedBinding {
		t.Fatal("provider failure did not use exactly one approved binding")
	}
	providerErr = nil

	// Grant a second allowed model to both surfaces without assigning it.
	approve("alternate", alternate)
	for _, app := range apps {
		access("grant", "alternate", app)
	}
	docsRev, signRev = disclose(docs), disclose(sign)
	adminPost(modelSettingsPath, url.Values{"action": {"revoke"}, "id": {approved}}, http.StatusOK)
	deny(docs, docsRev, http.StatusServiceUnavailable, "provider_not_approved", true)
	deny(sign, signRev, http.StatusServiceUnavailable, "provider_not_approved", true)

	// Restore explicit assignments so app and connection revocation are tested
	// against working policy rather than masked by catalog removal.
	approve(approved, shared)
	assign(docs)
	assign(sign)
	docsRev, signRev = disclose(docs), disclose(sign)
	runtime.RevokeApp(sign.Token)
	deny(sign, signRev, http.StatusUnauthorized, "unauthenticated", true)
	rewrite(docs, docsRev, rotatedBinding)
	adminPost(providerDisconnect, url.Values{"provider": {shared.Provider}}, http.StatusSeeOther)
	deny(docs, docsRev, http.StatusServiceUnavailable, "provider_not_approved", true)
	assertRedacted(logs.String(), private...)
	assertRedacted(logs.String(), output)
	assertRedacted(logs.String(), appPrivate...)
}

// A token from a separate single-firm installation is unknown locally. This
// is not the known foreign-firm grant case covered by the lower-level tests.
func TestConfiguredServiceInstallationIsolation(t *testing.T) {
	const (
		desc   = "/v1/workflows/rewrite-selection/descriptor"
		run    = "/v1/workflows/rewrite-selection/runs"
		input  = "Please kindly reply by noon."
		output = "Please reply by noon."
	)
	route := SyntheticRoute{Provider: "openai", Model: "isolation-model", Route: "isolation-pinned-route"}
	type installation struct {
		firm, host, token, key string
		runtime                *SyntheticRuntime
		session                *http.Cookie
		calls                  int
	}
	installs := [2]installation{
		{firm: "synthetic-isolation-one", host: "isolation-one.example.test", token: "synthetic-isolation-one-token", key: "synthetic-isolation-one-key"},
		{firm: "synthetic-isolation-two", host: "isolation-two.example.test", token: "synthetic-isolation-two-token", key: "synthetic-isolation-two-key"},
	}
	var logs bytes.Buffer
	previous := log.Writer()
	log.SetOutput(&logs)
	t.Cleanup(func() { log.SetOutput(previous) })
	private := []string{input, installs[0].token, installs[1].token, installs[0].key, installs[1].key}
	for i := range installs {
		local := &installs[i]
		local.runtime, local.session = openConfiguredService(t, local.host, local.firm, SyntheticOptions{
			Apps: []SyntheticApp{{Token: local.token, Surface: "docs"}}, Routes: []SyntheticRoute{route},
			Rewrite: func(_ context.Context, _ SyntheticBinding, text string) (string, error) {
				local.calls++
				if text != input {
					t.Error("stub received the wrong selection")
				}
				return output, nil
			},
		})
		private = append(private, local.session.Value)
	}
	assertPrivate := func(text string, allowOutput bool) {
		t.Helper()
		for _, marker := range private {
			if strings.Contains(text, marker) {
				t.Fatal("installation isolation response or log exposed private fixture data")
			}
		}
		if !allowOutput && strings.Contains(text, output) {
			t.Fatal("rewrite appeared outside a successful run")
		}
	}
	request := func(local *installation, method, path, token, body string, session *http.Cookie, want int) *httptest.ResponseRecorder {
		t.Helper()
		res := configuredServiceRequest(local.runtime, local.host, method, path, token, body, session)
		assertPrivate(res.Body.String(), path == run && want == http.StatusOK)
		for _, values := range res.Header() {
			for _, value := range values {
				assertPrivate(value, false)
			}
		}
		if res.Code != want || (session == nil && res.Header().Get("Cache-Control") != "no-store") {
			t.Fatalf("%s: %s %s got HTTP %d, want %d (app responses must be no-store)", local.firm, method, path, res.Code, want)
		}
		return res
	}
	var revisions [2]string
	for i := range installs {
		local := &installs[i]
		post := func(path string, form url.Values, status int) {
			t.Helper()
			request(local, http.MethodPost, path, "", form.Encode(), local.session, status)
		}
		post(providerSave, url.Values{"provider": {route.Provider}, "key": {local.key}, "disclosure": {providerconn.DisclosureVersion}}, http.StatusSeeOther)
		ref := configuredConnectionRef(t, request(local, http.MethodGet, modelSettingsPath, "", "", local.session, http.StatusOK))
		post(modelSettingsPath, url.Values{"action": {"approve"}, "id": {"rewrite"}, "label": {"Synthetic provider"}, "connection": {ref}, "model": {route.Model}, "route": {route.Route}}, http.StatusOK)
		for _, action := range []string{"grant", "assign"} {
			post(modelSettingsPath, url.Values{"action": {action}, "id": {"rewrite"}, "surface": {"docs"}}, http.StatusOK)
		}
		var descriptor struct {
			Workflow string `json:"workflow"`
			Label    string `json:"provider_label"`
			Revision string `json:"policy_revision"`
		}
		decodeConfiguredWorkflow(t, request(local, http.MethodGet, desc, local.token, "", nil, http.StatusOK), &descriptor)
		if descriptor.Workflow != "rewrite-selection" || descriptor.Label != "Synthetic provider" || descriptor.Revision == "" || local.calls != 0 {
			t.Fatalf("%s: expected a valid descriptor without provider use", local.firm)
		}
		revisions[i] = descriptor.Revision
	}
	for i := range installs {
		local := &installs[i]
		var reply struct {
			Result struct {
				SuggestedText string `json:"suggested_text"`
			} `json:"result"`
		}
		decodeConfiguredWorkflow(t, request(local, http.MethodPost, run, local.token, configuredRunBody(t, revisions[i], input), nil, http.StatusOK), &reply)
		if reply.Result.SuggestedText != output || local.calls != 1 {
			t.Fatalf("%s: own token did not produce one typed rewrite", local.firm)
		}
	}
	for i := range installs {
		local, foreign := &installs[i], &installs[1-i]
		for _, attempt := range []struct{ method, path, body string }{
			{http.MethodGet, desc, ""},
			// Use the destination's current revision so a stale revision cannot mask missing auth.
			{http.MethodPost, run, configuredRunBody(t, revisions[i], input)},
		} {
			var reply struct {
				Error string `json:"error"`
			}
			decodeConfiguredWorkflow(t, request(local, attempt.method, attempt.path, foreign.token, attempt.body, nil, http.StatusUnauthorized), &reply)
			if reply.Error != "unauthenticated" || local.calls != 1 || foreign.calls != 1 {
				t.Fatal("foreign installation token was not denied before dispatch")
			}
		}
	}
	assertPrivate(logs.String(), false)
}
