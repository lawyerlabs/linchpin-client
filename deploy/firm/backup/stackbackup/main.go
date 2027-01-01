//go:build linux

// Command linchpin-backup backs up and restores the staff stack of deploy/compose. The stack's
// Compose file runs it. The firm holds the only key that opens a backup: the stack keeps the
// public half, so it can make backups but cannot read them.
package main

import (
	"archive/tar"
	"bufio"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"maps"
	"net"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"time"

	"filippo.io/age"
	"golang.org/x/sys/unix"
)

const (
	// The guard directory is mounted read-only by services and contains no firm data.
	marker             = ".restore-incomplete"
	guard              = "restore-guard"
	guardMarker        = guard + "/" + marker
	guardReady         = guard + "/ready"
	signMailProvenance = "setup-data/sign-mail-snapshot.json"
	legacyMarker       = "setup-data/" + marker
	signMailPause      = guard + "/sign-mail-paused"
	// setupLock is the lock that desktop-setup.py holds.
	setupLock     = ".install.lock"
	recipientFile = "setup-data/backup-recipient"
	prefix        = "linchpin-backup-"
	suffix        = ".age"
)

type stack struct {
	data      string // one folder for each volume
	earlier   string // the Docker volumes of a stack from before the data folders
	owner     owner
	backups   string
	hostname  string
	image     string
	listeners []string // "network address" of each program that must be stopped
	in        *bufio.Reader
	secret    func(prompt string) (string, error)
	out       io.Writer
	now       func() time.Time
	free      func(folder string) (uint64, error) // nil asks the system
}

// captureDataDir is data/app-state/capture as the app sees it.
const captureDataDir = "/instance/app-state/capture"
const signStateDir = "/instance/app-state"

func main() {
	in := bufio.NewReader(os.Stdin)
	s := stack{
		data: "/data", earlier: "/earlier", backups: "/backups", hostname: os.Getenv("TS_HOSTNAME"), image: os.Getenv("LINCHPIN_IMAGE"),
		listeners: []string{"tcp 127.0.0.2:8080", "tcp 127.0.0.2:7000", "tcp 127.0.0.2:8081", "tcp 127.0.0.2:8784", "tcp 127.0.0.2:8785",
			"unix /run/linchpin-tailscale/tailscaled.sock", "unix /run/linchpin-share-tailscale/tailscaled.sock",
			"unix /run/earlier-tailscale/tailscaled.sock", "unix /run/earlier-share-tailscale/tailscaled.sock"},
		in: in, out: os.Stdout, now: time.Now,
	}
	s.secret = func(prompt string) (string, error) { return readHidden(in, s.out, prompt) }
	for name, id := range map[string]*int{"RUN_UID": &s.owner.uid, "RUN_GID": &s.owner.gid} {
		value, err := strconv.Atoi(os.Getenv(name))
		if err != nil || value <= 0 {
			fmt.Fprintf(os.Stderr, "\nset %s in the file .env to the user that owns this folder, not to root\n", name)
			os.Exit(1)
		}
		*id = value
	}
	if err := s.owner.check("/stack.yaml"); err != nil {
		fmt.Fprintf(os.Stderr, "\n%v\n", err)
		os.Exit(1)
	}
	if err := s.run(os.Args[1:]); err != nil {
		fmt.Fprintf(os.Stderr, "\n%v\n", err)
		os.Exit(1)
	}
}

func (s *stack) run(arguments []string) error {
	command, name := "", ""
	if len(arguments) > 0 {
		command = arguments[0]
	}
	if len(arguments) == 2 {
		name = arguments[1]
	}
	switch {
	case command == "create" && len(arguments) == 1:
		return s.create()
	case command == "new-key" && len(arguments) == 1:
		return s.newKey()
	case command == "check" && len(arguments) <= 2:
		return s.check(name)
	case command == "restore" && len(arguments) <= 2:
		return s.restore(name)
	case command == "watch-guard" && len(arguments) == 1:
		return s.watchGuard()
	case command == "resume-sign-mail" && len(arguments) == 1:
		return s.resumeSignMail()
	case command == "move" && len(arguments) == 1:
		return s.move()
	}
	return errors.New("use one of these commands: backup, backup check [FILE], backup new-key, backup resume-sign-mail, restore [FILE], move")
}

// readHidden reads one line from the terminal and does not show it.
func readHidden(in *bufio.Reader, out io.Writer, prompt string) (string, error) {
	settings, err := unix.IoctlGetTermios(int(os.Stdin.Fd()), unix.TCGETS)
	if err != nil {
		return "", errors.New("run this command in your own terminal. It asks for the recovery key")
	}
	hidden := *settings
	hidden.Lflag &^= unix.ECHO
	if err = unix.IoctlSetTermios(int(os.Stdin.Fd()), unix.TCSETS, &hidden); err != nil {
		return "", err
	}
	fmt.Fprint(out, prompt)
	line, err := in.ReadString('\n')
	fmt.Fprintln(out)
	return line, errors.Join(err, unix.IoctlSetTermios(int(os.Stdin.Fd()), unix.TCSETS, settings))
}

func (s *stack) askKey() (*age.X25519Identity, error) {
	for {
		line, err := s.secret("Recovery key (not shown): ")
		if err != nil {
			return nil, err
		}
		identity, err := age.ParseX25519Identity(strings.ToUpper(strings.TrimSpace(line)))
		if err == nil {
			return identity, nil
		}
		fmt.Fprintln(s.out, "That is not a complete recovery key. Try again. To stop, press Ctrl+C.")
	}
}

// lock proves that the stack is stopped, and keeps setup and Auth from starting until release.
func (s *stack) lock() (release func(), err error) {
	running := errors.New("Linchpin is running. Stop it first:\n  docker compose stop")
	for _, listener := range s.listeners {
		network, address, _ := strings.Cut(listener, " ")
		if connection, err := net.DialTimeout(network, address, 2*time.Second); err == nil {
			_ = connection.Close()
			return nil, running
		}
	}
	guardFile, err := s.lockGuard(syscall.LOCK_EX)
	if errors.Is(err, syscall.EWOULDBLOCK) {
		return nil, running
	}
	if err != nil {
		return nil, err
	}
	held := []*os.File{guardFile}
	release = func() {
		for _, file := range held {
			_ = file.Close()
		}
	}
	// Setup, Auth and the Assistant stores hold advisory locks while they run.
	paths := s.locks()
	if err := s.checkAssistantFolders(); err != nil {
		release()
		return nil, err
	}
	for _, state := range []string{assistantFolder + "/state", "draft-state"} {
		if err := fs.WalkDir(os.DirFS(s.data), state, func(name string, entry fs.DirEntry, err error) error {
			if name == state && errors.Is(err, fs.ErrNotExist) {
				return nil
			}
			if err != nil {
				return err
			}
			if entry.Name() == "lock" && entry.Type().IsRegular() {
				paths = append(paths, filepath.Join(s.data, name))
			}
			return nil
		}); err != nil {
			release()
			return nil, err
		}
	}
	for _, path := range paths {
		file, err := os.Open(path)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err == nil {
			held = append(held, file)
			err = syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
		}
		if errors.Is(err, syscall.EWOULDBLOCK) {
			err = running
		}
		if err != nil {
			release()
			return nil, err
		}
	}
	// Share has no lock of its own, but an open SQLite database in WAL mode has one. This also finds
	// a Share that runs in another network.
	for _, folder := range []string{s.data, s.earlier} {
		if used, err := inUse(filepath.Join(folder, "share-state/share.sqlite-shm")); used || err != nil {
			release()
			return nil, errors.Join(err, running)
		}
	}
	return release, nil
}

// inUse reports whether another process has a lock on a part of the file.
func inUse(path string) (bool, error) {
	file, err := os.Open(path)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, err
	}
	defer file.Close()
	lock := unix.Flock_t{Type: unix.F_WRLCK}
	err = unix.FcntlFlock(file.Fd(), unix.F_GETLK, &lock)
	return lock.Type != unix.F_UNLCK, err
}

func (s *stack) locks() []string {
	paths := []string{filepath.Join(s.data, "setup-data", setupLock), filepath.Join(s.data, "auth-state"),
		// Capture locks this file while it can write.
		filepath.Join(s.data, "app-state", captureLock),
		filepath.Join(s.data, "app-state", "lock")}
	if s.earlier != "" {
		paths = append(paths, filepath.Join(s.earlier, "setup-data", setupLock), filepath.Join(s.earlier, "auth-state"),
			// The app locks this file while it runs.
			filepath.Join(s.earlier, "app-state", "lock"))
	}
	return paths
}

func (s *stack) exists(name string) bool {
	_, err := os.Lstat(filepath.Join(s.data, name))
	return err == nil
}

// checkAppState refuses a backup that would omit app state or leave recordings unreadable.
func (s *stack) checkAppState() error {
	config, err := os.ReadFile(filepath.Join(s.data, "app-config/app.json"))
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if err == nil {
		var app struct {
			Capture *struct {
				DataDir string `json:"data_dir"`
			} `json:"capture"`
			Sign *struct {
				StateDir string `json:"state_dir"`
			} `json:"sign"`
		}
		if err = json.Unmarshal(config, &app); err != nil {
			return fmt.Errorf("data/app-config/app.json: %w", err)
		}
		if app.Sign != nil && app.Sign.StateDir != signStateDir {
			return errors.New("no backup was made: in data/app-config/app.json, sign.state_dir is not " + signStateDir +
				". The backup would not include the Sign drafts and records")
		}
		if app.Capture != nil && app.Capture.DataDir != captureDataDir {
			return errors.New("no backup was made: in data/app-config/app.json, capture.data_dir is not " + captureDataDir +
				". The backup would not include the recordings")
		}
	}
	if s.exists("app-state/" + captureKey) {
		return nil
	}
	err = fs.WalkDir(os.DirFS(s.data), "app-state/"+captured+"/staff", func(name string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() || strings.HasPrefix(entry.Name(), ".tmp-") {
			return err
		}
		return errors.New("no backup was made: data/app-state/" + captureKey + " is missing, and it opens the recordings")
	})
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

// freeSpace is the space on the disk of a folder that a program can still use.
func (s *stack) freeSpace(folder string) (uint64, error) {
	if s.free != nil {
		return s.free(folder)
	}
	var disk unix.Statfs_t
	if err := unix.Statfs(folder, &disk); err != nil {
		return 0, fmt.Errorf("cannot check free space: %w", err)
	}
	if disk.Bsize <= 0 {
		return 0, errors.New("cannot check free space")
	}
	return uint64(disk.Bavail) * uint64(disk.Bsize), nil
}

// checkRestoreSpace refuses a disk that cannot hold the data of this backup file. The archive is not
// compressed, so its size is a little more than the size of the data.
func (s *stack) checkRestoreSpace(file *os.File) error {
	info, err := file.Stat()
	if err != nil {
		return err
	}
	needed := uint64(info.Size()) + uint64(info.Size())/100 + 1<<20
	// The container has one mount for each folder, so data/ itself is not on the firm's disk.
	available, err := s.freeSpace(filepath.Join(s.data, "app-state"))
	if err != nil {
		return err
	}
	// A restore first removes what an earlier attempt wrote.
	root, err := os.OpenRoot(s.data)
	if err != nil {
		return err
	}
	defer root.Close()
	if err = walk(root, volumes, all, func(_ string, info fs.FileInfo) error {
		if !info.IsDir() {
			available += uint64(info.Size())
		}
		return nil
	}); err != nil {
		return err
	}
	if available < needed {
		return fmt.Errorf("not enough free disk space to restore, so nothing was changed: need at least %d bytes, have %d", needed, available)
	}
	return nil
}

// checkVaultKey refuses a stack that keeps the vault key outside its own folder: a backup would have
// the saved plugin keys and the key that opens them.
func (s *stack) checkVaultKey() error {
	if s.exists("plugins-state/plugin-vault.key") {
		return errors.New("data/plugins-state/plugin-vault.key is a vault key, and a backup would include it. " +
			"Move it to a safe place outside the data folder")
	}
	config, err := os.ReadFile(filepath.Join(s.data, "plugins-config/plugins.json"))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	var places struct {
		VaultKeyFile string `json:"vault_key_file"`
	}
	if err = json.Unmarshal(config, &places); err != nil {
		return fmt.Errorf("data/plugins-config/plugins.json: %w", err)
	}
	// Without a value, the plugin service keeps the key beside its database.
	folder, _ := path.Split(places.VaultKeyFile)
	if folder != "/instance/vault-key/" {
		return errors.New("in data/plugins-config/plugins.json, vault_key_file must name a file directly in /instance/vault-key. " +
			"In another place, the key could get into the backup with the plugin keys that it opens")
	}
	return nil
}

func (s *stack) create() error {
	if s.recovering() {
		return errors.New("a restore or a move of data did not finish. Run that command again")
	}
	if !s.exists("auth-config/auth.json") {
		return errors.New("there is nothing to back up. Setup is not complete")
	}
	release, err := s.lock()
	if err != nil {
		return err
	}
	defer release()
	if err = s.checkVaultKey(); err != nil {
		return err
	}
	if err = s.checkAppState(); err != nil {
		return err
	}
	line, err := os.ReadFile(filepath.Join(s.data, recipientFile))
	if errors.Is(err, fs.ErrNotExist) {
		if err = s.saveNewKey(); err != nil {
			return err
		}
		line, err = os.ReadFile(filepath.Join(s.data, recipientFile))
	}
	if err != nil {
		return err
	}
	recipient, err := age.ParseX25519Recipient(strings.TrimSpace(string(line)))
	if err != nil {
		return errors.New("the saved public key is damaged. Make a new recovery key:\n  docker compose run --rm backup new-key")
	}
	name, err := s.writeBackup(recipient)
	if err != nil {
		return fmt.Errorf("no backup was made: %w", err)
	}
	fmt.Fprintf(s.out, "\nThe backup is complete, and Linchpin read it back to check it:\n  backups/%s\n\n"+
		"Copy this file to another computer or drive. It cannot help you if this computer is lost.\n"+
		"It includes Sign drafts, outstanding requests and filed records. The key that opens\nthe saved plugin keys is separate.\n\nStart Linchpin again:\n  docker compose up -d\n", name)
	return nil
}

func (s *stack) writeBackup(recipient age.Recipient) (name string, err error) {
	root, err := os.OpenRoot(s.data)
	if err != nil {
		return "", err
	}
	defer root.Close()
	needed, err := backupSpace(root)
	if err != nil {
		return "", err
	}
	available, err := s.freeSpace(s.backups)
	if err != nil {
		return "", err
	}
	if err = requireSpace(needed, available); err != nil {
		return "", err
	}
	created := s.now().UTC()
	name = prefix + created.Format("20060102-150405") + suffix
	final := filepath.Join(s.backups, name)
	if _, err = os.Lstat(final); err == nil {
		return "", errors.New("a backup with this name exists. Try again")
	}
	partial := final + ".partial"
	if err = os.Remove(partial); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return "", err
	}
	file, err := os.OpenFile(partial, os.O_RDWR|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return "", err
	}
	defer func() {
		_ = file.Close()
		if err != nil {
			_ = os.Remove(partial)
		}
	}()
	// This second key exists only here, in memory. It opens the finished file once, so that the
	// check below covers every backup without the firm's key.
	once, err := age.GenerateX25519Identity()
	if err != nil {
		return "", err
	}
	m := manifest{Format: format, Version: version, Created: created.Format(time.RFC3339), Hostname: s.hostname, Image: s.image, SignRecovery: true}
	paused, err := s.signMailPaused()
	if err != nil {
		return "", err
	}
	if paused {
		state, err := s.readSignMailState()
		if err != nil {
			return "", err
		}
		m.SignMailSince = &state.Since
		m.Format = formatWithMailLineage
	}
	written, err := writeArchive(file, root, m, recipient, once.Recipient())
	if err != nil {
		return "", err
	}
	if err = file.Sync(); err != nil {
		return "", err
	}
	if _, err = file.Seek(0, io.SeekStart); err != nil {
		return "", err
	}
	_, found, err := readArchive(file, once, nil, owner{})
	if err != nil {
		return "", err
	}
	if !maps.Equal(written, found) {
		return "", errors.New("the file does not match Linchpin's data")
	}
	// The file belongs to the person who owns the folder. Some shared folders do not permit this.
	if info, err := os.Stat(s.backups); err == nil {
		if owner, ok := info.Sys().(*syscall.Stat_t); ok {
			_ = file.Chown(int(owner.Uid), int(owner.Gid))
		}
	}
	if err = unix.Renameat2(unix.AT_FDCWD, partial, unix.AT_FDCWD, final, unix.RENAME_NOREPLACE); err != nil {
		return "", err
	}
	directory, err := os.Open(s.backups)
	if err != nil {
		return "", err
	}
	return name, errors.Join(directory.Sync(), directory.Close())
}

func (s *stack) newKey() error {
	lock, err := s.lockGuard(syscall.LOCK_SH)
	if errors.Is(err, syscall.EWOULDBLOCK) {
		return errors.New("a backup or recovery is in progress. Try again once it finishes")
	}
	if err != nil {
		return err
	}
	defer lock.Close()
	if !s.exists("auth-config/auth.json") {
		return errors.New("setup is not complete")
	}
	if err := s.saveNewKey(); err != nil {
		return err
	}
	fmt.Fprintln(s.out, "\nThe new key is in use for the next backups. Keep the earlier key: only it opens the earlier backups.")
	return nil
}

// saveNewKey shows a new recovery key once, and keeps its public half after the person has proved
// that they saved it.
func (s *stack) saveNewKey() error {
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		return err
	}
	fmt.Fprintf(s.out, "\nThis is your firm's recovery key. Linchpin shows it only now and does not keep it:\n\n  %s\n\n"+
		"Save it in a password manager, or print it. Do not keep it with the backups.\n"+
		"Without this key, nobody can open the backups. With it, anyone can.\n\n"+
		"To continue, enter the key from the place where you saved it.\n", identity)
	for {
		again, err := s.askKey()
		if err != nil {
			return err
		}
		if again.String() == identity.String() {
			break
		}
		fmt.Fprintln(s.out, "That is another key. Enter the key that is shown above.")
	}
	path := filepath.Join(s.data, recipientFile)
	if err = os.WriteFile(path+".tmp", []byte(identity.Recipient().String()+"\n"), 0o600); err != nil {
		return err
	}
	return os.Rename(path+".tmp", path)
}

// find returns the named backup, or the newest one.
func (s *stack) find(name string) (string, error) {
	if name != "" {
		// People paste the name with its folder.
		return filepath.Join(s.backups, filepath.Base(filepath.FromSlash(strings.ReplaceAll(name, `\`, "/")))), nil
	}
	found, err := filepath.Glob(filepath.Join(s.backups, prefix+"*"+suffix))
	if err != nil {
		return "", err
	}
	if len(found) == 0 {
		return "", errors.New("there is no backup in the folder \"backups\". Copy one there first")
	}
	return slices.Max(found), nil
}

// open asks for the key and checks the whole file before anything uses it.
func (s *stack) open(name string) (*os.File, *age.X25519Identity, manifest, contents, error) {
	path, err := s.find(name)
	if err != nil {
		return nil, nil, manifest{}, nil, err
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, nil, manifest{}, nil, fmt.Errorf("cannot open the backup: %w", err)
	}
	fmt.Fprintf(s.out, "\nBackup: %s\n", filepath.Base(path))
	identity, err := s.askKey()
	if err != nil {
		return nil, nil, manifest{}, nil, errors.Join(err, file.Close())
	}
	digest := sha256.New()
	m, found, err := readArchive(io.TeeReader(file, digest), identity, nil, owner{})
	if err != nil {
		return nil, nil, manifest{}, nil, errors.Join(err, file.Close())
	}
	m.snapshotID = hex.EncodeToString(digest.Sum(nil))
	return file, identity, m, found, nil
}

const noSignDrafts = "This backup predates Sign recovery. It may omit Sign drafts, outstanding requests and registration state."
const signReplayWarning = "Sign mail will pause after restore. Mail sent after this backup may be missing from the send history."
const signResumeInstructions = "Sign mail is paused. Sign can still check and file requests. Before resuming, compare the mail server's deliveries with the restored send history. If later deliveries are missing from the send history, recover a backup that has their results before resuming. Backups made while mail is paused keep the earlier reconciliation time. If you cannot account for later mail, leave Sign mail paused."

const noCapture = "This backup is from before backups included Capture. It holds no recordings or transcripts."

// captureSummary says what a backup has of Capture.
func captureSummary(version int, found contents) string {
	if version < captureVersion {
		return noCapture
	}
	if found["app-state/"+captured] == "" {
		return "Capture: this backup has no Capture data."
	}
	parts := 0
	for name := range found {
		if audio, _ := path.Match("app-state/"+captured+"/staff/*/audio/*.bin", name); audio {
			parts++
		}
	}
	// A backup without the key has no data of a person: create refuses that.
	if found["app-state/"+captureKey] == "" {
		return "Capture: this backup has no recordings and no Capture key."
	}
	return fmt.Sprintf("Capture: the data and its key are in this backup. Audio parts: %d.", parts)
}

func (s *stack) check(name string) error {
	file, _, m, found, err := s.open(name)
	if err != nil {
		return err
	}
	defer file.Close()
	fmt.Fprintf(s.out, "\nThis key opens the backup, and the backup is complete.\nMade: %s\nTailscale name: %s\n%s\n",
		m.Created, m.Hostname, captureSummary(m.Version, found))
	fmt.Fprintln(s.out, "Snapshot SHA-256", m.snapshotID)
	if !m.SignRecovery || m.Version < signRecoveryVersion {
		fmt.Fprintln(s.out, noSignDrafts)
	}
	return nil
}

// Assistant is the only separately installed app restored by the desktop backup.
func (s *stack) checkAssistantFolders() error {
	for _, name := range []string{"apps", assistantFolder} {
		info, err := os.Lstat(filepath.Join(s.data, name))
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		if !info.IsDir() {
			return fmt.Errorf("%s is not a folder", name)
		}
	}
	return nil
}

// used reports whether the installation has data of its own. An early "docker compose up" or a
// stopped setup leaves only a Tailscale device that nobody uses, and that is not such data.
func (s *stack) used() (bool, error) {
	entries, err := os.ReadDir(filepath.Join(s.data, assistantFolder))
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return false, err
	}
	if len(entries) > 0 {
		return true, nil
	}
	for _, volume := range volumes {
		if volume == "setup-data" || strings.HasSuffix(volume, "tailnet-state") {
			continue
		}
		entries, err := os.ReadDir(filepath.Join(s.data, volume))
		if err != nil {
			return false, err
		}
		if len(entries) > 0 {
			return true, nil
		}
	}
	return false, nil
}

func (s *stack) restore(name string) error {
	release, err := s.lock()
	if err != nil {
		return err
	}
	defer release()
	resuming, err := s.recoveryOwnedBy(byRestore)
	if err != nil {
		return err
	}
	if !resuming {
		used, err := s.used()
		if err != nil {
			return err
		}
		if used {
			return errors.New("this installation already has data, and a restore never replaces data.\n" +
				"Restore into a new installation. See START-HERE.txt")
		}
	}
	file, identity, m, found, err := s.open(name)
	if err != nil {
		return err
	}
	defer file.Close()
	if m.Hostname != s.hostname {
		return fmt.Errorf("the backup is from the Tailscale device %q, but this installation uses %q.\n"+
			"Change TS_HOSTNAME in the file .env to %[1]s, then run this command again", m.Hostname, s.hostname)
	}
	if err = s.checkRestoreSpace(file); err != nil {
		return err
	}
	fmt.Fprintf(s.out, "\nThe backup is complete. It was made on %s.\n", m.Created)
	if m.Version < captureVersion {
		fmt.Fprintf(s.out, "\nWARNING: %s\nTo use Capture after the restore, run setup before you start Linchpin:\n  docker compose run --rm init\n", noCapture)
	}
	if !m.SignRecovery || m.Version < signRecoveryVersion {
		fmt.Fprintf(s.out, "\nWARNING: %s\n", noSignDrafts)
	}
	pauseSignMail, err := s.signMailPaused()
	if err != nil {
		return err
	}
	pauseSignMail = pauseSignMail || m.SignMailSince != nil
	for name, entry := range found {
		if strings.HasPrefix(name, "app-state/"+signDrafts+"/") && strings.HasPrefix(entry, string(tar.TypeReg)+" ") {
			pauseSignMail = true
			break
		}
	}
	var paused *signMailState
	if pauseSignMail {
		snapshot := signMailSnapshot{Archive: filepath.Base(file.Name()), Created: m.Created, ID: m.snapshotID}
		if !snapshot.valid() {
			return errors.New("cannot verify the archive identity and time needed for the Sign mail pause")
		}
		paused = &signMailState{Restored: snapshot, Since: snapshot}
		if m.SignMailSince != nil {
			paused.Since = *m.SignMailSince
		}
		if !paused.valid() {
			return errors.New("the archive has invalid Sign mail reconciliation history")
		}
		fmt.Fprintf(s.out, "\nWARNING: %s\n", signReplayWarning)
	}
	if m.Image != s.image {
		fmt.Fprintf(s.out, "\nWARNING: Another version of Linchpin made it:\n  backup: %s\n  here:   %s\n"+
			"An older version cannot use the data of a newer one. Continue only if this version is newer.\n", m.Image, s.image)
	}
	fmt.Fprint(s.out, "\nWARNING: The restored Linchpin takes over the name and address of the original.\n"+
		"Stop the original first, and never start it again.\n\nIs the original stopped? Type yes: ")
	answer, err := s.in.ReadString('\n')
	if err != nil || strings.ToLower(strings.TrimSpace(answer)) != "yes" {
		return errors.New("nothing was restored")
	}
	if err = s.extract(file, identity, m.snapshotID, paused); err != nil {
		return fmt.Errorf("the restore did not finish. Run the same command again: %w", err)
	}
	// Versions 1 and 2 are from before the shared mail setting.
	if m.Version < 3 {
		fmt.Fprint(s.out, "\nThis backup is from an earlier version of Linchpin. Run setup before you start Linchpin:\n  docker compose run --rm init\n")
	}
	if paused != nil {
		fmt.Fprintln(s.out, "\n"+signResumeInstructions)
		paused.show(s.out)
		fmt.Fprintln(s.out, "When ready, stop Linchpin, then run:\n  docker compose run --rm backup resume-sign-mail")
	}
	fmt.Fprint(s.out, "\nThe restore is complete. Start Linchpin:\n  docker compose up -d\n\n"+
		"Then look at the page People and at the files that you shared. Access that you removed after\n"+
		"this backup is active again. Remove it again.\n")
	return nil
}

func (s *stack) extract(file *os.File, identity age.Identity, snapshotID string, paused *signMailState) error {
	root, err := os.OpenRoot(s.data)
	if err != nil {
		return err
	}
	defer root.Close()
	if err := s.startRecovery(byRestore); err != nil {
		return err
	}
	if paused != nil {
		if err := s.setRecoveryFile(signMailPause, ""); err != nil {
			return err
		}
	}
	for _, volume := range slices.Backward(slices.Insert(slices.Clone(volumes), slices.Index(volumes, "mail-config"), assistantFolder)) {
		entries, err := os.ReadDir(filepath.Join(s.data, volume))
		if volume == assistantFolder && errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil {
			return err
		}
		for _, entry := range entries {
			if volume == "setup-data" && (entry.Name() == marker || entry.Name() == setupLock) {
				continue
			}
			if err = root.RemoveAll(filepath.Join(volume, entry.Name())); err != nil {
				return err
			}
		}
	}
	if _, err = file.Seek(0, io.SeekStart); err != nil {
		return err
	}
	digest := sha256.New()
	_, restored, err := readArchive(io.TeeReader(file, digest), identity, root, s.owner)
	if err != nil {
		return err
	}
	if snapshotID != "" && hex.EncodeToString(digest.Sum(nil)) != snapshotID {
		return errors.New("the backup changed during restore")
	}
	if err = syncFolders(root, restored); err != nil {
		return err
	}
	// Docker makes this folder for root. The plugin service must write a new key in it.
	if err = makeFolder(root, vaultKey, &tar.Header{Mode: 0o700, Uid: s.owner.uid, Gid: s.owner.gid}); err != nil {
		return err
	}
	if paused != nil {
		data, err := json.Marshal(paused)
		if err != nil {
			return err
		}
		if err := s.setRecoveryFile(signMailProvenance, string(data)); err != nil {
			return err
		}
	}
	return s.finishRecovery(byRestore)
}

func (s *stack) recovering() bool {
	return s.exists(guardMarker) || s.exists(legacyMarker)
}

const byRestore = "archive-restore\n"

// Called under the directory lock before either operation can change data.
func (s *stack) recoveryOwnedBy(owner string) (bool, error) {
	found := false
	for _, name := range []string{guardMarker, legacyMarker} {
		file := filepath.Join(s.data, name)
		info, err := os.Lstat(file)
		if errors.Is(err, fs.ErrNotExist) {
			continue
		}
		if err != nil || !info.Mode().IsRegular() || info.Size() > 128 {
			return false, errors.New("cannot identify the unfinished recovery; leave its marker in place")
		}
		content, err := os.ReadFile(file)
		if err != nil {
			return false, err
		}
		if string(content) != owner && !(name == legacyMarker && len(content) == 0 && owner == byRestore) {
			if string(content) == byMove {
				return false, errors.New("a move of data did not finish. Run the move again before a restore")
			}
			return false, errors.New("another recovery did not finish. Finish it with the command that started it")
		}
		found = true
	}
	return found, nil
}

func (s *stack) ensureGuard() error {
	folder := filepath.Join(s.data, guard)
	if err := os.Mkdir(folder, 0o755); err == nil {
		if err := os.Chmod(folder, 0o755); err != nil {
			return err
		}
		if err := s.sync("."); err != nil {
			return err
		}
	} else if !errors.Is(err, fs.ErrExist) {
		return err
	}
	info, err := os.Lstat(folder)
	if err != nil {
		return err
	}
	if !info.IsDir() {
		return errors.New("data/restore-guard must be a directory, with no symbolic link")
	}
	if info.Mode().Perm()&0o555 != 0o555 || info.Mode().Perm()&0o022 != 0 {
		return errors.New("services cannot safely use data/restore-guard. Set its permissions to 0755, then retry")
	}
	return nil
}

// The directory inode is shared by Compose mounts. Service entrypoints keep a
// shared flock for their lifetime, and offline stack operations take it exclusively.
func (s *stack) lockGuard(mode int) (*os.File, error) {
	if err := s.ensureGuard(); err != nil {
		return nil, err
	}
	file, err := os.Open(filepath.Join(s.data, guard))
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(file.Fd()), mode|syscall.LOCK_NB); err != nil {
		_ = file.Close()
		return nil, err
	}
	return file, nil
}

func (s *stack) startRecovery(content string) error {
	if err := s.ensureGuard(); err != nil {
		return err
	}
	file, err := os.CreateTemp(filepath.Join(s.data, guard), ".recovery-owner-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	_, err = io.WriteString(file, content)
	if err := errors.Join(err, file.Sync(), file.Close()); err != nil {
		return err
	}
	if err := os.Rename(file.Name(), filepath.Join(s.data, guardMarker)); err != nil {
		return err
	}
	return s.sync(guard)
}

func (s *stack) checkRecoveryMarkers() error {
	setup, err := os.Lstat(filepath.Join(s.data, "setup-data"))
	if err != nil || !setup.IsDir() {
		return errors.New("cannot check for unfinished Linchpin recovery in setup-data")
	}
	for _, markerPath := range []string{guardMarker, legacyMarker} {
		if _, err := os.Lstat(filepath.Join(s.data, markerPath)); err == nil {
			return errors.New("a restore or a move of data did not finish. Run that command again before starting Linchpin")
		} else if !errors.Is(err, fs.ErrNotExist) {
			return fmt.Errorf("cannot check for unfinished Linchpin recovery: %w", err)
		}
	}
	return nil
}

func (s *stack) prepareGuard() error {
	lock, err := s.lockGuard(syscall.LOCK_SH)
	if errors.Is(err, syscall.EWOULDBLOCK) {
		// A writer holds the directory lock, so no startup can use the old token.
		return nil
	}
	if err != nil {
		return err
	}
	defer lock.Close()
	if err := s.checkRecoveryMarkers(); err != nil {
		removeErr := os.Remove(filepath.Join(s.data, guardReady))
		if errors.Is(removeErr, fs.ErrNotExist) {
			removeErr = nil
		}
		return errors.Join(err, removeErr)
	}
	path := filepath.Join(s.data, guardReady)
	file, err := os.OpenFile(path+".tmp", os.O_WRONLY|os.O_TRUNC|os.O_CREATE|syscall.O_NOFOLLOW, 0o644)
	if err != nil {
		return err
	}
	_, err = fmt.Fprintln(file, rand.Text())
	if err = errors.Join(err, file.Chmod(0o644), file.Close()); err != nil {
		return err
	}
	// This token must change after a service attempts to start. It is never a durable grant.
	return os.Rename(path+".tmp", path)
}

func (s *stack) watchGuard() error {
	if err := s.ensureGuard(); err != nil {
		return err
	}
	last := ""
	for {
		message := ""
		if err := s.prepareGuard(); err != nil {
			message = err.Error()
		}
		if message != last && message != "" {
			fmt.Fprintln(os.Stderr, message)
		}
		last = message
		time.Sleep(2 * time.Second)
	}
}

func (s *stack) setRecoveryFile(name, content string) error {
	file, err := os.OpenFile(filepath.Join(s.data, name), os.O_WRONLY|os.O_TRUNC|os.O_CREATE|syscall.O_NOFOLLOW, 0o600)
	if err != nil {
		return err
	}
	_, err = io.WriteString(file, content)
	if err = errors.Join(err, file.Sync(), file.Close()); err != nil {
		return err
	}
	return s.sync(filepath.Dir(name))
}

func (s *stack) finishRecovery(owner string) error {
	if owned, err := s.recoveryOwnedBy(owner); err != nil {
		return err
	} else if !owned {
		return errors.New("the recovery marker disappeared")
	}
	if err := os.Remove(filepath.Join(s.data, legacyMarker)); err == nil {
		if err := s.sync("setup-data"); err != nil {
			return err
		}
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if err := os.Remove(filepath.Join(s.data, guardMarker)); err != nil {
		return err
	}
	return s.sync(guard)
}

func (s *stack) resumeSignMail() error {
	release, err := s.lock()
	if err != nil {
		return err
	}
	defer release()
	if s.recovering() {
		return errors.New("finish the restore before resuming Sign mail")
	}
	paused, err := s.signMailPaused()
	if err != nil {
		return err
	}
	if !paused {
		fmt.Fprintln(s.out, "There is no restore pause on Sign mail.")
		return nil
	}
	state, err := s.readSignMailState()
	if err != nil {
		return err
	}
	state.show(s.out)
	fmt.Fprint(s.out, signResumeInstructions+"\nHave you checked for deliveries missing from this backup? Type reconciled: ")
	answer, err := s.in.ReadString('\n')
	if err != nil || strings.TrimSpace(answer) != "reconciled" {
		return errors.New("Sign mail is still paused")
	}
	if err := os.Remove(filepath.Join(s.data, signMailPause)); err != nil {
		return err
	}
	if err := s.sync(guard); err != nil {
		return err
	}
	fmt.Fprint(s.out, "The restore pause is cleared. Start Linchpin:\n  docker compose up -d\n")
	return nil
}

type signMailSnapshot struct {
	Archive string `json:"archive"`
	Created string `json:"created"`
	ID      string `json:"sha256"`
}

func (s signMailSnapshot) valid() bool {
	_, clockErr := time.Parse(time.RFC3339, s.Created)
	digest, digestErr := hex.DecodeString(s.ID)
	return fs.ValidPath(s.Archive) && s.Archive != "." && filepath.Base(s.Archive) == s.Archive &&
		clockErr == nil && digestErr == nil && len(digest) == sha256.Size
}

func (s signMailSnapshot) show(out io.Writer) {
	fmt.Fprintf(out, "Restored backup %q, made at %s.\nSnapshot SHA-256 %s\n", s.Archive, s.Created, s.ID)
}

type signMailState struct {
	Restored signMailSnapshot `json:"restored"`
	Since    signMailSnapshot `json:"reconcile_since"`
}

func (state signMailState) valid() bool {
	return state.Restored.valid() && state.Since.valid() && snapshotNotAfter(state.Since.Created, state.Restored.Created)
}

func snapshotNotAfter(earlier, later string) bool {
	left, leftErr := time.Parse(time.RFC3339, earlier)
	right, rightErr := time.Parse(time.RFC3339, later)
	return leftErr == nil && rightErr == nil && !left.After(right)
}

func (state signMailState) show(out io.Writer) {
	state.Restored.show(out)
	if state.Since != state.Restored {
		fmt.Fprintf(out, "Reconcile from earlier backup %q, made at %s.\nEarlier snapshot SHA-256 %s\n",
			state.Since.Archive, state.Since.Created, state.Since.ID)
	}
}

func (s *stack) signMailPaused() (bool, error) {
	info, err := os.Lstat(filepath.Join(s.data, signMailPause))
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil || !info.Mode().IsRegular() {
		return false, errors.New("cannot verify the Sign mail pause")
	}
	return true, nil
}

func (s *stack) readSignMailState() (signMailState, error) {
	var state signMailState
	file, err := os.OpenFile(filepath.Join(s.data, signMailProvenance), os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if err != nil {
		return state, errors.New("the restored Sign snapshot identity is missing or unreadable. Sign mail stays paused")
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() > 4096 {
		return state, errors.New("the restored Sign snapshot identity is damaged. Sign mail stays paused")
	}
	data, err := io.ReadAll(io.LimitReader(file, 4097))
	if err != nil || len(data) > 4096 || json.Unmarshal(data, &state) != nil || !state.valid() {
		return state, errors.New("the restored Sign snapshot identity is damaged. Sign mail stays paused")
	}
	return state, nil
}
