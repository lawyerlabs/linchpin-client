// Edge is an unprovisioned, fail-closed candidate supervisor.
package main

import (
	"errors"
	"fmt"
	"net"
	"net/netip"
	"net/url"
	"os"
	"os/exec"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
)

const configPath = "/etc/linchpin-edge/mode"
const stateDir = "/var/lib/tailscale"

type config struct{ mode, upstream string }

func parseConfig(data []byte) (config, error) {
	var c config
	if len(data) > 256 {
		return c, errors.New("invalid configuration")
	}
	lines := strings.Split(strings.TrimSuffix(string(data), "\n"), "\n")
	if len(lines) == 1 && lines[0] == "staff" {
		return config{mode: "staff"}, nil
	}
	if len(lines) != 2 || lines[0] != "recipient" {
		return c, errors.New("invalid configuration")
	}
	u, err := url.Parse(lines[1])
	if err != nil || u.Scheme != "http" || u.User != nil || u.Path != "" || u.RawQuery != "" || u.ForceQuery || u.Fragment != "" || strings.Contains(lines[1], "#") {
		return c, errors.New("invalid recipient origin")
	}
	host, port, err := net.SplitHostPort(u.Host)
	if err != nil {
		return c, errors.New("invalid recipient origin")
	}
	ip, err := netip.ParseAddr(host)
	if err != nil || !ip.Is4() || !ip.IsPrivate() {
		return c, errors.New("invalid recipient origin")
	}
	n, err := strconv.Atoi(port)
	if err != nil || n < 1 || n > 65535 {
		return c, errors.New("invalid recipient origin")
	}
	return config{mode: "recipient", upstream: lines[1]}, nil
}

func run() error {
	if len(os.Args) != 1 {
		return errors.New("arguments are not accepted")
	}
	data, err := os.ReadFile(configPath)
	if err != nil {
		return errors.New("configuration unavailable")
	}
	c, err := parseConfig(data)
	if err != nil {
		return err
	}
	entries, err := os.ReadDir(stateDir)
	if err != nil || len(entries) != 0 {
		return errors.New("a new empty state directory is required")
	}

	daemon := exec.Command("/opt/linchpin/bin/tailscaled", "--tun=userspace-networking", "--state="+stateDir+"/tailscaled.state", "--socket="+stateDir+"/tailscaled.sock")
	daemon.Stdout, daemon.Stderr = os.Stdout, os.Stderr
	commands := []*exec.Cmd{daemon}
	if c.mode == "recipient" {
		relay := exec.Command("/opt/linchpin/bin/recipient-relay", "--upstream", c.upstream, "--port", "8080")
		relay.Stdout, relay.Stderr = os.Stdout, os.Stderr
		commands = append(commands, relay)
	}
	done := make(chan error, len(commands))
	for _, cmd := range commands {
		if err := cmd.Start(); err != nil {
			for _, started := range commands {
				if started.Process != nil {
					_ = started.Process.Kill()
				}
			}
			return errors.New("edge process failed to start")
		}
		go func(cmd *exec.Cmd) { done <- cmd.Wait() }(cmd)
	}
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGINT, syscall.SIGTERM)
	select {
	case <-signals:
	case <-done:
	}
	signal.Stop(signals)
	for _, cmd := range commands {
		if cmd.Process != nil {
			_ = cmd.Process.Kill()
		}
	}
	return errors.New("edge stopped; a fresh state directory is required")
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
