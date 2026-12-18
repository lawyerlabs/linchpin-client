package adminui

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/modeladmin"
	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui/internal/providerconn"
)

type runtimeBody struct {
	io.Reader
	before func()
}

func (b *runtimeBody) Read(p []byte) (int, error) {
	if before := b.before; before != nil {
		b.before = nil
		before()
	}
	return b.Reader.Read(p)
}

func TestSyntheticRuntimeMux(t *testing.T) {
	const host = "runtime.example.test"
	const origin = "https://" + host + ":9443"
	f := &recoveryFixture{t: t, cfg: Config{Origin: origin, RPID: host, Firm: "synthetic-runtime", StateDir: t.TempDir(), LocalTest: true}}
	if err := os.Chmod(f.cfg.StateDir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := Initialize(f.cfg); err != nil {
		t.Fatal(err)
	}
	f.reopen()
	key, handle := f.enrollFirst()
	plainSession := f.login(key, handle)
	f.call("GET", modeladmin.Path, origin, nil, 404, plainSession)
	f.call("GET", "/v1/workflows/rewrite-selection/descriptor", origin, nil, 404, plainSession)
	enableProviderFixture(t, f)
	if err := f.c.Close(); err != nil {
		t.Fatal(err)
	}
	var calls []SyntheticBinding
	var duringTest func()
	testOutcome := modeladmin.CompletionVerified
	var testFailure error
	failRewrite := false
	runtime, err := OpenSyntheticRuntime(f.cfg, SyntheticOptions{
		Apps:   []SyntheticApp{{Token: "synthetic-docs", Surface: "docs"}},
		Routes: []SyntheticRoute{{Provider: "openai", Model: "test-model", Route: "test-route"}},
		Rewrite: func(_ context.Context, b SyntheticBinding, text string) (string, error) {
			calls = append(calls, b)
			if failRewrite {
				return "", errors.New("synthetic-provider-failure-detail")
			}
			return "Reply today.", nil
		},
		Test: func(_ context.Context, b SyntheticBinding, text string) (modeladmin.TestResult, error) {
			calls = append(calls, b)
			if text != modeladmin.SyntheticText {
				t.Fatal("non-synthetic test input")
			}
			if duringTest != nil {
				duringTest()
			}
			return testOutcome, testFailure
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = runtime.Close() })
	f.c = runtime.Console
	session := f.login(key, handle)
	request := func(method, path, source, token, body string, cookie *http.Cookie, want int) *httptest.ResponseRecorder {
		t.Helper()
		req := httptest.NewRequest(method, origin+path, strings.NewReader(body))
		req.TLS.ServerName = host
		req.RemoteAddr = "127.0.0.1:5000"
		req.Header.Set("Origin", source)
		req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		if cookie != nil {
			req.AddCookie(cookie)
		}
		if token != "" {
			req.Header.Set("Authorization", "Bearer "+token)
		}
		res := httptest.NewRecorder()
		runtime.ServeHTTP(res, req)
		if res.Code != want {
			t.Fatalf("%s %s: got %d want %d: %s", method, path, res.Code, want, res.Body)
		}
		return res
	}
	now := time.Unix(100, 0)
	authority := &fixtureReadAuthority{now: now, grants: map[string]fixtureReadGrant{
		"model-tester":    {actor: AIActor{Firm: f.cfg.Firm, User: "synthetic-staff", Session: "test-session"}, canTest: true, expires: now.Add(time.Minute)},
		"test-expired":    {actor: AIActor{Firm: f.cfg.Firm, User: "synthetic-staff", Session: "expired-test-session"}, canTest: true, expires: now},
		"test-other":      {actor: AIActor{Firm: "other-firm", User: "synthetic-staff", Session: "other-test-session"}, canTest: true, expires: now.Add(time.Minute)},
		"model-reader":    {actor: AIActor{Firm: f.cfg.Firm, User: "synthetic-staff", Session: "model-session"}, read: ReadAIModels, expires: now.Add(time.Minute)},
		"model-expired":   {actor: AIActor{Firm: f.cfg.Firm, User: "synthetic-staff", Session: "expired-model-session"}, read: ReadAIModels, expires: now},
		"model-other":     {actor: AIActor{Firm: "other-firm", User: "synthetic-staff", Session: "other-model-session"}, read: ReadAIModels, expires: now.Add(time.Minute)},
		"activity-reader": {actor: AIActor{Firm: f.cfg.Firm, User: "synthetic-staff", Session: "synthetic-session"}, read: ReadAIActivity, expires: now.Add(time.Minute)},
	}}
	if handler, err := runtime.SharedReads(nil); err == nil || handler != nil {
		t.Fatal("borrowed handler opened without shared Auth")
	}
	borrowed, err := runtime.SharedReads(authority)
	if err != nil {
		t.Fatal(err)
	}
	server := httptest.NewTLSServer(borrowed)
	defer server.Close()
	readBorrowed := func(method, path, credential string, want int) string {
		t.Helper()
		req, err := http.NewRequest(method, server.URL+path, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.AddCookie(session)
		if credential != "" {
			req.Header.Set("Authorization", "Bearer "+credential)
		}
		resp, err := server.Client().Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		if resp.StatusCode != want {
			t.Fatalf("borrowed %s: got HTTP %d, want %d", path, resp.StatusCode, want)
		}
		body, err := io.ReadAll(resp.Body)
		if err != nil {
			t.Fatal(err)
		}
		return string(body)
	}
	type modelView struct {
		Synthetic bool `json:"synthetic"`
		Catalog   []struct {
			ID    string `json:"id"`
			Label string `json:"label"`
			Model string `json:"model"`
		} `json:"catalog"`
		Surfaces []struct {
			ID         string   `json:"id"`
			Granted    []string `json:"granted"`
			Assignment *struct {
				ModelID             string `json:"model_id"`
				ConnectionAvailable bool   `json:"connection_available"`
			} `json:"assignment"`
		} `json:"surfaces"`
	}
	modelState := func() modelView {
		t.Helper()
		body := readBorrowed(http.MethodGet, SharedModelsPath, "model-reader", http.StatusOK)
		for _, binding := range calls {
			if strings.Contains(body, binding.Connection) || strings.Contains(body, binding.Generation) {
				t.Fatal("model configuration exposed the provider connection binding")
			}
		}
		var view modelView
		decoder := json.NewDecoder(strings.NewReader(body))
		decoder.DisallowUnknownFields()
		if err := decoder.Decode(&view); err != nil {
			t.Fatal(err)
		}
		if !view.Synthetic || view.Catalog == nil || len(view.Surfaces) != 1 || view.Surfaces[0].ID != "docs" || view.Surfaces[0].Granted == nil {
			t.Fatal("model view did not retain the synthetic configuration shape")
		}
		return view
	}
	for credential, status := range map[string]int{
		"": http.StatusUnauthorized, "synthetic-docs": http.StatusUnauthorized,
		"activity-reader": http.StatusForbidden, "model-expired": http.StatusForbidden, "model-other": http.StatusForbidden,
	} {
		readBorrowed(http.MethodGet, SharedModelsPath, credential, status)
	}
	readBorrowed(http.MethodGet, SharedActivityPath, "model-reader", http.StatusForbidden)
	if empty := modelState(); len(empty.Catalog) != 0 || empty.Surfaces[0].Assignment != nil {
		t.Fatal("empty policy reported an approval or assignment")
	}
	const desc = "/v1/workflows/rewrite-selection/descriptor"
	const run = "/v1/workflows/rewrite-selection/runs"
	const token = "synthetic-docs"
	for _, bad := range []struct{ host, sni string }{
		{"other.example.test:9443", host}, {host + ":9443", "other.example.test"}, {host + ":9443", ""},
	} {
		r := httptest.NewRequest("GET", origin+modeladmin.Path, nil)
		r.Host, r.TLS.ServerName, r.RemoteAddr = bad.host, bad.sni, "127.0.0.1:5000"
		r.AddCookie(session)
		w := httptest.NewRecorder()
		runtime.ServeHTTP(w, r)
		if w.Code != 421 {
			t.Fatalf("unexpected response for wrong HTTPS authority: %d", w.Code)
		}
	}
	request("GET", modeladmin.Path, "", token, "", nil, 401)
	request("GET", desc, "", "", "", session, 401)
	request("GET", desc, "", token, "", nil, 503)
	providerSaveForm := url.Values{"provider": {"openai"}, "key": {"synthetic-old-key"}, "disclosure": {providerconn.DisclosureVersion}}
	request("POST", providerSave, origin, "", providerSaveForm.Encode(), session, 303)
	const deniedBody = `{"policy_revision":"no-current-approval","input":{"text":"Reply soon today.","goal":"make-concise"}}`
	request("POST", run, "", token, deniedBody, nil, 503)
	if len(calls) != 0 {
		t.Fatal("connection alone admitted a workflow run")
	}
	page := request("GET", modeladmin.Path, "", "", "", session, 200)
	match := regexp.MustCompile(`<option value="([A-Za-z0-9_-]+)">OpenAI</option>`).FindStringSubmatch(page.Body.String())
	if len(match) != 2 || strings.Contains(page.Body.String(), "synthetic-old-key") {
		t.Fatal("expected only safe provider connection option")
	}
	form := url.Values{"connection": {match[1]}, "model": {"test-model"}, "route": {"test-route"}, "action": {"test"}}
	request("POST", modeladmin.Path, "https://wrong.example.com", "", form.Encode(), session, 403)
	request("POST", modeladmin.Path, "", "", form.Encode(), session, 403)
	duplicate := httptest.NewRequest("POST", origin+modeladmin.Path, strings.NewReader(form.Encode()))
	duplicate.TLS.ServerName, duplicate.RemoteAddr = host, "127.0.0.1:5000"
	duplicate.Header["Origin"] = []string{origin, origin}
	duplicate.AddCookie(session)
	w := httptest.NewRecorder()
	runtime.ServeHTTP(w, duplicate)
	if w.Code != 403 || len(calls) != 0 {
		t.Fatalf("duplicate Origin was not rejected before the operation: %d", w.Code)
	}
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 200)
	request("GET", desc, "", token, "", nil, 503)
	form.Set("action", "approve")
	form.Set("id", "model")
	form.Set("label", "Synthetic provider")
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 200)
	form = url.Values{"id": {"model"}, "surface": {"docs"}, "action": {"assign"}}
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 409)
	form.Set("action", "grant")
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 200)
	if granted := modelState().Surfaces[0]; len(granted.Granted) != 1 || granted.Granted[0] != "model" || granted.Assignment != nil {
		t.Fatal("a surface grant was treated as a workflow assignment")
	}
	request("GET", desc, "", token, "", nil, 503)
	request("POST", run, "", token, deniedBody, nil, 503)
	if len(calls) != 1 {
		t.Fatal("grant without assignment admitted a workflow run")
	}
	form.Set("action", "assign")
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 200)
	readBorrowed(http.MethodPost, SharedModelsPath, "model-reader", http.StatusMethodNotAllowed)
	if assigned := modelState().Surfaces[0].Assignment; assigned == nil || assigned.ModelID != "model" || !assigned.ConnectionAvailable {
		t.Fatal("the model read did not show the assigned, connected model")
	}
	revision := func() string {
		var d struct {
			Revision string `json:"policy_revision"`
		}
		result := request("GET", desc, "", token, "", nil, 200)
		if err := json.Unmarshal(result.Body.Bytes(), &d); err != nil || d.Revision == "" {
			t.Fatal("missing disclosure")
		}
		return d.Revision
	}
	body := func(rev string) string {
		return `{"policy_revision":"` + rev + `","input":{"text":"Reply soon today.","goal":"make-concise"}}`
	}
	beforeUnassign := revision()
	removed := request("POST", modeladmin.Path, origin, "", "action=unassign&surface=docs", session, 200).Body.String()
	if !strings.Contains(removed, "Granted models: model") || !strings.Contains(removed, "No workflow assigned") {
		t.Fatal("removing the assignment did not preserve the grant")
	}
	request("POST", run, "", token, body(beforeUnassign), nil, 503)
	if len(calls) != 1 {
		t.Fatal("revoked assignment admitted a workflow run")
	}
	request("POST", modeladmin.Path, origin, "", form.Encode(), session, 200)
	first := revision()
	request("POST", run, "", token, body(beforeUnassign), nil, 409)
	request("POST", run, "", token, body(first), nil, 200)
	settings := request("GET", modeladmin.Path, "", "", "", session, 200).Body.String()
	if len(calls) != 2 || !strings.Contains(settings, "Rewrite selection: model") || strings.Contains(settings, calls[1].Generation) || strings.Contains(settings, "synthetic-old-key") {
		t.Fatal("settings omitted effective assignment or exposed binding internals")
	}
	testForm := url.Values{"connection": {match[1]}, "model": {"test-model"}, "route": {"test-route"}, "action": {"test"}}
	assertStaleTest := func(change func(), previousCalls int) {
		t.Helper()
		duringTest = change
		res := request("POST", modeladmin.Path, origin, "", testForm.Encode(), session, 409)
		duringTest = nil
		if text := res.Body.String(); !strings.Contains(text, "Connection changed during the test. The earlier result was discarded and the test was not retried.") || strings.Contains(text, "Simulated completion.") || len(calls) != previousCalls+1 {
			t.Fatal("expected one test call with no current verification or retry")
		}
	}
	providerSaveForm.Set("key", "synthetic-rotated-key")
	assertStaleTest(func() { request("POST", providerSave, origin, "", providerSaveForm.Encode(), session, 303) }, 2)
	request("POST", run, "", token, body(first), nil, 409)
	second := revision()
	failRewrite = true
	request("POST", run, "", token, body(second), nil, 502)
	failRewrite = false
	paused := &runtimeBody{Reader: strings.NewReader("action=revoke&id=model"), before: func() {
		request("POST", "/auth/logout", origin, "", "", session, 303)
	}}
	mutation := httptest.NewRequest("POST", origin+modeladmin.Path, paused)
	mutation.TLS.ServerName, mutation.RemoteAddr = host, "127.0.0.1:5000"
	mutation.Header.Set("Origin", origin)
	mutation.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	mutation.AddCookie(session)
	w = httptest.NewRecorder()
	runtime.ServeHTTP(w, mutation)
	if w.Code != 401 || revision() != second {
		t.Fatal("logout after preflight did not block catalog mutation")
	}
	session = f.login(key, handle)
	if len(calls) != 4 || calls[0].Generation != calls[1].Generation || calls[1].Generation != calls[2].Generation || calls[2].Generation == calls[3].Generation || calls[0].Connection != calls[3].Connection {
		t.Fatalf("incorrect binding or zero-call denial: %v", calls)
	}
	duringTest = func() { request("POST", "/auth/logout", origin, "", "", session, 303) }
	res := request("POST", modeladmin.Path, origin, "", testForm.Encode(), session, 401)
	if strings.Contains(res.Body.String(), "Simulated completion.") || len(calls) != 5 {
		t.Fatal("not an admitted, undisclosed test")
	}
	session = f.login(key, handle)
	assertStaleTest(func() {
		request("POST", providerDisconnect, origin, "", url.Values{"provider": {"openai"}}.Encode(), session, 303)
	}, 5)
	settings = request("GET", modeladmin.Path, "", "", "", session, 200).Body.String()
	if !strings.Contains(settings, "Rewrite selection: model (assigned but unavailable)") || strings.Contains(settings, "No workflow assigned") || strings.Contains(settings, calls[5].Generation) {
		t.Fatal("unavailable assignment was concealed or exposed binding internals")
	}
	if assigned := modelState().Surfaces[0].Assignment; assigned == nil || assigned.ModelID != "model" || assigned.ConnectionAvailable {
		t.Fatal("a disconnected model was omitted or reported available")
	}
	if *nativeActivityProbe != "" {
		runNativeAIProbeTLS(t, borrowed, "models-disconnected")
	}
	request("POST", run, "", token, body(second), nil, 503)
	if len(calls) != 6 {
		t.Fatal("denied workflow called provider")
	}
	request("POST", providerSave, origin, "", providerSaveForm.Encode(), session, 303)
	page = request("GET", modeladmin.Path, "", "", "", session, 200)
	newRef := regexp.MustCompile(`<option value="([A-Za-z0-9_-]+)">OpenAI</option>`).FindStringSubmatch(page.Body.String())
	if len(newRef) != 2 || newRef[1] == match[1] {
		t.Fatal("reconnected provider reused the revoked reference")
	}
	if !strings.Contains(page.Body.String(), "Rewrite selection: model (assigned but unavailable)") {
		t.Fatal("new reference silently reactivated the old assignment")
	}
	request("GET", desc, "", token, "", nil, 503)
	testForm.Set("connection", newRef[1])
	newApproval := url.Values{"action": {"approve"}, "id": {"fresh"}, "label": {"Synthetic provider"}, "connection": {newRef[1]}, "model": {"test-model"}, "route": {"test-route"}}
	request("POST", modeladmin.Path, origin, "", newApproval.Encode(), session, 200)
	freshAccess := url.Values{"action": {"grant"}, "id": {"fresh"}, "surface": {"docs"}}
	request("POST", modeladmin.Path, origin, "", freshAccess.Encode(), session, 200)
	freshAccess.Set("action", "assign")
	request("POST", modeladmin.Path, origin, "", freshAccess.Encode(), session, 200)
	beforeFault := revision()
	settings = request("GET", modeladmin.Path, "", "", "", session, 200).Body.String()
	if beforeFault == second || !strings.Contains(settings, "Rewrite selection: fresh") || strings.Contains(settings, "assigned but unavailable") {
		t.Fatal("new assignment failed to activate with a fresh revision")
	}
	request("POST", run, "", token, body(second), nil, 409)
	request("POST", run, "", token, body(beforeFault), nil, 200)
	if len(calls) != 7 || calls[6].Connection != newRef[1] {
		t.Fatal("expected one new dispatch on the explicitly assigned binding")
	}
	readBorrowed(http.MethodGet, SharedActivityPath, "", http.StatusUnauthorized)
	readBorrowed(http.MethodGet, SharedActivityPath, token, http.StatusUnauthorized)
	readBorrowed(http.MethodGet, SharedActivityPath, "activity-reader", http.StatusOK)
	if *nativeActivityProbe != "" {
		runNativeAIProbeTLS(t, borrowed, "models-connected")
	}
	if handler, err := runtime.SharedModelTests(nil); err == nil || handler != nil {
		t.Fatal("synthetic tests opened without staff authority")
	}
	testHandler, err := runtime.SharedModelTests(authority)
	if err != nil {
		t.Fatal(err)
	}
	testServer := httptest.NewTLSServer(testHandler)
	defer testServer.Close()
	testModel := func(token, body string, expected int) string {
		t.Helper()
		req, err := http.NewRequest(http.MethodPost, testServer.URL+SharedModelTestPath, strings.NewReader(body))
		if err != nil {
			t.Fatal(err)
		}
		req.AddCookie(session)
		req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
		if token != "" {
			req.Header.Set("Authorization", "Bearer "+token)
		}
		resp, err := testServer.Client().Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		if resp.StatusCode != expected || resp.Header.Get("Cache-Control") != "no-store" {
			t.Fatalf("synthetic model test: got HTTP %d, want %d with no-store", resp.StatusCode, expected)
		}
		data, err := io.ReadAll(resp.Body)
		if err != nil {
			t.Fatal(err)
		}
		return strings.TrimSpace(string(data))
	}
	testCalls := len(calls)
	for credential, status := range map[string]int{
		"": 401, "activity-reader": 403, "model-reader": 403, "test-expired": 403, "test-other": 403,
	} {
		testModel(credential, "model_id=fresh", status)
	}
	testModel("model-tester", "model_id=fresh&model_id=model", 400)
	testModel("model-tester", "model_id=fresh&text=forbidden", 400)
	testModel("model-tester", "model_id="+strings.Repeat("a", 4096), 400)
	if outcome := testModel("model-tester", "model_id=not-approved", 409); outcome != `{"synthetic":true,"outcome":"target_unavailable"}` {
		t.Fatal("an unavailable target must have a distinct outcome")
	}
	if len(calls) != testCalls {
		t.Fatal("a refused model test invoked the stub")
	}
	readBorrowed(http.MethodGet, SharedModelsPath, "model-tester", http.StatusForbidden)
	policyBeforeTest := readBorrowed(http.MethodGet, SharedModelsPath, "model-reader", http.StatusOK)
	duringTest = func() {
		if !runtime.gate.TryLock() {
			t.Fatal("the stub ran under the workflow admission gate")
		}
		defer runtime.gate.Unlock()
		if !runtime.mu.TryLock() {
			t.Fatal("the stub ran under the console mutex")
		}
		runtime.mu.Unlock()
	}
	if outcome := testModel("model-tester", "model_id=fresh", 200); outcome != `{"synthetic":true,"outcome":"simulated_completion"}` {
		t.Fatal("model test did not return only the simulated outcome")
	}
	duringTest = nil
	testOutcome = modeladmin.AccessVerified
	if outcome := testModel("model-tester", "model_id=fresh", 502); outcome != `{"synthetic":true,"outcome":"simulated_access_only"}` {
		t.Fatal("access only was reported as a completion")
	}
	testOutcome, testFailure = modeladmin.CompletionVerified, errors.New("synthetic detail must not be returned")
	if outcome := testModel("model-tester", "model_id=fresh", 502); outcome != `{"synthetic":true,"outcome":"simulation_failed"}` {
		t.Fatal("a failed simulation was reported as success or disclosed raw error details")
	}
	testFailure = nil
	if policyAfterTest := readBorrowed(http.MethodGet, SharedModelsPath, "model-reader", http.StatusOK); policyAfterTest != policyBeforeTest {
		t.Fatal("testing changed the catalog, grants, or assignment")
	}
	duringTest = func() {
		providerSaveForm.Set("key", "synthetic-new-generation")
		request("POST", providerSave, origin, "", providerSaveForm.Encode(), session, 303)
	}
	if outcome := testModel("model-tester", "model_id=fresh", 409); outcome != `{"synthetic":true,"outcome":"stale_result"}` {
		t.Fatal("a stale binding must discard the simulated result")
	}
	duringTest = func() {
		request("POST", modeladmin.Path, origin, "", "action=revoke&id=fresh", session, 200)
		request("POST", modeladmin.Path, origin, "", newApproval.Encode(), session, 200)
	}
	if outcome := testModel("model-tester", "model_id=fresh", 409); outcome != `{"synthetic":true,"outcome":"stale_result"}` {
		t.Fatal("a stale binding must discard the simulated result")
	}
	if *nativeActivityProbe != "" {
		mux := http.NewServeMux()
		mux.Handle(SharedModelsPath, borrowed)
		mux.Handle(SharedModelTestPath, testHandler)
		beforeProbe := len(calls)
		runNativeAIProbeTLS(t, mux, "model-test-stale")
		duringTest = nil
		runNativeAIProbeTLS(t, mux, "model-test")
		if len(calls) != beforeProbe+3 {
			t.Fatal("native model tests did not run exactly once per admitted action")
		}
		testCalls += 3
	}
	duringTest = func() {
		authority.mu.Lock()
		authority.unavailable = true
		authority.mu.Unlock()
	}
	if *nativeActivityProbe != "" {
		runNativeAIProbeTLS(t, testHandler, "model-test-authority-unavailable")
	} else if outcome := testModel("model-tester", "model_id=fresh", http.StatusServiceUnavailable); outcome != "model test unavailable" {
		t.Fatal("authority outage exposed an outcome from the in-flight model test")
	}
	authority.mu.Lock()
	authority.unavailable = false
	authority.mu.Unlock()
	duringTest = nil
	if outcome := testModel("model-tester", "model_id=fresh", http.StatusOK); outcome != `{"synthetic":true,"outcome":"simulated_completion"}` {
		t.Fatal("explicit model test retry failed after the authority recovered")
	}
	testCalls += 2
	duringTest = func() {
		authority.mu.Lock()
		grant := authority.grants["model-tester"]
		grant.revoked = true
		authority.grants["model-tester"] = grant
		authority.mu.Unlock()
	}
	testModel("model-tester", "model_id=fresh", 403)
	duringTest = nil
	testModel("model-tester", "model_id=fresh", 403)
	if len(calls) != testCalls+6 {
		t.Fatal("the authorized stub ran more or fewer times than admitted")
	}
	liveActivity := readBorrowed(http.MethodGet, SharedActivityPath, "activity-reader", http.StatusOK)
	authority.mu.Lock()
	modelGrant := authority.grants["model-reader"]
	modelGrant.revoked = true
	authority.grants["model-reader"] = modelGrant
	authority.mu.Unlock()
	readBorrowed(http.MethodGet, SharedModelsPath, "model-reader", http.StatusForbidden)
	duringTest = func() {
		path := filepath.Join(f.cfg.StateDir, markerFile)
		if err := os.Rename(path, path+".saved"); err != nil {
			t.Fatal(err)
		}
		if err := os.Mkdir(path, 0700); err != nil {
			t.Fatal(err)
		}
		unlock := f.c.lockAdmission()
		defer unlock()
		if err := f.c.saveMarker(f.c.marker); err == nil {
			t.Fatal("expected an admin-state persistence fault")
		}
	}
	res = request("POST", modeladmin.Path, origin, "", testForm.Encode(), session, 503)
	if strings.Contains(res.Body.String(), "Simulated completion.") || len(calls) != testCalls+7 {
		t.Fatal("persistence fault did not suppress the admitted result")
	}
	request("GET", modeladmin.Path, "", "", "", session, 503)
	request("POST", run, "", token, body(beforeFault), nil, 503)
	runtime.RevokeApp(token)
	request("GET", desc, "", token, "", nil, 401)
	if len(calls) != testCalls+7 {
		t.Fatal("denied workflow called provider")
	}

	readBorrowed(http.MethodGet, SharedActivityPath, "activity-reader", http.StatusServiceUnavailable)
	if err := runtime.Close(); err != nil {
		t.Fatal(err)
	}
	readBorrowed(http.MethodGet, SharedActivityPath, "activity-reader", http.StatusServiceUnavailable)
	// Restore the marker displaced by the deliberate persistence fault above.
	path := filepath.Join(f.cfg.StateDir, markerFile)
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(path+".saved", path); err != nil {
		t.Fatal(err)
	}
	reads, err := OpenSharedAIReads(AIInstallation{
		StateDir: f.cfg.StateDir, ProviderKeyFile: f.cfg.ProviderKeyFile,
		Firm: f.cfg.Firm, Origin: f.cfg.Origin, LegacyRPID: f.cfg.RPID,
	}, authority)
	if err != nil {
		t.Fatal(err)
	}
	defer reads.Close()
	read := httptest.NewRequest(http.MethodGet, origin+SharedActivityPath, nil)
	read.Header.Set("Authorization", "Bearer activity-reader")
	w = httptest.NewRecorder()
	reads.ServeHTTP(w, read)
	if w.Code != http.StatusOK {
		t.Fatalf("activity after restart: got HTTP %d", w.Code)
	}
	if w.Body.String() != liveActivity {
		t.Fatal("the activity read changed after restart")
	}
	var activity struct {
		Events        []activityEvent `json:"events"`
		SyntheticRuns []struct {
			At        time.Time `json:"at"`
			Provider  string    `json:"provider"`
			Succeeded *bool     `json:"succeeded"`
		} `json:"synthetic_runs"`
	}
	decoder := json.NewDecoder(w.Body)
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&activity); err != nil {
		t.Fatal(err)
	}
	if len(activity.Events) == 0 || activity.Events[0].Action != "connect" || activity.Events[len(activity.Events)-1].Action != "rotate" {
		t.Fatal("recording outcomes discarded provider lifecycle history")
	}
	want := []bool{true, false, true}
	if len(activity.SyntheticRuns) != len(want) {
		t.Fatalf("expected only admitted rewrite outcomes, got %d", len(activity.SyntheticRuns))
	}
	for i, event := range activity.SyntheticRuns {
		if event.At.IsZero() || event.Provider != "openai" || event.Succeeded == nil || *event.Succeeded != want[i] {
			t.Fatalf("unexpected retained outcome at index %d", i)
		}
	}
}
