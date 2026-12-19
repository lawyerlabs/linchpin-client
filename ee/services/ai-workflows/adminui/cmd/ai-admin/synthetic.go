//go:build linux

package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"regexp"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui"
	"golang.org/x/sys/unix"
)

var (
	errSyntheticFile   = errors.New("synthetic config must be an absolute path to a service-owned regular 0600 file (up to 64 KiB)")
	errSyntheticConfig = errors.New("invalid synthetic config: specify apps with distinct base64url tokens and routes with a completion or access-only test outcome")
	syntheticToken     = regexp.MustCompile(`^[A-Za-z0-9_-]{32,128}$`)
)

// The private file is the only CLI source of app tokens. Do not return decoder
// or filesystem detail: malformed input can contain credentials.
func loadSyntheticOptions(path string) (adminui.SyntheticOptions, error) {
	const maxConfig = 64 << 10
	if !filepath.IsAbs(path) {
		return adminui.SyntheticOptions{}, errSyntheticFile
	}
	fd, err := unix.Open(path, unix.O_RDONLY|unix.O_CLOEXEC|unix.O_NOFOLLOW|unix.O_NONBLOCK, 0)
	if err != nil {
		return adminui.SyntheticOptions{}, errSyntheticFile
	}
	f := os.NewFile(uintptr(fd), "synthetic config")
	defer f.Close()
	var stat unix.Stat_t
	if err := unix.Fstat(fd, &stat); err != nil || stat.Uid != uint32(os.Geteuid()) || stat.Mode&unix.S_IFMT != unix.S_IFREG || stat.Mode&07777 != 0600 {
		return adminui.SyntheticOptions{}, errSyntheticFile
	}
	data, err := io.ReadAll(io.LimitReader(f, maxConfig+1))
	if err != nil || len(data) > maxConfig {
		return adminui.SyntheticOptions{}, errSyntheticFile
	}
	var config struct {
		Apps   []adminui.SyntheticApp `json:"apps"`
		Routes []struct {
			adminui.SyntheticRoute
			Test string `json:"test"`
		} `json:"routes"`
	}
	d := json.NewDecoder(bytes.NewReader(data))
	d.DisallowUnknownFields()
	if d.Decode(&config) != nil || d.Decode(new(any)) != io.EOF || len(config.Apps) == 0 || len(config.Routes) == 0 {
		return adminui.SyntheticOptions{}, errSyntheticConfig
	}
	options := adminui.SyntheticOptions{Apps: config.Apps}
	for _, app := range config.Apps {
		if !syntheticToken.MatchString(app.Token) {
			return adminui.SyntheticOptions{}, errSyntheticConfig
		}
	}
	outcomes := make(map[adminui.SyntheticRoute]adminui.SyntheticTestResult, len(config.Routes))
	for _, r := range config.Routes {
		if outcomes[r.SyntheticRoute] != 0 {
			return adminui.SyntheticOptions{}, errSyntheticConfig
		}
		switch r.Test {
		case "completion":
			outcomes[r.SyntheticRoute] = adminui.SyntheticCompletionVerified
		case "access-only":
			outcomes[r.SyntheticRoute] = adminui.SyntheticAccessVerified
		default:
			return adminui.SyntheticOptions{}, errSyntheticConfig
		}
		options.Routes = append(options.Routes, r.SyntheticRoute)
	}
	options.Test = func(_ context.Context, b adminui.SyntheticBinding, _ string) (adminui.SyntheticTestResult, error) {
		return outcomes[b.SyntheticRoute], nil
	}
	options.Rewrite = func(_ context.Context, b adminui.SyntheticBinding, _ string) (string, error) {
		if outcomes[b.SyntheticRoute] != adminui.SyntheticCompletionVerified {
			return "", errors.New("synthetic completion unavailable")
		}
		return "Please reply by Friday.", nil
	}
	return options, nil
}
