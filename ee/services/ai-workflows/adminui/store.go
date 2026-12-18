//go:build linux

package adminui

import (
	"bytes"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"syscall"
	"time"

	"github.com/go-webauthn/webauthn/webauthn"
	"golang.org/x/sys/unix"
)

const stateFile = "admin.json"
const markerFile = "installation.json"
const stateVersion = 2

type state struct {
	Version                          int
	Installation, Origin, RPID, Firm string
	User                             []byte
	Credential                       *webauthn.Credential
	Additional                       []adminRecord `json:",omitempty"`
}

const maxAdditional = 15
const maxRecoveryAdditional = maxAdditional + 1 // one extra slot is reserved for lockout recovery

type adminRecord struct {
	User       []byte
	Credential *webauthn.Credential
}

// The original fields remain the first admin's record. Older stores already
// have everything needed to sign in and issue the first additional invitation.
func (s state) owner(handle []byte) (int, admin) {
	if s.Credential != nil && bytes.Equal(s.User, handle) {
		return 0, admin{s.User, s.Credential}
	}
	for i, entry := range s.Additional {
		if bytes.Equal(entry.User, handle) {
			return i + 1, admin{entry.User, entry.Credential}
		}
	}
	return -1, admin{}
}

func (s state) registered(id []byte) bool {
	if s.Credential != nil && bytes.Equal(s.Credential.ID, id) {
		return true
	}
	for _, entry := range s.Additional {
		if bytes.Equal(entry.Credential.ID, id) {
			return true
		}
	}
	return false
}

func (s state) validAdditional() bool {
	if len(s.Additional) == 0 {
		return true
	}
	if s.Credential == nil || len(s.Additional) > maxRecoveryAdditional {
		return false
	}
	users := map[string]bool{string(s.User): true}
	keys := map[string]bool{string(s.Credential.ID): true}
	for _, entry := range s.Additional {
		if len(entry.User) != 32 || entry.Credential == nil || len(entry.Credential.ID) == 0 || len(entry.Credential.PublicKey) == 0 || users[string(entry.User)] || keys[string(entry.Credential.ID)] {
			return false
		}
		users[string(entry.User)] = true
		keys[string(entry.Credential.ID)] = true
	}
	return true
}

// Issuing, replacing and consuming codes only write this record; restoring
// the credential record alone cannot return a code to its earlier state.
type installation struct {
	ID        string
	Enrolled  bool
	Code      [32]byte
	CodeUntil time.Time
}

// Initialize is explicit and never overwrites any part of an existing installation.
func Initialize(cfg Config) error {
	if _, err := validateOrigin(cfg); err != nil {
		return err
	}
	lock, err := lockStore(cfg.StateDir)
	if err != nil {
		return err
	}
	defer lock.Close()
	for _, name := range []string{markerFile, stateFile} {
		if _, err := os.Lstat(filepath.Join(cfg.StateDir, name)); !errors.Is(err, os.ErrNotExist) {
			return errors.New("initialization requires a new directory without admin installation files")
		}
	}
	id := token()
	// Persist the independent marker first. An interrupted init never becomes a fresh install at startup.
	if err := writeRecord(cfg.StateDir, markerFile, installation{ID: id}); err != nil {
		return err
	}
	return writeState(cfg.StateDir, state{Version: stateVersion, Installation: id, Origin: cfg.Origin, RPID: cfg.RPID, Firm: cfg.Firm})
}

func openStore(cfg Config) (state, installation, *os.File, error) {
	lock, err := lockStore(cfg.StateDir)
	if err != nil {
		return state{}, installation{}, nil, err
	}
	s, marker, err := load(cfg)
	if err != nil {
		lock.Close()
		return state{}, installation{}, nil, err
	}
	return s, marker, lock, nil
}

// An exclusive lock covers the process lifetime, including operator commands.
// The lock file is never replaced.
func lockStore(dir string) (*os.File, error) {
	if !filepath.IsAbs(dir) {
		return nil, errors.New("state directory must be absolute")
	}
	info, err := os.Lstat(dir)
	if err != nil {
		return nil, err
	}
	owner, ok := info.Sys().(*syscall.Stat_t)
	if !info.IsDir() || info.Mode().Perm() != 0700 || !ok || int(owner.Uid) != os.Geteuid() {
		return nil, errors.New("state directory must be a private mode-0700 directory owned by the admin process user")
	}
	lock, err := os.OpenFile(filepath.Join(dir, "lock"), os.O_CREATE|os.O_RDWR|unix.O_NOFOLLOW, 0600)
	if err != nil {
		return nil, err
	}
	if err := unix.Flock(int(lock.Fd()), unix.LOCK_EX|unix.LOCK_NB); err != nil {
		lock.Close()
		return nil, errors.New("cannot exclusively lock admin state; stop any running admin process first")
	}
	return lock, nil
}

func load(cfg Config) (state, installation, error) {
	var s state
	var marker installation
	if err := readRecord(cfg.StateDir, markerFile, &marker); err != nil {
		return s, marker, err
	}
	if err := readRecord(cfg.StateDir, stateFile, &s); err != nil {
		return s, marker, err
	}
	if len(marker.ID) != 43 || marker.ID != s.Installation || marker.Enrolled != (s.Credential != nil) || s.Version != stateVersion ||
		s.Origin != cfg.Origin || s.RPID != cfg.RPID || s.Firm != cfg.Firm || ((marker.Code == [32]byte{}) != marker.CodeUntil.IsZero()) ||
		(s.Credential != nil && (len(s.User) != 32 || len(s.Credential.ID) == 0 || len(s.Credential.PublicKey) == 0 || !marker.CodeUntil.IsZero())) ||
		(s.Credential == nil && len(s.User) != 0) || !s.validAdditional() {
		return s, marker, errors.New("invalid admin state, possible rollback, or deployment binding mismatch")
	}
	return s, marker, nil
}

func readRecord(dir, name string, v any) error {
	f, err := os.OpenFile(filepath.Join(dir, name), os.O_RDONLY|unix.O_NOFOLLOW|unix.O_NONBLOCK, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() || info.Mode().Perm() != 0600 || info.Size() > 1<<20 {
		return errors.New("invalid admin record permissions, type or size")
	}
	d := json.NewDecoder(io.LimitReader(f, 1<<20))
	d.DisallowUnknownFields()
	if err := d.Decode(v); err != nil {
		return err
	}
	if d.Decode(new(any)) != io.EOF {
		return errors.New("trailing data in admin record")
	}
	return nil
}

func writeState(dir string, s state) error { return writeRecord(dir, stateFile, s) }

func writeRecord(dir, name string, v any) error {
	d, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer d.Close()
	f, err := os.CreateTemp(dir, ".admin-*")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if err = json.NewEncoder(f).Encode(v); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if err = os.Rename(f.Name(), filepath.Join(dir, name)); err != nil {
		return err
	}
	return d.Sync()
}
