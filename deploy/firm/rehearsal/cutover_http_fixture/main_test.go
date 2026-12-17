package main

import (
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"testing"
	"time"
)

func TestIdentityCommand(t *testing.T) {
	cmd := exec.Command(os.Args[0], "-test.run=TestIdentityHelper")
	cmd.Env = append(os.Environ(), "FIXTURE_IDENTITY_HELPER=1")
	out, err := cmd.Output()
	if err != nil || string(out) != "cutover-http-fixture revision 1\n" {
		t.Fatalf("identity output %q, error %v", out, err)
	}
}

func TestIdentityHelper(t *testing.T) {
	if os.Getenv("FIXTURE_IDENTITY_HELPER") != "1" {
		return
	}
	os.Args = []string{"fixture", "identity"}
	main()
	os.Exit(0)
}

func TestReadinessDependsOnSecondListener(t *testing.T) {
	app, err := net.Listen("tcp4", appAddr)
	if err != nil {
		t.Fatal(err)
	}
	defer app.Close()
	server := &http.Server{Handler: appHandler()}
	go server.Serve(app)
	defer server.Close()
	if !probe(appURL + "/live") {
		t.Fatal("liveness failed without dependency")
	}
	if probe(appURL + "/ready") {
		t.Fatal("readiness passed without dependency")
	}
	dep, err := net.Listen("tcp4", dependencyAddr)
	if err != nil {
		t.Fatal(err)
	}
	defer dep.Close()
	dependency := &http.Server{Handler: dependencyHandler(false)}
	go dependency.Serve(dep)
	if probe(appURL+"/ready") || readinessStatus() != "not-ready\n" {
		t.Fatal("readiness did not report the dependency's negative result")
	}
	if !probe(appURL + "/live") {
		t.Fatal("liveness failed with unhealthy dependency")
	}
	dependency.Close()
	dep, err = net.Listen("tcp4", dependencyAddr)
	if err != nil {
		t.Fatal(err)
	}
	defer dep.Close()
	dependency = &http.Server{Handler: dependencyHandler(true)}
	go dependency.Serve(dep)
	defer dependency.Close()
	if !probe(appURL+"/ready") || readinessStatus() != "ready\n" {
		t.Fatal("readiness failed with healthy dependency")
	}
}

func TestProbeRejectsUnexpectedResponses(t *testing.T) {
	for _, tc := range []struct {
		name    string
		handler http.HandlerFunc
	}{
		{"redirect", func(w http.ResponseWriter, r *http.Request) {
			if r.URL.Path == "/ok" {
				io.WriteString(w, healthyBody)
				return
			}
			http.Redirect(w, r, "/ok", http.StatusFound)
		}},
		{"wrong status", func(w http.ResponseWriter, r *http.Request) {
			w.WriteHeader(http.StatusServiceUnavailable)
			io.WriteString(w, healthyBody)
		}},
		{"extra body", func(w http.ResponseWriter, r *http.Request) { io.WriteString(w, healthyBody+"extra") }},
		{"timeout", func(w http.ResponseWriter, r *http.Request) {
			time.Sleep(2 * requestTimeout)
			io.WriteString(w, healthyBody)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			l, err := net.Listen("tcp4", dependencyAddr)
			if err != nil {
				t.Fatal(err)
			}
			s := &http.Server{Handler: tc.handler}
			go s.Serve(l)
			defer s.Close()
			if probe(dependencyURL) {
				t.Fatal("unexpected response accepted")
			}
		})
	}
}
