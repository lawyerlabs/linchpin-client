//go:build linux

package main

import (
	"archive/tar"
	"bufio"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"testing"

	"filippo.io/age"
)

const (
	person = "app-state/capture/staff/first/"
	other  = "app-state/capture/staff/second/"
)

// useCapture adds synthetic recordings of two people, and the model, in the layout of the app.
func useCapture(t *testing.T, s *stack) {
	t.Helper()
	put(t, s, "app-config/app.json", `{"capture":{"data_dir":"/instance/app-state/capture","model_dir":"/instance/config/models/whisper-tiny"}}`, 0o600)
	put(t, s, "app-config/models/whisper-tiny/model.safetensors", "synthetic model", 0o600)
	put(t, s, "app-state/capture/capture.key", strings.Repeat("k", 32), 0o600)
	put(t, s, "app-state/capture/lock", "", 0o600)
	put(t, s, "app-state/capture/.tmp-key-1", "left by a stopped write", 0o600)
	put(t, s, person+"recordings.sqlite", "sealed words", 0o600)
	put(t, s, person+"recordings.sqlite-journal", "journal", 0o600)
	put(t, s, person+"audio/session-0.bin", "sealed audio 0", 0o600)
	put(t, s, person+"audio/session-1.bin", "sealed audio 1", 0o600)
	put(t, s, person+"audio/.tmp-2", "left by a stopped write", 0o600)
	put(t, s, other+"recordings.sqlite", "sealed words of another", 0o600)
	put(t, s, other+"audio/session-0.bin", "sealed audio of another", 0o600)
}

func captureBackup(t *testing.T) (source *stack, key string) {
	t.Helper()
	source, out := newStack(t, t.TempDir())
	useStack(t, source)
	useCapture(t, source)
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
	return source, regexp.MustCompile(`AGE-SECRET-KEY-1[A-Z0-9]+`).FindString(out.String())
}

func said(t *testing.T, s *stack, want string) {
	t.Helper()
	if got := s.out.(interface{ String() string }).String(); !strings.Contains(got, want) {
		t.Fatalf("want %q in the output:\n%s", want, got)
	}
}

func TestRehearsalRestoresCaptureIntoANewFolder(t *testing.T) {
	source, key := captureBackup(t)
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"check"}); err != nil {
		t.Fatal(err)
	}
	said(t, target, "its key are in this backup. Audio parts: 3.")
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	want, got := tree(t, source.data), tree(t, target.data)
	for name := range want {
		if !strings.HasPrefix(name, "app-state/capture") && !strings.HasPrefix(name, "app-config") {
			continue
		}
		temporary := name == "app-state/capture/lock" || strings.HasPrefix(filepath.Base(name), ".tmp-")
		if temporary && got[name] != "" {
			t.Errorf("%s is in the backup", name)
		}
		if !temporary && got[name] != want[name] {
			t.Errorf("%s or its mode is different after the restore", name)
		}
	}
	if got["app-state/capture/capture.key"][:10] != "-rw-------" {
		t.Error("the key has another mode")
	}
}

// writeAs makes an archive of an earlier format from the source.
func writeAs(t *testing.T, source *stack, version int) (key string) {
	t.Helper()
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(source.data)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	file, err := os.Create(filepath.Join(source.backups, prefix+"20250101-000000"+suffix))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if _, err = writeArchive(file, root, manifest{Format: format, Version: version, Hostname: host, Image: "image:1"}, identity.Recipient()); err != nil {
		t.Fatal(err)
	}
	return identity.String()
}

func TestABackupFromBeforeCaptureWarnsAndDestroysNothing(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	if err := os.RemoveAll(filepath.Join(source.data, "app-state/drafts")); err != nil {
		t.Fatal(err)
	}
	key := writeAs(t, source, 5)

	// An installation with recordings keeps them.
	used := restoreTarget(t, source, key)
	useStack(t, used)
	useCapture(t, used)
	before := tree(t, used.data)
	fails(t, used.run([]string{"restore"}), "already has data")
	after := tree(t, used.data)
	for name := range before {
		if after[name] != before[name] {
			t.Errorf("the refused restore changed %s", name)
		}
	}

	target := restoreTarget(t, source, key)
	if err := target.run([]string{"check"}); err != nil {
		t.Fatal(err)
	}
	said(t, target, noCapture)
	said(t, target, noSignDrafts)
	target.out.(interface{ Reset() }).Reset()
	target.in = bufio.NewReader(strings.NewReader("no\n"))
	before = tree(t, target.data)
	fails(t, target.run([]string{"restore"}), "nothing was restored")
	if len(tree(t, target.data)) != len(before) {
		t.Error("the refused restore changed the folder")
	}
	output := target.out.(interface{ String() string }).String()
	if warning, question := strings.Index(output, noCapture), strings.Index(output, "Type yes"); warning < 0 || warning > question {
		t.Errorf("the warning is not before the question:\n%s", output)
	}
	target.in = bufio.NewReader(strings.NewReader("yes\n"))
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	if !target.exists(record+"signed.bin") || target.exists("app-state/drafts") {
		t.Fatal("the earlier backup should restore filed Sign records only")
	}
}

func TestAnEarlierFormatCannotHaveCaptureData(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	useCapture(t, source)
	key := writeAs(t, source, 5)
	target := restoreTarget(t, source, key)
	fails(t, target.run([]string{"restore"}), "not permitted")
}

func TestBackupRefusesRatherThanOmitsRecordings(t *testing.T) {
	for name, c := range map[string]struct {
		change func(t *testing.T, s *stack)
		want   string
	}{
		"another folder": {func(t *testing.T, s *stack) {
			put(t, s, "app-config/app.json", `{"capture":{"data_dir":"/instance/app-state/recordings"}}`, 0o600)
		}, "capture.data_dir"},
		"no key": {func(t *testing.T, s *stack) {
			if err := os.Remove(filepath.Join(s.data, "app-state/capture/capture.key")); err != nil {
				t.Fatal(err)
			}
		}, "capture.key is missing"},
		"Capture runs": {func(t *testing.T, s *stack) {
			// The lock that the app takes: Rust's File::try_lock is flock on Linux.
			file, err := os.Open(filepath.Join(s.data, "app-state/capture/lock"))
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = file.Close() })
			if err = syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
				t.Fatal(err)
			}
		}, "is running"},
	} {
		t.Run(name, func(t *testing.T) {
			source, _ := captureBackup(t)
			source.backups = t.TempDir()
			c.change(t, source)
			fails(t, source.run([]string{"create"}), c.want)
			if left, err := os.ReadDir(source.backups); err != nil || len(left) != 0 {
				t.Errorf("the refused backup left a file: %v %v", left, err)
			}
		})
	}
}

func TestBackupNeedsNoKeyBeforeAnyRecording(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	if err := os.MkdirAll(filepath.Join(source.data, "app-state/capture/staff"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := source.run([]string{"create"}); err != nil {
		t.Fatal(err)
	}
}

func TestRestoreRefusesAFullDiskAndChangesNothing(t *testing.T) {
	source, key := captureBackup(t)
	target := restoreTarget(t, source, key)
	target.free = func(string) (uint64, error) { return 1000, nil }
	before := tree(t, target.data)
	fails(t, target.run([]string{"restore"}), "not enough free disk space")
	if len(tree(t, target.data)) != len(before) {
		t.Error("the refused restore changed the folder")
	}
	// What an interrupted attempt wrote counts as free, because the next one removes it.
	put(t, target, "setup-data/"+marker, "", 0o600)
	put(t, target, "share-state/blob", strings.Repeat("x", 4<<20), 0o600)
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
}

// The new computer can run Linchpin as another user. A test that is not root cannot give a file to
// another user, so a restore that keeps the owner of the archive fails here.
func TestRestoreGivesCaptureToTheAppUser(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root can give a file to each user")
	}
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		t.Fatal(err)
	}
	source, _ := newStack(t, t.TempDir())
	path := filepath.Join(source.backups, prefix+"20250101-000000"+suffix)
	file, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	encrypted, err := age.Encrypt(file, identity.Recipient())
	if err != nil {
		t.Fatal(err)
	}
	archive := tar.NewWriter(encrypted)
	head, _ := json.Marshal(manifest{Format: format, Version: version, Hostname: host, Image: "image:1"})
	headers := []tar.Header{{Typeflag: tar.TypeReg, Name: manifestName, Mode: 0o600, Size: int64(len(head))}}
	names := []string{}
	for _, volume := range volumes {
		names = append(names, volume+"/")
		if volume == "app-state" {
			names = append(names, "app-state/capture/", "app-state/capture/capture.key")
		}
	}
	for _, name := range names {
		header := tar.Header{Typeflag: tar.TypeDir, Name: name, Mode: 0o700, Uid: os.Getuid() + 1, Gid: os.Getgid() + 1}
		if !strings.HasSuffix(name, "/") {
			header.Typeflag, header.Mode = tar.TypeReg, 0o600
		}
		headers = append(headers, header)
	}
	for i := range headers {
		if err = archive.WriteHeader(&headers[i]); err != nil {
			t.Fatal(err)
		}
		if i == 0 {
			if _, err = archive.Write(head); err != nil {
				t.Fatal(err)
			}
		}
	}
	if err = errors.Join(archive.Close(), encrypted.Close()); err != nil {
		t.Fatal(err)
	}
	target := restoreTarget(t, source, identity.String())
	if err = target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(filepath.Join(target.data, "app-state/capture/capture.key"))
	if err != nil {
		t.Fatal(err)
	}
	stat := info.Sys().(*syscall.Stat_t)
	if info.Mode() != fs.FileMode(0o600) || int(stat.Uid) != os.Getuid() || int(stat.Gid) != os.Getgid() {
		t.Errorf("the key has the mode %v and the owner %d:%d", info.Mode(), stat.Uid, stat.Gid)
	}
}

func TestCaptureOnlyFormat6WarnsAboutMissingSignRecovery(t *testing.T) {
	source, _ := newStack(t, t.TempDir())
	useStack(t, source)
	useCapture(t, source)
	if err := os.RemoveAll(filepath.Join(source.data, "app-state/drafts")); err != nil {
		t.Fatal(err)
	}
	key := writeAs(t, source, 6)
	target := restoreTarget(t, source, key)
	if err := target.run([]string{"check"}); err != nil {
		t.Fatal(err)
	}
	said(t, target, noSignDrafts)
	said(t, target, "Audio parts: 3.")
	target.out.(interface{ Reset() }).Reset()
	if err := target.run([]string{"restore"}); err != nil {
		t.Fatal(err)
	}
	output := target.out.(interface{ String() string }).String()
	if warning, question := strings.Index(output, noSignDrafts), strings.Index(output, "Type yes"); warning < 0 || warning > question {
		t.Error("Sign recovery omission must be shown before confirming restore")
	}
	if !target.exists(record+"signed.bin") || !target.exists("app-state/"+captureKey) {
		t.Fatal("legacy format 6 must retain Capture and filed Sign records")
	}
}
