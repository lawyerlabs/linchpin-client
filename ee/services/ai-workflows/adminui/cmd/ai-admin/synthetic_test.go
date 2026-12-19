//go:build linux

package main

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui"
)

func TestPrivateSyntheticConfig(t *testing.T) {
	const token = "synthetic-fixture-app-token-only-123456"
	const valid = `{"apps":[{"token":"` + token + `","surface":"docs"}],"routes":[{"provider":"openai","model":"stub-model","route":"completion","test":"completion"},{"provider":"openai","model":"stub-model","route":"catalog","test":"access-only"}]}`
	dir := t.TempDir()
	for _, tc := range []struct {
		name, content string
		mode          os.FileMode
		ok            bool
	}{
		{"valid", valid, 0600, true},
		{"not private", valid, 0644, false},
		{"unknown field", strings.Replace(valid, `"surface":`, `"extra":1,"surface":`, 1), 0600, false},
		{"trailing object", valid + `{}`, 0600, false},
		{"oversized", valid + strings.Repeat(" ", 70<<10), 0600, false},
		{"no app", `{"apps":[],"routes":[]}`, 0600, false},
		{"missing test outcome", strings.Replace(valid, `,"test":"completion"`, ``, 1), 0600, false},
		{"unknown outcome", strings.Replace(valid, `"test":"completion"`, `"test":"provider-output"`, 1), 0600, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(dir, tc.name)
			if err := os.WriteFile(path, []byte(tc.content), tc.mode); err != nil {
				t.Fatal(err)
			}
			opts, err := loadSyntheticOptions(path)
			if (err == nil) != tc.ok || (err != nil && strings.Contains(err.Error(), token)) {
				t.Fatalf("wrong outcome or unsafe error: %v", err)
			}
			if !tc.ok {
				return
			}
			if len(opts.Apps) != 1 || len(opts.Routes) != 2 {
				t.Fatal("explicit configuration was not retained")
			}
			completion := adminui.SyntheticBinding{SyntheticRoute: opts.Routes[0]}
			catalog := adminui.SyntheticBinding{SyntheticRoute: opts.Routes[1]}
			if result, err := opts.Test(context.Background(), completion, "fixture"); err != nil || result != adminui.SyntheticCompletionVerified {
				t.Fatal("completion stub didn't verify")
			}
			if result, err := opts.Test(context.Background(), catalog, "fixture"); err != nil || result != adminui.SyntheticAccessVerified {
				t.Fatal("catalog status claims completion")
			}
			if _, err := opts.Rewrite(context.Background(), catalog, "fixture"); err == nil {
				t.Fatal("catalog-only stub ran completion")
			}
		})
	}
	symlink := filepath.Join(dir, "link")
	if err := os.Symlink(filepath.Join(dir, "valid"), symlink); err != nil {
		t.Fatal(err)
	}
	if _, err := loadSyntheticOptions(symlink); err == nil {
		t.Fatal("symlink config was accepted")
	}
}
