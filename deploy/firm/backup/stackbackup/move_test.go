//go:build linux

package main

import (
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"

	"golang.org/x/sys/unix"
)

// earlierStack is a used stack in Docker volumes, and a new stack that has only the parent data folder.
func earlierStack(t *testing.T) *stack {
	t.Helper()
	earlier, _ := newStack(t, t.TempDir())
	useStack(t, earlier)
	put(t, earlier, "app-state/lock", "", 0o600)
	// It is from before External Plugins and Draft.
	for _, volume := range volumes {
		if !slices.Contains(firstVolumes, volume) {
			if err := os.RemoveAll(filepath.Join(earlier.data, volume)); err != nil {
				t.Fatal(err)
			}
		}
	}
	s, _ := newStack(t, t.TempDir())
	s.data, s.earlier = t.TempDir(), earlier.data
	return s
}

func TestMoveCopiesAllDataAndKeepsTheVolumes(t *testing.T) {
	s := earlierStack(t)
	before := tree(t, s.earlier)
	if err := s.run([]string{"move"}); err != nil {
		t.Fatal(err)
	}
	after := tree(t, s.data)
	for name, content := range before {
		// Both folders and drafts must be there. Only the lock of setup is not data.
		if name != "." && name != "setup-data/"+setupLock && after[name] != content {
			t.Errorf("%s is different after the move", name)
		}
	}
	if len(after) != len(before)-1+len(volumes)-len(firstVolumes) {
		t.Errorf("%d paths became %d", len(before), len(after))
	}
	if now := tree(t, s.earlier); len(now) != len(before) {
		t.Error("the move changed the earlier volumes")
	}
	fails(t, s.run([]string{"move"}), "already has data")
}

func TestMoveRefusals(t *testing.T) {
	for name, c := range map[string]struct {
		change func(*testing.T, *stack)
		want   string
	}{
		"no earlier setup": {func(t *testing.T, s *stack) {
			if err := os.Remove(filepath.Join(s.earlier, "auth-config/auth.json")); err != nil {
				t.Fatal(err)
			}
		}, "no data to move"},
		"new data":           {func(t *testing.T, s *stack) { put(t, s, "auth-state/auth.db", "new", 0o600) }, "already has data"},
		"incomplete restore": {func(t *testing.T, s *stack) { write(t, s.earlier, "setup-data/"+marker) }, "did not finish"},
	} {
		t.Run(name, func(t *testing.T) {
			s := earlierStack(t)
			c.change(t, s)
			fails(t, s.run([]string{"move"}), c.want)
			if s.exists("auth-config/auth.json") {
				t.Error("a refused move wrote data")
			}
		})
	}
	for _, name := range []string{"auth-state", "app-state/lock", "setup-data/" + setupLock} {
		s := earlierStack(t)
		file, err := os.Open(filepath.Join(s.earlier, name))
		if err != nil {
			t.Fatal(err)
		}
		if err = syscall.Flock(int(file.Fd()), syscall.LOCK_EX); err != nil {
			t.Fatal(err)
		}
		fails(t, s.run([]string{"move"}), "is running")
		_ = file.Close()
	}
}

func TestInterruptedMoveStartsAgain(t *testing.T) {
	s := earlierStack(t)
	link := filepath.Join(s.earlier, "share-state/link")
	if err := os.Symlink("/etc/passwd", link); err != nil {
		t.Fatal(err)
	}
	fails(t, s.run([]string{"move"}), "did not finish")
	if s.exists("auth-config/auth.json") || !s.recovering() {
		t.Error("programs can start on half-moved data")
	}
	if err := os.Remove(link); err != nil {
		t.Fatal(err)
	}
	if err := s.run([]string{"move"}); err != nil {
		t.Fatal(err)
	}
	if got := tree(t, s.data)["auth-state/auth.db"]; !strings.HasSuffix(got, "people") || s.recovering() {
		t.Error("the second move is not complete")
	}
}

// The person started Linchpin after an interruption in the last step, and its data changed.
func TestMoveContinuesAndKeepsNewerData(t *testing.T) {
	s := earlierStack(t)
	if err := s.run([]string{"move"}); err != nil {
		t.Fatal(err)
	}
	want := tree(t, s.data)
	back := func(name string) {
		if err := os.Rename(filepath.Join(s.data, name), filepath.Join(s.data, staging, name)); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.MkdirAll(filepath.Join(s.data, staging, "setup-data"), 0o700); err != nil {
		t.Fatal(err)
	}
	write(t, s.data, checked)
	put(t, s, "setup-data/"+marker, byMove, 0o600)
	back("share-config")
	back("tailnet-state")
	put(t, s, "auth-state/auth.db", "one more person", 0o600)
	put(t, s, "tailnet-state/tailscaled.state", "unused device", 0o600)
	fails(t, s.run([]string{"restore"}), "Run the move again")
	if err := s.run([]string{"move"}); err != nil {
		t.Fatal(err)
	}
	got := tree(t, s.data)
	if !strings.HasSuffix(got["auth-state/auth.db"], "one more person") {
		t.Error("the move removed newer data")
	}
	delete(want, "auth-state/auth.db")
	delete(got, "auth-state/auth.db")
	if !maps.Equal(got, want) {
		t.Error("the move is not complete")
	}
}

// A move cannot use an old staged copy or clear a marker owned by restore.
func TestAnOldCopyIsNotUsed(t *testing.T) {
	s := earlierStack(t)
	put(t, s, "auth-state/auth.db", "restored", 0o600)
	put(t, s, checked, "", 0o600)
	put(t, s, "setup-data/"+marker, "", 0o600)
	put(t, s, staging+"/auth-state/auth.db", "old copy", 0o600)
	fails(t, s.run([]string{"move"}), "another recovery did not finish")
	if !s.exists(legacyMarker) {
		t.Fatal("move cleared a restore marker")
	}
}

func TestMoveFindsAShareThatRuns(t *testing.T) {
	s := earlierStack(t)
	path := filepath.Join(s.earlier, "share-state/share.sqlite-shm")
	if err := os.WriteFile(path, make([]byte, 200), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	// The byte that each SQLite connection locks. This kind of lock is not the one of this process.
	if err = unix.FcntlFlock(file.Fd(), unix.F_OFD_SETLK, &unix.Flock_t{Type: unix.F_RDLCK, Start: 128, Len: 1}); err != nil {
		t.Fatal(err)
	}
	fails(t, s.run([]string{"move"}), "is running")
}

func TestProgramsGetTheUserOfTheStack(t *testing.T) {
	user := owner{1000, 1001}
	for uid, want := range map[int][2]int{0: {0, 0}, 10001: {1000, 1001}} {
		header, err := headerOf("x", stat(t))
		if err != nil {
			t.Fatal(err)
		}
		header.Uid, header.Gid = uid, uid
		user.apply(header)
		if header.Uid != want[0] || header.Gid != want[1] {
			t.Errorf("user %d became %d:%d", uid, header.Uid, header.Gid)
		}
	}
}

func TestTheUserMustOwnTheStack(t *testing.T) {
	folder := t.TempDir()
	if err := (owner{uid: os.Getuid()}).check(folder); err != nil {
		t.Error(err)
	}
	if os.Getuid() != 0 {
		fails(t, owner{uid: os.Getuid() + 1}.check(folder), "set RUN_UID=")
	}
}

func stat(t *testing.T) os.FileInfo {
	t.Helper()
	info, err := os.Lstat(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	return info
}

func write(t *testing.T, folder, name string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(folder, name), nil, 0o600); err != nil {
		t.Fatal(err)
	}
}
