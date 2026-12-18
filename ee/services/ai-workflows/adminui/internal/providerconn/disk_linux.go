package providerconn

import (
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"syscall"

	"golang.org/x/sys/unix"
)

const (
	dataFile        = "providers.enc"
	installFile     = "providers.install"
	snapshotVersion = 1
	maxSnapshot     = 2 << 20
)

type diskStore struct{ dir, lock *os.File }

// Initialize is an explicit offline operation and never overwrites either part
// of provider state. Persist the independent marker first: a partial init is
// not a fresh deployment on startup or on a subsequent initialize command.
func Initialize(cfg Config) error {
	s, err := prepare(cfg)
	if err != nil {
		return err
	}
	defer s.Close()
	for _, name := range []string{installFile, dataFile} {
		if _, err := os.Lstat(filepath.Join(cfg.Dir, name)); !errors.Is(err, os.ErrNotExist) {
			return errors.New("provider initialization requires neither provider state file to exist")
		}
	}
	s.installation = randomToken()
	if _, err := s.writeEncrypted(installFile, []byte(s.installation), s.markerBinding()); err != nil {
		return ErrUnavailable
	}
	if _, err := s.persist(s.data); err != nil {
		return ErrUnavailable
	}
	return nil
}

// Open never provisions state or a key. Both independently persisted records
// must exist, authenticate, and agree with the parent admin installation.
func Open(cfg Config) (*Store, error) {
	// No previous notice has shipped. When the text changes, add only the
	// exact reviewed IDs to historical; never accept an arbitrary version.
	return openWithDisclosure(cfg, disclosurePolicy{current: DisclosureVersion})
}

func openWithDisclosure(cfg Config, disclosure disclosurePolicy) (*Store, error) {
	if cfg.Admit == nil || disclosure.current == "" {
		return nil, ErrInvalid
	}
	s, err := prepare(cfg)
	if err != nil {
		return nil, err
	}
	s.disclosure = disclosure
	if err := s.load(); err != nil {
		_ = s.Close()
		return nil, err
	}
	return s, nil
}

func prepare(cfg Config) (*Store, error) {
	if !filepath.IsAbs(cfg.Dir) || !filepath.IsAbs(cfg.KeyFile) || cfg.Firm == "" || len(cfg.Firm) > 128 || !validToken(cfg.Installation) || !validOrigin(cfg.Origin) {
		return nil, ErrInvalid
	}
	dir, err := os.Lstat(cfg.Dir)
	if err != nil || dir.Mode() != os.ModeDir|0700 || !owned(dir) {
		return nil, errors.New("provider state requires a private service-owned directory")
	}
	key, err := readPrivate(cfg.KeyFile, 32)
	defer clear(key)
	if err != nil || len(key) != 32 {
		return nil, errors.New("provider state requires a service-owned 32-byte binary key file with mode 0600")
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, ErrUnavailable
	}
	box, err := cipher.NewGCMWithRandomNonce(block)
	if err != nil {
		return nil, ErrUnavailable
	}
	d, err := os.Open(cfg.Dir)
	if err != nil {
		return nil, ErrUnavailable
	}
	lock, err := lockDisk(cfg.Dir)
	if err != nil {
		_ = d.Close()
		return nil, err
	}
	return newStore(cfg, &diskStore{d, lock}, box), nil
}

func owned(info os.FileInfo) bool {
	stat, ok := info.Sys().(*syscall.Stat_t)
	return ok && int(stat.Uid) == os.Geteuid()
}

func lockDisk(dir string) (*os.File, error) {
	f, err := os.OpenFile(filepath.Join(dir, "providers.lock"), os.O_CREATE|os.O_RDWR|unix.O_NOFOLLOW|unix.O_NONBLOCK, 0600)
	if err != nil {
		return nil, ErrUnavailable
	}
	info, err := f.Stat()
	if err != nil || info.Mode() != 0600 || !owned(info) || unix.Flock(int(f.Fd()), unix.LOCK_EX|unix.LOCK_NB) != nil {
		_ = f.Close()
		return nil, errors.New("cannot exclusively lock provider state")
	}
	return f, nil
}

func readPrivate(path string, limit int64) ([]byte, error) {
	f, err := os.OpenFile(path, os.O_RDONLY|unix.O_NOFOLLOW|unix.O_NONBLOCK, 0)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || info.Mode() != 0600 || !owned(info) || info.Size() > limit {
		return nil, ErrUnavailable
	}
	b, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || int64(len(b)) > limit {
		clear(b)
		return nil, ErrUnavailable
	}
	return b, nil
}

func (s *Store) markerBinding() []byte {
	return []byte("linchpin-provider-install-v1\x00" + s.cfg.Installation + "\x00" + s.cfg.Origin + "\x00" + s.cfg.Firm)
}

func (s *Store) binding() []byte {
	return append([]byte("linchpin-provider-state-v1\x00"+s.installation+"\x00"), s.markerBinding()...)
}

func (s *Store) load() error {
	marker, err := s.readEncrypted(installFile, 256, s.markerBinding())
	if err != nil || !validToken(string(marker)) {
		return errors.New("provider installation marker missing or invalid; check provisioning or restore")
	}
	s.installation = string(marker)
	plain, err := s.readEncrypted(dataFile, maxSnapshot, s.binding())
	if err != nil {
		return errors.New("provider snapshot missing or invalid; check provisioning or restore")
	}
	defer clear(plain)
	d := json.NewDecoder(bytes.NewReader(plain))
	d.DisallowUnknownFields()
	if d.Decode(&s.data) != nil || d.Decode(new(any)) != io.EOF || !s.data.valid(s.disclosure) {
		return errors.New("provider snapshot schema or invariants invalid")
	}
	return nil
}

func (s *Store) readEncrypted(name string, maxBytes int64, binding []byte) ([]byte, error) {
	data, err := readPrivate(filepath.Join(s.cfg.Dir, name), maxBytes)
	if err != nil {
		return nil, err
	}
	return s.cipher.Open(nil, nil, data, binding)
}

func (s *Store) persist(next snapshot) (renamed bool, err error) {
	plain, err := json.Marshal(next)
	if err != nil {
		return false, err
	}
	defer clear(plain)
	return s.writeEncrypted(dataFile, plain, s.binding())
}

func (s *Store) writeEncrypted(name string, plain, binding []byte) (bool, error) {
	data := s.cipher.Seal(nil, nil, plain, binding)
	if len(data) > maxSnapshot {
		return false, ErrUnavailable
	}
	f, err := os.CreateTemp(s.cfg.Dir, ".providers-*")
	if err != nil {
		return false, err
	}
	defer os.Remove(f.Name())
	_, writeErr := f.Write(data)
	syncErr := f.Sync()
	if err := errors.Join(writeErr, syncErr, f.Close()); err != nil {
		return false, err
	}
	if err := os.Rename(f.Name(), filepath.Join(s.cfg.Dir, name)); err != nil {
		return false, err
	}
	return true, s.disk.dir.Sync()
}

func (s *Store) Close() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.closeLocked()
}

func (s *Store) closeLocked() error {
	if s.disk == nil {
		return nil
	}
	err := errors.Join(s.disk.dir.Close(), s.disk.lock.Close())
	s.disk, s.cipher, s.data, s.pending = nil, nil, snapshot{}, nil
	return err
}
