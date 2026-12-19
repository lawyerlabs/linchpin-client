//go:build linux

// ai-admin runs the standalone HTTPS admin console.
package main

import (
	"crypto/tls"
	"crypto/x509"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"net/url"
	"os"
	"time"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui"
	"golang.org/x/sys/unix"
)

func main() {
	if len(os.Args) < 2 || (os.Args[1] != "serve" && os.Args[1] != "issue-code" && os.Args[1] != "init" && os.Args[1] != "init-providers") {
		log.Fatal("usage: ai-admin {init|issue-code|init-providers|serve} [flags]")
	}
	command := os.Args[1]
	flags := flag.NewFlagSet(command, flag.ExitOnError)
	var cfg adminui.Config
	flags.StringVar(&cfg.Origin, "origin", "", "canonical browser HTTPS origin")
	flags.StringVar(&cfg.RPID, "rp-id", "", "DNS hostname from the origin")
	flags.StringVar(&cfg.Firm, "firm", "", "deployment firm identifier")
	flags.StringVar(&cfg.StateDir, "state-dir", "", "absolute path of private local state directory")
	flags.BoolVar(&cfg.LocalTest, "local-test", false, "synthetic loopback-only HTTPS mode on a .test hostname")
	dedicated := flags.Bool("dedicated-host", false, "confirm no other HTTPS service uses this DNS hostname on any port")
	var addr, cert, key, syntheticConfig string
	var recoverAdmin, armOpenRouter bool
	var openRouterTest adminui.OpenRouterTestConfig
	if command == "serve" || command == "init-providers" {
		flags.StringVar(&cfg.ProviderKeyFile, "provider-key-file", "", "absolute path of the private 32-byte provider storage key file")
	}
	if command == "serve" {
		flags.BoolVar(&armOpenRouter, "arm-openrouter-test", false, "confirm approval, ZDR-only settings, and the $0.01 credential ceiling; arm one synthetic completion for 10 minutes")
		flags.StringVar(&openRouterTest.Model, "openrouter-test-model", "", "approved exact OpenRouter model ID")
		flags.StringVar(&openRouterTest.Provider, "openrouter-test-provider", "", "approved OpenRouter provider-family slug")
		flags.StringVar(&syntheticConfig, "synthetic-workflow-config", "", "absolute path to a private local synthetic workflow JSON file")
		flags.BoolVar(&recoverAdmin, "recover", false, "open one short-lived operator recovery window and print its code to stdout")
		flags.StringVar(&addr, "listen", "127.0.0.1:443", "direct HTTPS listener address")
		flags.StringVar(&cert, "tls-cert", "", "server certificate PEM path")
		flags.StringVar(&key, "tls-key", "", "server private key PEM path")
	}
	if err := flags.Parse(os.Args[2:]); err != nil {
		log.Fatal(err)
	}
	if flags.NArg() != 0 || (command == "serve" && (addr == "" || cert == "" || key == "")) {
		log.Fatal("unexpected arguments or incomplete HTTPS listener configuration")
	}
	if cfg.LocalTest == *dedicated {
		log.Fatal("specify exactly one of -dedicated-host or -local-test")
	}
	if armOpenRouter {
		if cfg.LocalTest || recoverAdmin {
			log.Fatal("an armed OpenRouter test is unavailable in local test or recovery mode")
		}
		cfg.OpenRouterTest = &openRouterTest
	} else if openRouterTest != (adminui.OpenRouterTestConfig{}) {
		log.Fatal("an OpenRouter test route requires -arm-openrouter-test")
	}
	if syntheticConfig != "" && (!cfg.LocalTest || cfg.ProviderKeyFile == "") {
		log.Fatal("synthetic workflows require -local-test and -provider-key-file")
	}
	if recoverAdmin && !cfg.LocalTest {
		if _, err := unix.IoctlGetTermios(int(os.Stdout.Fd()), unix.TCGETS); err != nil {
			log.Fatal("operator recovery requires a private interactive terminal for the code; stdout cannot be redirected")
		}
	}
	if command == "init" {
		if err := adminui.Initialize(cfg); err != nil {
			log.Fatal(err)
		}
		return
	}
	if command == "init-providers" {
		if err := adminui.InitializeProviders(cfg); err != nil {
			log.Fatal(err)
		}
		return
	}
	if command == "serve" {
		host, port, err := net.SplitHostPort(addr)
		if err != nil {
			log.Fatal("invalid HTTPS listener")
		}
		if cfg.LocalTest {
			u, err := url.Parse(cfg.Origin)
			if err != nil || !net.ParseIP(host).IsLoopback() || port != u.Port() {
				log.Fatal("local test listener must be a loopback IP and match the origin port")
			}
		} else if port != "443" {
			log.Fatal("public mode requires a direct TLS listener on port 443")
		}
	}
	var console *adminui.Console
	var err error
	if syntheticConfig == "" {
		console, err = adminui.Open(cfg)
	} else {
		options, configErr := loadSyntheticOptions(syntheticConfig)
		if configErr != nil {
			log.Fatal(configErr)
		}
		runtime, openErr := adminui.OpenSyntheticRuntime(cfg, options)
		if openErr != nil {
			log.Fatal(openErr)
		}
		console = runtime.Console
	}
	if err != nil {
		log.Fatal(err)
	}
	defer console.Close()
	if command == "issue-code" {
		code, err := console.IssueCode()
		if err != nil {
			log.Fatal(err)
		}
		fmt.Println(code)
		return
	}
	pair, err := tls.LoadX509KeyPair(cert, key)
	if err != nil {
		log.Fatal(err)
	}
	leaf, err := x509.ParseCertificate(pair.Certificate[0])
	if err != nil || leaf.VerifyHostname(cfg.RPID) != nil {
		log.Fatal("TLS certificate must cover the configured admin hostname")
	}
	server := &http.Server{Addr: addr, Handler: console, ReadTimeout: 10 * time.Second, WriteTimeout: 30 * time.Second, IdleTimeout: 30 * time.Second, MaxHeaderBytes: 16 << 10,
		TLSConfig: &tls.Config{Certificates: []tls.Certificate{pair}, MinVersion: tls.VersionTLS12}}
	listener, err := net.Listen("tcp", addr)
	if err != nil {
		log.Fatal(err)
	}
	defer listener.Close()
	if recoverAdmin {
		code, err := console.StartRecovery()
		if err != nil {
			log.Fatal(err)
		}
		if _, err := fmt.Println(code); err != nil {
			log.Fatal("could not deliver operator recovery code")
		}
	}
	log.Fatal(server.ServeTLS(listener, "", ""))
}
