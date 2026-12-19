// Edge is an unprovisioned, fail-closed candidate supervisor.
package main

import (
	"errors"
	"fmt"
	"io"
	"net"
	"net/netip"
	"net/url"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

const configPath = "/etc/linchpin-edge/mode"
const stateDir = "/var/lib/tailscale"
const markerName = ".linchpin-role"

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

// prepareState makes the state directory usable by this role and only this role.
// On first use it writes a role marker; on restart it requires that marker, so
// state already present is reused by the same role only, while a directory that
// belongs to the other role, or an unmarked one, fails closed. Staff and
// recipient therefore never share persisted Tailscale state.
func prepareState(dir, mode string) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return errors.New("state directory unavailable")
	}
	marker := filepath.Join(dir, markerName)
	if len(entries) == 0 {
		// O_EXCL refuses an entry (including a symlink) created since the listing.
		f, err := os.OpenFile(marker, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return errors.New("state directory is not writable")
		}
		_, err = f.WriteString(mode + "\n")
		if err = errors.Join(err, f.Sync(), f.Close()); err != nil {
			return errors.New("state directory is not writable")
		}
		return nil
	}
	unmarked := errors.New("state directory belongs to another role or is unmarked")
	info, err := os.Lstat(marker)
	if err != nil || !info.Mode().IsRegular() {
		return unmarked
	}
	f, err := os.Open(marker)
	if err != nil {
		return unmarked
	}
	defer f.Close()
	// Read only the regular file Lstat saw; a swap to a symlink or another file is refused.
	opened, err := f.Stat()
	if err != nil || !os.SameFile(info, opened) {
		return unmarked
	}
	data, err := io.ReadAll(io.LimitReader(f, 64))
	if err != nil || string(data) != mode+"\n" {
		return unmarked
	}
	return nil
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
	if err := prepareState(stateDir, c.mode); err != nil {
		return err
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
	return errors.New("edge stopped")
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
