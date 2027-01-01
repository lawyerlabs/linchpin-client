//go:build linux

package main

import (
	"archive/tar"
	"bufio"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"io/fs"
	"maps"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"testing"
	"time"

	"filippo.io/age"
)

const host = "linchpin-test"

// record is the folder of one filed Sign record.
const record = "app-state/records/0123456789abcdef0123456789abcdef/"

// newStack makes an installation with empty volumes, as Docker does.
func newStack(t *testing.T, backups string) (*stack, *bytes.Buffer) {
	t.Helper()
	data := t.TempDir()
	for _, volume := range volumes {
		if err := os.Mkdir(filepath.Join(data, volume), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	out := &bytes.Buffer{}
	s := &stack{data: data, owner: owner{os.Getuid(), os.Getgid()}, backups: backups, hostname: host, image: "image:1", out: out,
		in: bufio.NewReader(strings.NewReader("yes\n")), now: func() time.Time { return time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC) }}
	if err := s.ensureGuard(); err != nil {
		t.Fatal(err)
	}
	// The person enters the key that the program showed.
	s.secret = func(string) (string, error) {
		return regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String()), nil
	}
	return s, out
}

func put(t *testing.T, s *stack, name, content string, mode fs.FileMode) {
	t.Helper()
	path := filepath.Join(s.data, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), mode); err != nil {
		t.Fatal(err)
	}
	// The umask of the caller must not change the mode under test.
	if err := os.Chmod(path, mode); err != nil {
		t.Fatal(err)
	}
}

func useStack(t *testing.T, s *stack) {
	t.Helper()
	put(t, s, "mail-config/mail.json", `"disabled"`, 0o600)
	put(t, s, "auth-config/auth.json", "{}", 0o600)
	put(t, s, "auth-state/auth.db", "people", 0o600)
	put(t, s, "app-state/firm-settings.bin", "firm", 0o600)
	put(t, s, "app-state/firm.key", "firm key", 0o600)
	put(t, s, "app-state/draft.key", strings.Repeat("s", 32), 0o600)
	put(t, s, "app-state/drafts/one.bin", "draft", 0o600)
	put(t, s, "app-state/drafts/.tmp-interrupted", "incomplete draft write", 0o600)
	put(t, s, "app-state/lock", "", 0o600)
	for _, name := range []string{"meta.bin", "signed.bin", "certificate.bin", "audit-log.bin"} {
		put(t, s, record+name, "sealed "+name, 0o600)
	}
	put(t, s, "app-state/records/audit.log", "delete record=1\n", 0o644)
	put(t, s, "share-state/blobs/ab/file", strings.Repeat("blob", 100_000), 0o640)
	put(t, s, "plugins-state/plugin-keys/one", "sealed plugin key", 0o600)
	put(t, s, "draft-state/key", strings.Repeat("k", 32), 0o600)
	for _, name := range []string{"drafts/one.meta", "contents/one", "proceedings/one.meta", "state/purge", "audit/1"} {
		put(t, s, "draft-state/"+name, "sealed "+name, 0o600)
	}
	put(t, s, "tailnet-state/tailscaled.state", "device key", 0o600)
	put(t, s, "setup-data/.install.lock", "", 0o600)
	if err := os.Mkdir(filepath.Join(s.data, "share-state/empty"), 0o750); err != nil {
		t.Fatal(err)
	}
}

func TestBackupSpaceIncludesDataAndRefusesAnInsufficientDestination(t *testing.T) {
	s, _ := newStack(t, t.TempDir())
	put(t, s, "auth-state/auth.db", strings.Repeat("x", 4096), 0o600)
	root, err := os.OpenRoot(s.data)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	needed, err := backupSpace(root)
	if err != nil {
		t.Fatal(err)
	}
	if needed <= 4096 {
		t.Fatalf("space estimate %d did not include source bytes and archive overhead", needed)
	}
	if err = requireSpace(needed, needed); err != nil {
		t.Fatalf("exactly sufficient space refused: %v", err)
	}
	if err = requireSpace(needed, needed-1); err == nil {
		t.Fatal("insufficient destination space was accepted")
	}
}

// tree gives each path with its mode and content.
func tree(t *testing.T, directory string) map[string]string {
	t.Helper()
	found := map[string]string{}
	err := filepath.WalkDir(directory, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		var content []byte
		if info.Mode().IsRegular() {
			if content, err = os.ReadFile(path); err != nil {
				return err
			}
		}
		name, _ := filepath.Rel(directory, path)
		found[name] = info.Mode().String() + string(content)
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return found
}

func fails(t *testing.T, err error, want string) {
	t.Helper()
	if err == nil || !strings.Contains(err.Error(), want) {
		t.Fatalf("want an error with %q, got %v", want, err)
	}
}

func backedUp(t *testing.T) (source *stack, key string) {
	t.Helper()
	source, out := newStack(t, t.TempDir())
	useStack(t, source)
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	return source, regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String())
}

func restoreTarget(t *testing.T, source *stack, key string) *stack {
	t.Helper()
	target, _ := newStack(t, source.backups)
	target.secret = func(string) (string, error) { return key, nil }
	return target
}

func archivePath(t *testing.T, s *stack) string {
	t.Helper()
	path, err := s.find("")
	if err != nil {
		t.Fatal(err)
	}
	return path
}

func TestRestoreGivesTheSameStackIncludingSignDrafts(t *testing.T) {
	source, key := backedUp(t)
	sealed, err := os.ReadFile(archivePath(t, source))
	if err != nil {
		t.Fatal(err)
	}
	for name, content := range tree(t, source.data) {
		if strings.Contains(content, key) {
			t.Errorf("%s has the recovery key", name)
		}
	}
	if bytes.Contains(sealed, []byte("device key")) {
		t.Error("the backup is not encrypted")
	}

	target := restoreTarget(t, source, key)
	// A person started the new installation too early, so a Tailscale device made its own state.
	put(t, target, "tailnet-state/tailscaled.state", "unused device", 0o600)
	put(t, target, "tailnet-state/other", "unused", 0o600)
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	output := target.out.(interface{ String() string }).String()
	if strings.Contains(output, noSignDrafts) {
		t.Fatal("a backup with Sign recovery was reported as an earlier backup")
	}
	if warning, question := strings.Index(output, signReplayWarning), strings.Index(output, "Type yes"); warning < 0 || warning > question {
		t.Fatal("Sign replay warning must be shown before confirming restore")
	}
	want, got := tree(t, source.data), tree(t, target.data)
	if !target.exists(signMailPause) {
		t.Fatal("restore did not pause Sign mail")
	}
	delete(got, signMailPause)
	delete(got, signMailProvenance)
	delete(got, guardReady)
	for _, name := range []string{"app-state/drafts/.tmp-interrupted", "app-state/lock", "setup-data/.install.lock"} {
		if _, ok := want[name]; !ok {
			t.Fatalf("the source has no %s", name)
		}
		delete(want, name)
	}
	for name := range want {
		if got[name] != want[name] {
			t.Errorf("%s is different after the restore", name)
		}
		delete(got, name)
	}
	if !strings.HasPrefix(got[vaultKey], "drwx------") {
		t.Error("the plugin service cannot make its key")
	}
	delete(got, vaultKey)
	for name := range got {
		t.Errorf("the restore added %s", name)
	}
}

func TestAssistantStateSurvivesDesktopBackup(t *testing.T) {
	source, out := newStack(t, t.TempDir())
	useStack(t, source)
	files := map[string]string{
		"config/assistant.json":            "{}",
		"config/personal.key":              "synthetic owner-only key",
		"state/personal/records.sealed":    "synthetic encrypted credentials and usage",
		"state/personal-checkpoint/latest": "synthetic checkpoint",
		"state/copies/records.sealed":      "synthetic encrypted saved copy",
		"state/copy-checkpoint/latest":     "synthetic check for copy rollback",
	}
	for name, body := range files {
		put(t, source, assistantFolder+"/"+name, body, 0o600)
	}
	put(t, source, "apps/finance/state/records", "out of scope", 0o600)
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	key := regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String())
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	before, after := tree(t, source.data), tree(t, target.data)
	for name := range files {
		path := assistantFolder + "/" + name
		if after[path] == "" || after[path] != before[path] {
			t.Errorf("Assistant file or permissions changed: %s", name)
		}
	}
	if target.exists("apps/finance") {
		t.Fatal("restored an app outside the backup scope")
	}
	fails(t, target.run([]string{"restore"}), "already has data")
}

func TestBackupRefusesIncompleteDraft(t *testing.T) {
	for _, name := range []string{"key", "contents"} {
		s, _ := newStack(t, t.TempDir())
		useStack(t, s)
		if err := os.RemoveAll(filepath.Join(s.data, "draft-state", name)); err != nil {
			t.Fatal(err)
		}
		fails(t, s.run([]string{"create"}), "Draft")
	}
}

func TestBackupRefusesRunningSignStore(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	file, err := os.Open(filepath.Join(source.data, "app-state/lock"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		t.Fatal(err)
	}
	fails(t, source.run([]string{"create"}), "Linchpin is running")
}

func TestBackupRefusesRunningDraftStore(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	put(t, source, "draft-state/lock", "", 0o600)
	file, err := os.Open(filepath.Join(source.data, "draft-state/lock"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		t.Fatal(err)
	}
	fails(t, source.run([]string{"create"}), "Linchpin is running")
}

func TestBackupRefusesRunningAssistantStore(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	name := assistantFolder + "/state/personal/lock"
	put(t, source, name, "", 0o600)
	file, err := os.Open(filepath.Join(source.data, name))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		t.Fatal(err)
	}
	fails(t, source.run([]string{"create"}), "Linchpin is running")
}

func TestRestoreRefusesExistingAssistantDataOnItsOwn(t *testing.T) {
	source, key := backedUp(t)
	target := restoreTarget(t, source, key)
	put(t, target, assistantFolder+"/state/records.sealed", "keep this state", 0o600)
	fails(t, target.run([]string{"restore"}), "already has data")
	if !target.exists(assistantFolder + "/state/records.sealed") {
		t.Fatal("restore removed existing Assistant state")
	}
}

// An archive of version 1 has no folders of External Plugins and Draft. Version 2 must have them.
func TestReadsTheEarlierVersion(t *testing.T) {
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	for _, made := range []struct {
		version int
		volumes []string
		want    string
	}{{1, firstVolumes, ""}, {2, secondVolumes, ""}, {2, firstVolumes, "plugins-state is missing"},
		{3, volumes, ""}, {3, secondVolumes, "mail-config is missing"}, {4, volumes, ""}, {5, volumes, ""}, {6, volumes, ""}, {7, volumes, "another version"}} {
		sealed := &bytes.Buffer{}
		encrypted, err := age.Encrypt(sealed, identity.Recipient())
		if err != nil {
			t.Fatal(err)
		}
		archive := tar.NewWriter(encrypted)
		head, _ := json.Marshal(manifest{Format: format, Version: made.version})
		if err = archive.WriteHeader(&tar.Header{Typeflag: tar.TypeReg, Name: manifestName, Mode: 0o600, Size: int64(len(head))}); err != nil {
			t.Fatal(err)
		}
		if _, err = archive.Write(head); err != nil {
			t.Fatal(err)
		}
		for _, volume := range made.volumes {
			if err = archive.WriteHeader(&tar.Header{Typeflag: tar.TypeDir, Name: volume + "/", Mode: 0o700}); err != nil {
				t.Fatal(err)
			}
		}
		if err = errors.Join(archive.Close(), encrypted.Close()); err != nil {
			t.Fatal(err)
		}
		_, _, err = readArchive(sealed, identity, nil, owner{})
		if made.want == "" && err != nil {
			t.Error(err)
		} else if made.want != "" {
			fails(t, err, made.want)
		}
	}
}

func TestRefusesAVaultKeyInTheBackup(t *testing.T) {
	s, _ := newStack(t, t.TempDir())
	useStack(t, s)
	config := "plugins-config/plugins.json"
	for _, place := range []string{`{}`, `{"vault_key_file": "/instance/state/plugin-vault.key"}`, `{"vault_key_file": "/instance/config/vault-key/a"}`,
		`{"vault_key_file": "/instance/vault-key/../state/a"}`} {
		put(t, s, config, place, 0o600)
		fails(t, s.run([]string{"create"}), "vault_key_file must name a file")
	}
	if files, err := os.ReadDir(s.backups); err != nil || len(files) != 0 {
		t.Fatalf("a refused backup left files: %v %v", files, err)
	}
	put(t, s, config, `{"vault_key_file": "/instance/vault-key/plugin-vault.key"}`, 0o600)
	// The service left this key when its configuration named no other place.
	put(t, s, "plugins-state/plugin-vault.key", "old key", 0o600)
	fails(t, s.run([]string{"create"}), "plugins-state/plugin-vault.key")
	if err := os.Remove(filepath.Join(s.data, "plugins-state/plugin-vault.key")); err != nil {
		t.Fatal(err)
	}
	if err := s.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
}

func TestLaterBackupsNeedNoKey(t *testing.T) {
	source, key := backedUp(t)
	source.secret = func(string) (string, error) { t.Fatal("asked for the key"); return "", nil }
	source.now = func() time.Time { return time.Date(2026, 1, 3, 0, 0, 0, 0, time.UTC) }
	put(t, source, "auth-state/auth.db", "more people", 0o600)
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	if got := tree(t, target.data)["auth-state/auth.db"]; !strings.HasSuffix(got, "more people") {
		t.Errorf("the restore did not use the newest backup: %s", got)
	}
}

func TestRefusesWhileLinchpinRuns(t *testing.T) {
	source, key := backedUp(t)
	source.backups = t.TempDir()
	target := restoreTarget(t, source, key)
	for _, s := range []*stack{source, target} {
		command := []string{"create"}
		if s == target {
			command = []string{"restore"}
		}
		before := tree(t, s.data)
		auth, err := os.Open(filepath.Join(s.data, "auth-state"))
		if err != nil {
			t.Fatal(err)
		}
		if err = syscall.Flock(int(auth.Fd()), syscall.LOCK_SH); err != nil {
			t.Fatal(err)
		}
		fails(t, s.run(command), "is running")
		_ = auth.Close()

		device, err := net.Listen("unix", filepath.Join(t.TempDir(), "s"))
		if err != nil {
			t.Fatal(err)
		}
		s.listeners = []string{"unix " + device.Addr().String()}
		fails(t, s.run(command), "is running")
		_ = device.Close()
		if len(tree(t, s.data)) != len(before) || len(tree(t, s.backups)) != 1 {
			t.Error("a refused command changed something")
		}
	}
}

func TestRestoreRefusalsChangeNothing(t *testing.T) {
	source, key := backedUp(t)
	path := archivePath(t, source)
	good, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	other, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	damaged := bytes.Clone(good)
	damaged[len(damaged)-100] ^= 1
	for name, c := range map[string]struct {
		change func(*stack)
		file   []byte
		want   string
	}{
		"existing data": {func(s *stack) { put(t, s, "share-state/share.sqlite", "files", 0o600) }, good, "already has data"},
		"other name":    {func(s *stack) { s.hostname = "other" }, good, "TS_HOSTNAME"},
		"wrong key":     {func(s *stack) { s.secret = func(string) (string, error) { return other.String(), nil } }, good, "does not open"},
		"no answer":     {func(s *stack) { s.in = bufio.NewReader(strings.NewReader("\n")) }, good, "nothing was restored"},
		"damaged":       {func(*stack) {}, damaged, "damaged"},
		"cut short":     {func(*stack) {}, good[:len(good)-70_000], "damaged"},
	} {
		t.Run(name, func(t *testing.T) {
			target := restoreTarget(t, source, key)
			c.change(target)
			if err := os.WriteFile(path, c.file, 0o600); err != nil {
				t.Fatal(err)
			}
			before := tree(t, target.data)
			fails(t, target.run([]string{"restore"}), c.want)
			after := tree(t, target.data)
			for file := range after {
				if before[file] != after[file] {
					t.Errorf("the refused restore changed %s", file)
				}
			}
			if len(after) != len(before) {
				t.Error("the refused restore added or removed a file")
			}
		})
	}
}

func TestInterruptedRestoreStartsAgain(t *testing.T) {
	source, key := backedUp(t)
	target := restoreTarget(t, source, key)
	put(t, target, "setup-data/"+marker, "", 0o600)
	put(t, target, "auth-state/auth.db", "half", 0o600)
	fails(t, target.run([]string{"create"}), "did not finish")
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	got := tree(t, target.data)
	if !strings.HasSuffix(got["auth-state/auth.db"], "people") {
		t.Error("the second restore kept the half-restored file")
	}
	if target.recovering() {
		t.Error("the marker is still there")
	}
}

// Auth, the app and Share do not start without their configuration, so an incomplete restore must
// never leave configuration beside incomplete data.
func TestInterruptedRestoreLeavesNoConfiguration(t *testing.T) {
	source, key := backedUp(t)
	identity, err := age.ParseX25519Identity(key)
	if err != nil {
		t.Fatal(err)
	}
	extract := func(target *stack, cut int64) error {
		file, err := os.OpenFile(archivePath(t, source), os.O_RDWR, 0)
		if err != nil {
			t.Fatal(err)
		}
		defer file.Close()
		info, err := file.Stat()
		if err != nil {
			t.Fatal(err)
		}
		if err = file.Truncate(info.Size() - cut); err != nil {
			t.Fatal(err)
		}
		return target.extract(file, identity, "", nil)
	}
	check := func(t *testing.T, target *stack) {
		t.Helper()
		got := tree(t, target.data)
		if _, ok := got["auth-config/auth.json"]; ok {
			t.Error("the configuration is there, but the data is not complete")
		}
		if _, ok := got[guardMarker]; !ok {
			t.Error("the marker is not there")
		}
	}
	t.Run("while it removes the earlier attempt", func(t *testing.T) {
		if os.Geteuid() == 0 {
			t.Skip("root can remove each file")
		}
		target := restoreTarget(t, source, key)
		put(t, target, "auth-config/auth.json", "{}", 0o600)
		put(t, target, "auth-state/folder/file", "earlier", 0o600)
		folder := filepath.Join(target.data, "auth-state/folder")
		if err := os.Chmod(folder, 0o500); err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = os.Chmod(folder, 0o700) })
		fails(t, extract(target, 0), "permission denied")
		check(t, target)
	})
	t.Run("while it writes the data", func(t *testing.T) {
		target := restoreTarget(t, source, key)
		fails(t, extract(target, 70_000), "damaged")
		check(t, target)
	})
}

func TestFailedBackupLeavesNoFile(t *testing.T) {
	source, _ := backedUp(t)
	source.backups = t.TempDir()
	if err := os.Symlink("/etc/passwd", filepath.Join(source.data, "auth-state/link")); err != nil {
		t.Fatal(err)
	}
	fails(t, source.run([]string{"create"}), "not a file or a folder")
	if left := tree(t, source.backups); len(left) != 1 {
		t.Errorf("the failed backup left a file: %d entries", len(left))
	}
}

func TestCreateClearsAStalePartialAfterProcessInterruption(t *testing.T) {
	source, _ := backedUp(t)
	source.backups = t.TempDir()
	created := source.now().UTC()
	partial := filepath.Join(source.backups, prefix+created.Format("20060102-150405")+suffix+".partial")
	if err := os.WriteFile(partial, []byte("incomplete"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(partial); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("stale partial remains: %v", err)
	}
	if _, err := os.Stat(filepath.Join(source.backups, prefix+created.Format("20060102-150405")+suffix)); err != nil {
		t.Fatalf("verified archive was not published: %v", err)
	}
}

func TestBackupFailsWithoutReadableRecords(t *testing.T) {
	for name, c := range map[string]struct {
		damage func(t *testing.T, s *stack)
		want   string
	}{
		"no key": {func(t *testing.T, s *stack) {
			if err := os.Remove(filepath.Join(s.data, "app-state/draft.key")); err != nil {
				t.Fatal(err)
			}
		}, "app-state/draft.key is missing"},
		"drafts alone without key": {func(t *testing.T, s *stack) {
			if err := errors.Join(os.RemoveAll(filepath.Join(s.data, "app-state/records")),
				os.Remove(filepath.Join(s.data, "app-state/draft.key"))); err != nil {
				t.Fatal(err)
			}
		}, "app-state/draft.key is missing"},
		"invalid key size": {func(t *testing.T, s *stack) {
			put(t, s, "app-state/draft.key", "short", 0o600)
		}, "invalid app-state/draft.key"},
		"invalid key permissions": {func(t *testing.T, s *stack) {
			if err := os.Chmod(filepath.Join(s.data, "app-state/draft.key"), 0o644); err != nil {
				t.Fatal(err)
			}
		}, "invalid app-state/draft.key"},
		"insecure registration note": {func(t *testing.T, s *stack) {
			put(t, s, "app-state/registration.json", `{"email":"synthetic@example.test"}`, 0o644)
		}, "invalid app-state/registration.json"},
		"invalid registration marker": {func(t *testing.T, s *stack) {
			put(t, s, "app-state/sign-registration-required", "unexpected content", 0o644)
		}, "invalid app-state/sign-registration-required"},
		"custom Sign directory": {func(t *testing.T, s *stack) {
			put(t, s, "app-config/app.json", `{"sign":{"state_dir":"/other/sign"}}`, 0o600)
		}, "sign.state_dir is not"},
		"unreadable record": {func(t *testing.T, s *stack) {
			if os.Geteuid() == 0 {
				t.Skip("root can read each file")
			}
			if err := os.Chmod(filepath.Join(s.data, record+"signed.bin"), 0); err != nil {
				t.Fatal(err)
			}
		}, "signed.bin"},
		"unreadable folder": {func(t *testing.T, s *stack) {
			if os.Geteuid() == 0 {
				t.Skip("root can read each folder")
			}
			folder := filepath.Join(s.data, record)
			if err := os.Chmod(folder, 0); err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = os.Chmod(folder, 0o700) })
		}, "permission denied"},
		"records are a link": {func(t *testing.T, s *stack) {
			records := filepath.Join(s.data, "app-state/records")
			if err := errors.Join(os.Rename(records, records+"-elsewhere"), os.Symlink("records-elsewhere", records)); err != nil {
				t.Fatal(err)
			}
		}, "not a file or a folder"},
	} {
		t.Run(name, func(t *testing.T) {
			source, _ := backedUp(t)
			source.backups = t.TempDir()
			c.damage(t, source)
			fails(t, source.run([]string{"create"}), c.want)
			if left, err := os.ReadDir(source.backups); err != nil || len(left) != 0 {
				t.Errorf("the failed backup left a file: %v %v", left, err)
			}
		})
	}
}

// Anyone who has the public key can make an archive that decrypts.
func TestRefusesHostileArchives(t *testing.T) {
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	folder := tar.Header{Typeflag: tar.TypeDir, Name: "auth-state/", Mode: 0o700, Uid: os.Getuid(), Gid: os.Getgid()}
	for name, bad := range map[string]tar.Header{
		"parent folder":  {Typeflag: tar.TypeReg, Name: "auth-state/../../escape", Mode: 0o600},
		"absolute":       {Typeflag: tar.TypeReg, Name: "/auth-state/escape", Mode: 0o600},
		"unknown volume": {Typeflag: tar.TypeDir, Name: "elsewhere/", Mode: 0o700},
		"link":           {Typeflag: tar.TypeSymlink, Name: "auth-state/link", Linkname: "/etc", Mode: 0o600},
		"setuid":         {Typeflag: tar.TypeReg, Name: "auth-state/tool", Mode: 0o4755},
		"twice":          folder,
	} {
		t.Run(name, func(t *testing.T) {
			var sealed bytes.Buffer
			encrypted, err := age.Encrypt(&sealed, identity.Recipient())
			if err != nil {
				t.Fatal(err)
			}
			archive := tar.NewWriter(encrypted)
			head, _ := json.Marshal(manifest{Format: format, Version: version})
			headers := []tar.Header{{Typeflag: tar.TypeReg, Name: manifestName, Mode: 0o600, Size: int64(len(head))}, folder, bad}
			for i := range headers {
				if err := archive.WriteHeader(&headers[i]); err != nil {
					t.Fatal(err)
				}
				if i == 0 {
					if _, err := archive.Write(head); err != nil {
						t.Fatal(err)
					}
				}
			}
			if err := archive.Close(); err != nil {
				t.Fatal(err)
			}
			if err := encrypted.Close(); err != nil {
				t.Fatal(err)
			}
			target, _ := newStack(t, t.TempDir())
			root, err := os.OpenRoot(target.data)
			if err != nil {
				t.Fatal(err)
			}
			defer root.Close()
			_, _, err = readArchive(&sealed, identity, root, owner{})
			fails(t, err, "not permitted")
		})
	}
}

func TestOptionalDraftRestore(t *testing.T) {
	for _, installed := range []bool{false, true} {
		source, out := newStack(t, t.TempDir())
		useStack(t, source)
		if installed {
			put(t, source, "draft-state/key", "\x02"+strings.Repeat("d", 32), 0600)
			put(t, source, "draft-state/templates/firm", "sealed template", 0600)
			put(t, source, "draft-state/templates/audit/1", "sealed event", 0600)
		} else {
			if err := os.RemoveAll(filepath.Join(source.data, "draft-state")); err != nil {
				t.Fatal(err)
			}
			if err := os.Mkdir(filepath.Join(source.data, "draft-state"), 0700); err != nil {
				t.Fatal(err)
			}
		}
		if err := source.run([]string{"create"}); err != nil {
			t.Fatal(err)
		}
		key := regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String())
		target := restoreTarget(t, source, key)
		if err := target.run([]string{"restore"}); err != nil {
			t.Fatal(err)
		}
		if target.exists("draft-state/key") != installed {
			t.Fatal("changed Draft presence")
		}
		restored := tree(t, target.data)
		for name, value := range tree(t, source.data) {
			if strings.HasPrefix(name, "draft-state/") && restored[name] != value {
				t.Errorf("changed %s", name)
			}
		}
	}
}

func TestRestoreChecksSignStateBeforeWriting(t *testing.T) {
	for _, tc := range []struct {
		name    string
		version int
		keySize int64
		want    string
	}{
		{"missing key", 6, 0, "draft.key is missing"},
		{"short key", 6, 31, "invalid app-state/draft.key"},
		{"draft in earlier format", 5, 32, "not permitted"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			target, _ := newStack(t, t.TempDir())
			key, err := age.GenerateX25519Identity()
			if err != nil {
				t.Fatal(err)
			}
			target.secret = func(string) (string, error) { return key.String(), nil }
			file, err := os.Create(filepath.Join(target.backups, "sign.age"))
			if err != nil {
				t.Fatal(err)
			}
			sealed, err := age.Encrypt(file, key.Recipient())
			if err != nil {
				t.Fatal(err)
			}
			archive := tar.NewWriter(sealed)
			head, err := json.Marshal(manifest{Format: format, Version: tc.version, Hostname: host, Image: target.image})
			if err != nil {
				t.Fatal(err)
			}
			write := func(header tar.Header, data string) {
				t.Helper()
				if err := archive.WriteHeader(&header); err != nil {
					t.Fatal(err)
				}
				if _, err := io.WriteString(archive, data); err != nil {
					t.Fatal(err)
				}
			}
			write(tar.Header{Name: manifestName, Typeflag: tar.TypeReg, Mode: 0o600, Size: int64(len(head))}, string(head))
			for _, volume := range volumes {
				write(tar.Header{Name: volume + "/", Typeflag: tar.TypeDir, Mode: 0o700}, "")
			}
			write(tar.Header{Name: "app-state/drafts/", Typeflag: tar.TypeDir, Mode: 0o700}, "")
			write(tar.Header{Name: "app-state/drafts/one.bin", Typeflag: tar.TypeReg, Mode: 0o600, Size: 1}, "x")
			if tc.keySize != 0 {
				write(tar.Header{Name: "app-state/draft.key", Typeflag: tar.TypeReg, Mode: 0o600, Size: tc.keySize},
					strings.Repeat("s", int(tc.keySize)))
			}
			if err := errors.Join(archive.Close(), sealed.Close(), file.Close()); err != nil {
				t.Fatal(err)
			}
			fails(t, target.run([]string{"restore", "sign.age"}), tc.want)
			if target.exists("app-state/drafts") || target.recovering() {
				t.Fatal("invalid archive altered the target")
			}
		})
	}
}

func TestRestorePreservesSignRegistrationAndDeployment(t *testing.T) {
	for _, tc := range []struct {
		name         string
		required     bool
		registration string
	}{
		{name: "fresh unregistered", required: true},
		{name: "pending registration", required: true, registration: `{"email":"synthetic@example.test","ready_once":false}`},
		{name: "manually connected"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			source, out := newStack(t, t.TempDir())
			useStack(t, source)
			if err := os.Remove(filepath.Join(source.data, "app-state/drafts/one.bin")); err != nil {
				t.Fatal(err)
			}
			if tc.required {
				put(t, source, "app-state/"+signRegistrationRequired, "", 0o644)
			}
			if tc.registration != "" {
				put(t, source, "app-state/"+signRegistration, tc.registration, 0o600)
			}
			const deployment = `{"deployment_id":"f8c4e0c4-12d3-4d95-ab64-a9d0be90df81"}`
			put(t, source, "setup-data/deployment.json", deployment, 0o600)
			put(t, source, "app-config/licence.credential", "synthetic licence credential", 0o600)
			put(t, source, "app-config/app.json", `{"sign":{"state_dir":"/instance/app-state","firm_origin":"https://sign.example.test"}}`, 0o600)
			if err := source.run([]string{"create"}); err != nil {
				t.Fatal(err)
			}
			key := regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String())
			target := restoreTarget(t, source, key)
			if err := target.run([]string{"restore"}); err != nil {
				t.Fatal(err)
			}
			if target.exists(signMailPause) {
				t.Fatal("restore paused Sign mail without any Sign drafts")
			}
			want, got := tree(t, source.data), tree(t, target.data)
			for _, name := range []string{"app-state/" + signRegistrationRequired, "app-state/" + signRegistration,
				"setup-data/deployment.json", "app-config/licence.credential", "app-config/app.json"} {
				if got[name] != want[name] {
					t.Errorf("%s changed during restore", name)
				}
			}
			sealed, err := os.ReadFile(archivePath(t, source))
			if err != nil {
				t.Fatal(err)
			}
			if bytes.Contains(sealed, []byte("synthetic@example.test")) || bytes.Contains(sealed, []byte("synthetic licence credential")) {
				t.Fatal("registration data is visible in the encrypted archive")
			}
		})
	}
}

func TestResumeSignMailPreservesRestoredState(t *testing.T) {
	source, key := backedUp(t)
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	before := tree(t, target.data)
	target.in = bufio.NewReader(strings.NewReader("no\n"))
	fails(t, target.run([]string{"resume-sign-mail"}), "still paused")
	put(t, target, guardMarker, "", 0o600)
	fails(t, target.run([]string{"resume-sign-mail"}), "finish the restore")
	if err := os.Remove(filepath.Join(target.data, guardMarker)); err != nil {
		t.Fatal(err)
	}
	target.in = bufio.NewReader(strings.NewReader("reconciled\n"))
	if err := target.run([]string{"resume-sign-mail"}); err != nil {
		t.Fatal(err)
	}
	if _, ok := before[signMailPause]; !ok {
		t.Fatal("test restored no pause")
	}
	delete(before, signMailPause)
	if !maps.Equal(before, tree(t, target.data)) {
		t.Fatal("resuming mail changed restored work or credentials")
	}
}

func TestRecoveryGuardPermissionsDoNotDependOnUmask(t *testing.T) {
	for _, mask := range []int{0o022, 0o027, 0o077} {
		target, _ := newStack(t, t.TempDir())
		folder := filepath.Join(target.data, guard)
		if err := os.Remove(folder); err != nil {
			t.Fatal(err)
		}
		old := syscall.Umask(mask)
		err := target.ensureGuard()
		syscall.Umask(old)
		if err != nil {
			t.Fatalf("umask %03o: %v", mask, err)
		}
		info, err := os.Stat(folder)
		if err != nil || info.Mode().Perm() != 0o755 {
			t.Fatalf("umask %03o: wanted mode 0755, got %v (%v)", mask, info, err)
		}
		if err := os.Chmod(folder, 0o700); err != nil {
			t.Fatal(err)
		}
		fails(t, target.ensureGuard(), "Set its permissions to 0755")
	}
}

func TestRestoreRefusesForeignAndUnknownRecoveryMarkers(t *testing.T) {
	for _, content := range []string{"linchpin-stack-rollback synthetic\n", "unknown\n", ""} {
		target, _ := newStack(t, t.TempDir())
		put(t, target, guardMarker, content, 0o600)
		put(t, target, "auth-state/auth.db", "existing work", 0o600)
		before := tree(t, target.data)
		fails(t, target.restore(""), "another recovery did not finish")
		if !maps.Equal(before, tree(t, target.data)) {
			t.Fatalf("restore changed data with marker %q", content)
		}
	}
}

func TestRecoveryGuardChecksLegacyMarkerBeforeStartup(t *testing.T) {
	target, _ := newStack(t, t.TempDir())
	put(t, target, legacyMarker, "", 0o600)
	fails(t, target.prepareGuard(), "did not finish")
	if target.exists(guardReady) {
		t.Fatal("existing empty guard directory admitted an incomplete legacy restore")
	}
	put(t, target, guardReady, "", 0o600)
	fails(t, target.prepareGuard(), "did not finish")
	if target.exists(guardReady) {
		t.Fatal("legacy restore kept the prior readiness stamp")
	}
	if err := os.Remove(filepath.Join(target.data, legacyMarker)); err != nil {
		t.Fatal(err)
	}
	if err := target.prepareGuard(); err != nil {
		t.Fatal(err)
	}
	if !target.exists(guardReady) {
		t.Fatal("verified installation was not admitted")
	}
	ready := filepath.Join(target.data, guardReady)
	previous, err := os.ReadFile(ready)
	if err != nil {
		t.Fatal(err)
	}
	if err := target.prepareGuard(); err != nil {
		t.Fatal(err)
	}
	current, err := os.ReadFile(ready)
	if err != nil || bytes.Equal(previous, current) {
		t.Fatal("an unchanged readiness token could authorize a later startup")
	}
	if err := os.Rename(filepath.Join(target.data, "setup-data"), filepath.Join(target.data, "setup-aside")); err != nil {
		t.Fatal(err)
	}
	put(t, target, "setup-data", "not a directory", 0o600)
	fails(t, target.prepareGuard(), "cannot check")
	if target.exists(guardReady) {
		t.Fatal("an unreadable legacy state kept readiness")
	}

}

func TestPauseIsBoundToTheNamedRestoredArchive(t *testing.T) {
	source, key := backedUp(t)
	old := filepath.Base(archivePath(t, source))
	before := source.now()
	raw, err := os.ReadFile(filepath.Join(source.backups, old))
	if err != nil {
		t.Fatal(err)
	}
	sha := sha256.Sum256(raw)
	source.now = func() time.Time { return before.Add(24 * time.Hour) }
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"restore", old}); err != nil {
		t.Fatal(err)
	}
	target.now = func() time.Time { return before.Add(48 * time.Hour) }
	if err := target.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	provenance, err := os.ReadFile(filepath.Join(target.data, signMailProvenance))
	if err != nil {
		t.Fatal(err)
	}
	var saved signMailState
	if err := json.Unmarshal(provenance, &saved); err != nil || saved.Since != saved.Restored || saved.Restored.Archive != old ||
		saved.Restored.Created != before.Format(time.RFC3339) || saved.Restored.ID != hex.EncodeToString(sha[:]) {
		t.Fatalf("pause was not bound to the named restored backup: %v", err)
	}
	// Earlier helpers check only the identifier and cannot safely interpret this archive.
	checked, _, chainedManifest, _, err := target.open("")
	if err != nil {
		t.Fatal(err)
	}
	defer checked.Close()
	if chainedManifest.Format != formatWithMailLineage {
		t.Fatal("the successor backup can be mistaken for an archive without mail lineage")
	}
	// A fresh restore of the backup made while paused must inherit the older cutoff.
	recoveredAgain := restoreTarget(t, target, key)
	if err := recoveredAgain.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	chained, err := recoveredAgain.readSignMailState()
	if err != nil || chained.Since != saved.Since || chained.Restored.Created != target.now().Format(time.RFC3339) ||
		chained.Restored.Archive == old || chained.Restored.ID == saved.Restored.ID {
		t.Fatalf("chained restore lost the reconciliation cutoff or its own snapshot identity: %v", err)
	}
	recoveredAgain.in = bufio.NewReader(strings.NewReader("no\n"))
	fails(t, recoveredAgain.run([]string{"resume-sign-mail"}), "still paused")
	said(t, recoveredAgain, "Reconcile from earlier backup")
	said(t, recoveredAgain, saved.Restored.ID)

	for _, invalid := range []string{"", "not JSON", `{"archive":"other.age","created":"wrong","sha256":"wrong"}`} {
		if invalid == "" {
			if err := os.Remove(filepath.Join(target.data, signMailProvenance)); err != nil {
				t.Fatal(err)
			}
		} else {
			put(t, target, signMailProvenance, invalid, 0o600)
		}
		target.in = bufio.NewReader(strings.NewReader("reconciled\n"))
		fails(t, target.run([]string{"resume-sign-mail"}), "Sign mail stays paused")
		target.now = func() time.Time { return before.Add(72 * time.Hour) }
		fails(t, target.run([]string{"create"}), "Sign mail stays paused")
		if !target.exists(signMailPause) {
			t.Fatal("invalid provenance cleared the pause")
		}
	}
	// Restore the original checked provenance to exercise the confirmation output.
	put(t, target, signMailProvenance, string(provenance), 0o600)
	target.out.(interface{ Reset() }).Reset()
	target.in = bufio.NewReader(strings.NewReader("no\n"))
	fails(t, target.run([]string{"resume-sign-mail"}), "still paused")
	said(t, target, old)
	said(t, target, before.Format(time.RFC3339))
	said(t, target, hex.EncodeToString(sha[:]))
}

func TestRecoveryDirectoryLockExcludesOfflineOperations(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	started, err := source.lockGuard(syscall.LOCK_SH)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = started.Close() })
	fails(t, source.run([]string{"create"}), "Linchpin is running")
	// The online public-key change still works alongside service locks.
	if err := source.run([]string{"new-key"}); err != nil {
		t.Fatal(err)
	}
	if err := started.Close(); err != nil {
		t.Fatal(err)
	}
	if err := source.prepareGuard(); err != nil {
		t.Fatal(err)
	}
	ready := filepath.Join(source.data, guardReady)
	before, err := os.ReadFile(ready)
	if err != nil {
		t.Fatal(err)
	}
	writer, err := source.lockGuard(syscall.LOCK_EX)
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	if _, err := source.lockGuard(syscall.LOCK_SH); !errors.Is(err, syscall.EWOULDBLOCK) {
		t.Fatalf("the startup lock did not fail immediately: %v", err)
	}
	if err := source.prepareGuard(); err != nil {
		t.Fatal(err)
	}
	after, err := os.ReadFile(ready)
	if err != nil || !bytes.Equal(before, after) {
		t.Fatal("the checker authorized a new start while a recovery writer held the lock")
	}
}

func TestInvalidSignPauseMarkerFailsClosed(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	if err := os.Symlink("missing-file", filepath.Join(source.data, signMailPause)); err != nil {
		t.Fatal(err)
	}
	fails(t, source.run([]string{"create"}), "cannot verify the Sign mail pause")
	fails(t, source.run([]string{"resume-sign-mail"}), "cannot verify the Sign mail pause")
}
