// cutover-http-fixture is a synthetic loopback-only rehearsal service.
package main

import (
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"time"
)

const (
	appAddr        = "127.0.0.1:18081"
	dependencyAddr = "127.0.0.1:18082"
	appURL         = "http://" + appAddr
	dependencyURL  = "http://" + dependencyAddr + "/health"
	healthyBody    = "healthy\n"
	requestTimeout = time.Second
)

var client = &http.Client{
	Timeout:       requestTimeout,
	Transport:     &http.Transport{Proxy: nil},
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}

func responseAt(url string) (int, string, error) {
	response, err := client.Get(url)
	if err != nil {
		return 0, "", err
	}
	defer response.Body.Close()
	body, err := io.ReadAll(io.LimitReader(response.Body, int64(len(healthyBody)+1)))
	return response.StatusCode, string(body), err
}

func probe(url string) bool {
	status, body, err := responseAt(url)
	return err == nil && status == http.StatusOK && body == healthyBody
}

func readinessStatus() string {
	status, body, err := responseAt(appURL + "/ready")
	switch {
	case err == nil && status == http.StatusOK && body == healthyBody:
		return "ready\n"
	case err == nil && status == http.StatusServiceUnavailable && body == "":
		return "not-ready\n"
	default:
		return ""
	}
}

func appHandler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || (r.URL.Path != "/live" && r.URL.Path != "/ready") || r.URL.RawQuery != "" {
			http.NotFound(w, r)
			return
		}
		if r.URL.Path == "/ready" && !probe(dependencyURL) {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		io.WriteString(w, healthyBody)
	})
}

func dependencyHandler(healthy bool) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || r.URL.Path != "/health" || r.URL.RawQuery != "" {
			http.NotFound(w, r)
			return
		}
		if !healthy {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		io.WriteString(w, healthyBody)
	})
}

func server(handler http.Handler) *http.Server {
	return &http.Server{Handler: handler, ReadHeaderTimeout: requestTimeout, WriteTimeout: 2 * requestTimeout, ErrorLog: log.New(io.Discard, "", 0)}
}

func serve(healthy bool) error {
	app, err := net.Listen("tcp4", appAddr)
	if err != nil {
		return err
	}
	defer app.Close()
	dependency, err := net.Listen("tcp4", dependencyAddr)
	if err != nil {
		return err
	}
	defer dependency.Close()
	go server(dependencyHandler(healthy)).Serve(dependency)
	return server(appHandler()).Serve(app)
}

func main() {
	if len(os.Args) != 2 {
		os.Exit(2)
	}
	switch os.Args[1] {
	case "serve-healthy":
		if serve(true) != nil {
			os.Exit(1)
		}
	case "serve-unhealthy":
		if serve(false) != nil {
			os.Exit(1)
		}
	case "probe-live":
		if !probe(appURL + "/live") {
			os.Exit(1)
		}
	case "probe-ready":
		if !probe(appURL + "/ready") {
			os.Exit(1)
		}
	case "readiness-status":
		result := readinessStatus()
		if result == "" {
			os.Exit(1)
		}
		fmt.Print(result)
	case "identity":
		fmt.Print("cutover-http-fixture revision 1\n")
	default:
		os.Exit(2)
	}
}
