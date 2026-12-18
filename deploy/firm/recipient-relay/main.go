// Recipient relay: a deliberately narrow boundary in front of Share's recipient listener.
package main

import (
	"errors"
	"flag"
	"log"
	"net"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"strconv"
	"strings"
	"time"
)

func parseUpstream(raw string) (*url.URL, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "http" || u.User != nil || u.Path != "" || u.RawQuery != "" || u.ForceQuery || strings.Contains(raw, "#") {
		return nil, errors.New("upstream must be an http origin with a private IPv4 address and port")
	}
	host, port, err := net.SplitHostPort(u.Host)
	if err != nil {
		return nil, errors.New("upstream must have an explicit address and port")
	}
	ip, err := netip.ParseAddr(host)
	if err != nil || !ip.Is4() || !ip.IsPrivate() {
		return nil, errors.New("upstream must use a private IPv4 address")
	}
	n, err := strconv.Atoi(port)
	if err != nil || n < 1 || n > 65535 {
		return nil, errors.New("invalid upstream port")
	}
	return u, nil
}

func segment(s string) bool {
	if s == "" {
		return false
	}
	for _, c := range s {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-' || c == '_') {
			return false
		}
	}
	return true
}

func allowed(r *http.Request) bool {
	// Reject all escaped paths, including alternate encodings of ordinary characters.
	if r.URL.RawPath != "" || strings.Contains(r.RequestURI, "%") || r.URL.RawQuery != "" || r.URL.ForceQuery {
		return false
	}
	p := strings.Split(r.URL.Path, "/")
	if r.Method == http.MethodGet {
		if r.URL.Path == "/assets/boot.js" || r.URL.Path == "/assets/style.css" || r.URL.Path == "/assets/viewer.js" || r.URL.Path == "/assets/viewer_bg.wasm" {
			return true
		}
		if len(p) == 3 && p[1] == "s" && segment(p[2]) {
			return true
		}
		if len(p) != 6 || p[1] != "v1" || p[2] != "shares" || !segment(p[3]) || p[4] != "objects" || p[5] == "" {
			return false
		}
		for _, c := range p[5] {
			if c < '0' || c > '9' {
				return false
			}
		}
		return true
	}
	return r.Method == http.MethodPost && len(p) == 5 && p[1] == "v1" && p[2] == "shares" && segment(p[3]) && (p[4] == "info" || p[4] == "claim" || p[4] == "complete")
}

func newRelay(target *url.URL) http.Handler {
	proxy := &httputil.ReverseProxy{
		Rewrite: func(pr *httputil.ProxyRequest) {
			pr.SetURL(target)
			pr.Out.Host = target.Host
			pr.Out.Header = make(http.Header)
			for _, name := range []string{"Accept", "Content-Type", "Range", "If-Range"} {
				for _, value := range pr.In.Header.Values(name) {
					pr.Out.Header.Add(name, value)
				}
			}
			// Only the recipient claim scheme may cross the boundary; never Bearer credentials.
			if values := pr.In.Header.Values("Authorization"); len(values) == 1 && strings.HasPrefix(values[0], "Claim ") {
				pr.Out.Header.Set("Authorization", values[0])
			}
		},
		Transport: &http.Transport{Proxy: nil, DialContext: (&net.Dialer{Timeout: 5 * time.Second}).DialContext, ResponseHeaderTimeout: 30 * time.Second},
		ErrorHandler: func(w http.ResponseWriter, _ *http.Request, _ error) {
			http.Error(w, "recipient service unavailable", http.StatusBadGateway)
		},
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !allowed(r) {
			http.NotFound(w, r)
			return
		}
		proxy.ServeHTTP(w, r)
	})
}

func main() {
	upstream := flag.String("upstream", "", "fixed recipient-only Share private IPv4 origin")
	port := flag.Int("port", 0, "IPv4 loopback listening port")
	flag.Parse()
	target, err := parseUpstream(*upstream)
	if err != nil || *port < 1 || *port > 65535 || flag.NArg() != 0 {
		log.Fatal("provide --upstream http://PRIVATE_IPV4:PORT and --port 1..65535")
	}
	srv := &http.Server{Addr: net.JoinHostPort("127.0.0.1", strconv.Itoa(*port)), Handler: newRelay(target), ReadHeaderTimeout: 10 * time.Second}
	if err := srv.ListenAndServe(); err != nil {
		log.Fatal("relay stopped: ", err)
	}
}
