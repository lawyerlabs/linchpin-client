//go:build linux

package main

import (
	"archive/tar"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"math"
	"os"
	"path"
	"slices"
	"strings"
	"syscall"

	"filippo.io/age"
)

// backupSpace estimates an upper bound for the archive: source bytes, tar headers,
// age framing, and a fixed margin for metadata. It is a preflight, not a reservation.
func backupSpace(root *os.Root) (uint64, error) {
	var bytes, headers uint64
	err := walk(root, archiveVolumes, included, func(name string, info fs.FileInfo) error {
		entryOverhead := uint64(1024 + 2*len(name))
		if entryOverhead > math.MaxUint64-headers || (!info.IsDir() && uint64(info.Size()) > math.MaxUint64-bytes) {
			return errors.New("backup size is too large to check")
		}
		headers += entryOverhead
		if !info.IsDir() {
			bytes += uint64(info.Size())
		}
		return nil
	})
	if err != nil {
		return 0, err
	}
	needed := bytes
	for _, extra := range []uint64{bytes / 100, 1 << 20} {
		if extra > math.MaxUint64-needed {
			return 0, errors.New("backup size is too large to check")
		}
		needed += extra
	}
	if headers > math.MaxUint64-needed {
		return 0, errors.New("backup size is too large to check")
	}
	return needed + headers, nil
}

func requireSpace(required, available uint64) error {
	if available < required {
		return fmt.Errorf("not enough free disk space for the verified backup: need at least %d bytes, have %d", required, available)
	}
	return nil
}

const (
	manifestName          = "linchpin-backup.json"
	format                = "linchpin-staff-backup"
	formatWithMailLineage = "linchpin-staff-backup-mail-lineage"
	version               = 6
	maxManifest           = 64 << 10
)

// volumes are the stack's data folders, in archive order. A restore writes them in this order and
// removes an earlier attempt in the opposite order. Auth, the app and Share do not start without
// their configuration, so it comes after all the data: no program can start on half-restored data.
// The mail setting is before the configuration of Auth and the app, which name it.
// The Tailscale devices come last, so an incomplete stack never gets the firm's address.
// The key of the saved plugin keys is in another folder. It is not here, because a copy that has
// both opens each saved key.
var volumes = []string{"setup-data", "auth-state", "app-state", "share-state", "plugins-state", "draft-state", "draft-package",
	"mail-config", "auth-config", "app-config", "share-config", "plugins-config", "draft-config", "tailnet-state", "share-tailnet-state"}

// The Assistant subtree is optional. Other installed apps have their own backup procedures.
const assistantFolder = "apps/assistant"

var archiveVolumes = slices.Insert(slices.Clone(volumes), slices.Index(volumes, "mail-config"), "apps")

// vaultKey is the folder of that key.
const vaultKey = "plugins-vault-key"

// firstVolumes are the folders of an archive of version 1, and of a stack in Docker volumes. These
// are from before External Plugins and Draft.
var firstVolumes = []string{"setup-data", "auth-state", "app-state", "share-state",
	"auth-config", "app-config", "share-config", "tailnet-state", "share-tailnet-state"}

// secondVolumes are the folders of an archive of version 2, from before the shared mail setting.
var secondVolumes = slices.DeleteFunc(slices.Clone(volumes), func(volume string) bool { return volume == "mail-config" })

// Sign drafts hold outstanding requests and their send ledger. The same key opens
// the drafts and the filed records.
var appStateFiles = []string{"firm-settings.bin", "firm.key", signKey, signRegistration, signRegistrationRequired}

const (
	records                  = "records"
	signDrafts               = "drafts"
	signKey                  = "draft.key"
	signRegistration         = "registration.json"
	signRegistrationRequired = "sign-registration-required"
	signRecoveryVersion      = 6
)

func inSignDrafts(name string) bool {
	return name == signDrafts || strings.HasPrefix(name, signDrafts+"/")
}

// captured is the folder of Capture: the recordings, the transcripts and the key that opens them.
// An archive before captureVersion does not have it.
const (
	captured       = "capture"
	captureLock    = captured + "/lock"
	captureKey     = captured + "/capture.key"
	captureVersion = 6
)

// inCapture reports whether a path below app-state is Capture data.
func inCapture(name string) bool { return name == captured || strings.HasPrefix(name, captured+"/") }

// manifest is the first record of an archive.
type manifest struct {
	Format        string            `json:"format"`
	Version       int               `json:"version"`
	Created       string            `json:"created"`
	Hostname      string            `json:"hostname"`
	Image         string            `json:"image"`
	SignRecovery  bool              `json:"sign_recovery,omitempty"`
	SignMailSince *signMailSnapshot `json:"sign_mail_since,omitempty"`
	snapshotID    string            // Digest of the validated encrypted archive, assigned by open.
}

// contents maps each archived path to its type, owner, mode and SHA-256.
type contents map[string]string

func describe(h *tar.Header, sum []byte) string {
	return fmt.Sprintf("%c %d:%d %o %x", h.Typeflag, h.Uid, h.Gid, h.Mode, sum)
}

// included reports whether a path below a volume belongs in the archive.
func included(volume, name string) bool {
	if volume == "apps" {
		return name == "." || name == "assistant" || strings.HasPrefix(name, "assistant/")
	}
	if volume == "app-state" && name != "." {
		if inCapture(name) {
			// The app makes the lock again. A temporary file is what a stopped write left.
			return name != captureLock && !strings.HasPrefix(path.Base(name), ".tmp-")
		}
		if inSignDrafts(name) {
			// An interrupted write leaves a temporary file, never a committed draft.
			return !strings.HasPrefix(path.Base(name), ".tmp-")
		}
		return slices.Contains(appStateFiles, name) || name == records || strings.HasPrefix(name, records+"/")
	}
	return !(volume == "setup-data" && (name == marker || name == setupLock || path.Join(volume, name) == signMailProvenance))
}

// walk calls visit for each included folder and regular file, and refuses every other file type.
func walk(root *os.Root, volumes []string, included func(volume, name string) bool, visit func(name string, info fs.FileInfo) error) error {
	for _, volume := range volumes {
		err := fs.WalkDir(root.FS(), volume, func(name string, entry fs.DirEntry, err error) error {
			if err != nil {
				if volume == "apps" && name == volume && errors.Is(err, fs.ErrNotExist) {
					return nil
				}
				return err
			}
			relative := "."
			if name != volume {
				relative = strings.TrimPrefix(name, volume+"/")
			}
			if !included(volume, relative) {
				if entry.IsDir() {
					return fs.SkipDir
				}
				return nil
			}
			info, err := entry.Info()
			if err != nil {
				return err
			}
			if !info.IsDir() && !info.Mode().IsRegular() {
				return fmt.Errorf("%s is not a file or a folder", name)
			}
			return visit(name, info)
		})
		if err != nil {
			return err
		}
	}
	return nil
}

// state is what must not change while a backup reads the data.
func state(info fs.FileInfo) string {
	inode := uint64(0)
	if stat, ok := info.Sys().(*syscall.Stat_t); ok {
		inode = stat.Ino
	}
	return fmt.Sprint(inode, info.Size(), info.ModTime().UnixNano(), info.Mode())
}

// writeArchive encrypts the stack's data to out. The caller has stopped the stack; a change that
// happens anyway is an error, so that no archive mixes two states.
func writeArchive(out io.Writer, root *os.Root, m manifest, recipients ...age.Recipient) (contents, error) {
	encrypted, err := age.Encrypt(out, recipients...)
	if err != nil {
		return nil, err
	}
	archive := tar.NewWriter(encrypted)
	head, err := json.Marshal(m)
	if err != nil {
		return nil, err
	}
	if err = archive.WriteHeader(&tar.Header{Typeflag: tar.TypeReg, Name: manifestName, Mode: 0o600, Size: int64(len(head))}); err != nil {
		return nil, err
	}
	if _, err = archive.Write(head); err != nil {
		return nil, err
	}
	written, seen := contents{}, map[string]string{}
	err = walk(root, archiveVolumes, included, func(name string, info fs.FileInfo) error {
		seen[name] = state(info)
		owner, ok := info.Sys().(*syscall.Stat_t)
		if !ok {
			return errors.New("this system does not show the owner of a file")
		}
		header := &tar.Header{Typeflag: tar.TypeDir, Name: name, Mode: int64(info.Mode().Perm()),
			Uid: int(owner.Uid), Gid: int(owner.Gid), Format: tar.FormatPAX}
		sum := sha256.New()
		if info.IsDir() {
			header.Name += "/"
			if err := archive.WriteHeader(header); err != nil {
				return err
			}
		} else {
			header.Typeflag, header.Size = tar.TypeReg, info.Size()
			if err := archive.WriteHeader(header); err != nil {
				return err
			}
			file, err := root.Open(name)
			if err != nil {
				return err
			}
			_, err = io.Copy(io.MultiWriter(archive, sum), file)
			if err = errors.Join(err, file.Close()); err != nil {
				return fmt.Errorf("read %s: %w", name, err)
			}
		}
		written[name] = describe(header, sum.Sum(nil))
		return nil
	})
	if err != nil {
		return nil, err
	}
	count := 0
	err = walk(root, archiveVolumes, included, func(name string, info fs.FileInfo) error {
		count++
		if seen[name] != state(info) {
			return fmt.Errorf("%s changed during the backup", name)
		}
		return nil
	})
	if err != nil {
		return nil, err
	}
	if count != len(seen) {
		return nil, errors.New("a file was removed during the backup")
	}
	return written, errors.Join(archive.Close(), encrypted.Close())
}

// authenticated names the cause when the encrypted file was changed or cut short.
type authenticated struct{ io.Reader }

func (r authenticated) Read(p []byte) (int, error) {
	n, err := r.Reader.Read(p)
	if err != nil && err != io.EOF {
		err = fmt.Errorf("the backup is damaged: %w", err)
	}
	return n, err
}

// readArchive authenticates and checks a whole archive. With a target, it also writes the data
// there. A backup's public key can encrypt, so a valid archive is still untrusted input: every
// name must be a clean path below a known volume, and os.Root keeps each write inside target.
// Files of the programs get the given owner, because each stack can have its own user.
func readArchive(in io.Reader, identity age.Identity, target *os.Root, to owner) (manifest, contents, error) {
	var m manifest
	plain, err := age.Decrypt(in, identity)
	if err != nil {
		var wrongKey *age.NoIdentityMatchError
		if errors.As(err, &wrongKey) {
			return m, nil, errors.New("this recovery key does not open this backup, or the start of the file is damaged")
		}
		return m, nil, fmt.Errorf("the backup is damaged: %w", err)
	}
	plain = authenticated{plain}
	archive := tar.NewReader(plain)
	header, err := archive.Next()
	if err != nil || header.Name != manifestName || header.Size > maxManifest {
		return m, nil, errors.New("this file is not a Linchpin backup")
	}
	head, err := io.ReadAll(archive)
	if err != nil {
		return m, nil, err
	}
	if err = json.Unmarshal(head, &m); err != nil || (m.Format != format && m.Format != formatWithMailLineage) {
		return m, nil, errors.New("this file is not a Linchpin backup")
	}
	if (m.Format == formatWithMailLineage) != (m.SignMailSince != nil) ||
		(m.SignMailSince != nil && (m.Version < signRecoveryVersion || !m.SignRecovery ||
			!m.SignMailSince.valid() || !snapshotNotAfter(m.SignMailSince.Created, m.Created))) {
		return m, nil, errors.New("the backup has invalid Sign mail reconciliation history")
	}
	volumes := volumes
	switch m.Version {
	case version, 5:
		volumes = archiveVolumes
		// Version 3 is from before the filed records. Versions 3 and 4 have no installed apps.
	case 4, 3:
	case 2:
		volumes = secondVolumes
	case 1:
		volumes = firstVolumes
	default:
		return m, nil, errors.New("another version of Linchpin made this backup. Use the version that made it")
	}
	found := contents{}
	// The bundled service and the package share one store, independent of activation.
	var draftRecords bool
	var draftRoot string
	var signData bool
	for {
		header, err = archive.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return m, nil, fmt.Errorf("the backup is damaged: %w", err)
		}
		name := strings.TrimSuffix(header.Name, "/")
		volume, relative, nested := strings.Cut(name, "/")
		if !nested {
			relative = "."
		}
		if !fs.ValidPath(name) || !slices.Contains(volumes, volume) || !included(volume, relative) ||
			header.Mode != header.Mode&0o777 || found[name] != "" ||
			(volume == "app-state" && ((m.Version < captureVersion && inCapture(relative)) ||
				(m.Version < signRecoveryVersion && (inSignDrafts(relative) ||
					relative == signRegistration || relative == signRegistrationRequired)))) {
			return m, nil, fmt.Errorf("the backup has an entry that is not permitted: %q", header.Name)
		}
		if (name == "apps" || name == assistantFolder) && header.Typeflag != tar.TypeDir {
			return m, nil, fmt.Errorf("the backup has an entry that is not permitted: %q", header.Name)
		}
		if m.Version >= signRecoveryVersion && volume == "app-state" {
			switch relative {
			case signKey:
				if header.Typeflag != tar.TypeReg || header.Size != 32 || (header.Mode&0o077 != 0 || header.Mode&0o400 == 0) {
					return m, nil, errors.New("invalid app-state/draft.key type, size or permissions")
				}
			case signRegistration:
				// The private local record holds an email address and an access history flag.
				if header.Typeflag != tar.TypeReg || header.Size == 0 || header.Size > 4096 ||
					header.Mode&0o077 != 0 || header.Mode&0o400 == 0 {
					return m, nil, errors.New("invalid app-state/registration.json type, size or permissions")
				}
			case signRegistrationRequired:
				if header.Typeflag != tar.TypeReg || header.Size != 0 {
					return m, nil, errors.New("invalid app-state/sign-registration-required marker")
				}
			case signDrafts, records:
				if header.Typeflag != tar.TypeDir {
					return m, nil, fmt.Errorf("the backup has an entry that is not permitted: %q", header.Name)
				}
			default:
				if header.Typeflag == tar.TypeReg && (inSignDrafts(relative) || strings.HasPrefix(relative, records+"/")) {
					signData = true
				}
			}
		}
		if volume == "draft-state" && header.Typeflag == tar.TypeReg && path.Base(relative) != "lock" {
			if path.Base(relative) == "key" {
				if header.Mode&0077 != 0 || (header.Size != 32 && header.Size != 33) {
					return m, nil, errors.New("invalid Draft key size or permissions")
				}
				if draftRoot != "" {
					return m, nil, errors.New("ambiguous Draft state")
				}
				draftRoot = path.Dir(name)
			} else {
				draftRecords = true
			}
		}
		if target != nil {
			to.apply(header)
		}
		sum := sha256.New()
		switch header.Typeflag {
		case tar.TypeDir:
			if target != nil {
				err = makeFolder(target, name, header)
			}
		case tar.TypeReg:
			if found[path.Dir(name)] == "" {
				return m, nil, fmt.Errorf("the backup has a file without its folder: %q", header.Name)
			}
			if target == nil {
				_, err = io.Copy(sum, archive)
			} else {
				err = makeFile(target, name, header, io.TeeReader(archive, sum))
			}
		default:
			return m, nil, fmt.Errorf("the backup has an entry that is not permitted: %q", header.Name)
		}
		if err != nil {
			return m, nil, fmt.Errorf("%s: %w", name, err)
		}
		found[name] = describe(header, sum.Sum(nil))
	}
	// Read to the end: only the last part of the file proves that nothing is missing.
	if _, err = io.Copy(io.Discard, plain); err != nil {
		return m, nil, err
	}
	for _, volume := range volumes {
		if volume != "apps" && found[volume] == "" {
			return m, nil, fmt.Errorf("the backup is incomplete: %s is missing", volume)
		}
	}
	if signData && found["app-state/"+signKey] == "" {
		return m, nil, errors.New("app-state/draft.key is missing, and it opens the Sign drafts and records")
	}
	if draftRecords && draftRoot == "" {
		return m, nil, errors.New("Draft records are missing draft-state/key")
	}
	if draftRoot != "" {
		for _, dir := range []string{"drafts", "contents", "proceedings", "audit", "state"} {
			if !strings.HasPrefix(found[path.Join(draftRoot, dir)], string(tar.TypeDir)+" ") {
				return m, nil, fmt.Errorf("incomplete Draft state: missing %s directory", dir)
			}
		}
	}
	return m, found, nil
}

// owner is the user that runs Linchpin's programs. The zero value keeps the owner of each file.
type owner struct{ uid, gid int }

// apply gives a program's file to this user. The Tailscale devices run as root and own their files.
func (o owner) apply(header *tar.Header) {
	if o.uid != 0 && header.Uid != 0 {
		header.Uid, header.Gid = o.uid, o.gid
	}
}

// check refuses a user that does not own the stack's folder: that person could not read the data.
// A file of root says nothing. Docker shows some shared folders so.
func (o owner) check(path string) error {
	info, err := os.Stat(path)
	if err != nil {
		return err
	}
	if stat, ok := info.Sys().(*syscall.Stat_t); ok && stat.Uid != 0 && int(stat.Uid) != o.uid {
		return fmt.Errorf("the user %d owns this folder. In the file .env, set RUN_UID=%d and RUN_GID=%d", stat.Uid, stat.Uid, stat.Gid)
	}
	return nil
}

// syncFolders makes the names of the restored files durable. makeFile does this for their content.
func syncFolders(root *os.Root, restored contents) error {
	for name, entry := range restored {
		if entry[0] != tar.TypeDir {
			continue
		}
		folder, err := root.Open(name)
		if err != nil {
			return err
		}
		if err = errors.Join(folder.Sync(), folder.Close()); err != nil {
			return err
		}
	}
	return nil
}

func makeFolder(target *os.Root, name string, header *tar.Header) error {
	if err := target.Mkdir(name, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return errors.Join(target.Lchown(name, header.Uid, header.Gid), target.Chmod(name, fs.FileMode(header.Mode)))
}

func makeFile(target *os.Root, name string, header *tar.Header, content io.Reader) error {
	file, err := target.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return err
	}
	_, err = io.Copy(file, content)
	return errors.Join(err, file.Chown(header.Uid, header.Gid), file.Chmod(fs.FileMode(header.Mode)), file.Sync(), file.Close())
}
