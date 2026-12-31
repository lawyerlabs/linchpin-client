//go:build linux

package main

import (
	"archive/tar"
	"crypto/sha256"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"syscall"
)

// staging has the copy until it is complete and checked. The programs do not see it.
const staging, checked = ".moving", ".moving/complete"

// byMove is the content of the marker of a move. The marker of a restore is empty.
const byMove = "move\n"

func (s *stack) moving() bool {
	content, err := os.ReadFile(filepath.Join(s.data, guardMarker))
	if errors.Is(err, fs.ErrNotExist) {
		content, err = os.ReadFile(filepath.Join(s.data, legacyMarker))
	}
	return err == nil && string(content) == byMove
}

// move copies the whole data of an earlier stack from its Docker volumes to the data folders. The
// volumes do not change, so a person can go back to them. After an interruption, the same command
// makes a new copy, or puts the rest of a complete copy in its place. It never removes data that a
// program can have changed.
func (s *stack) move() error {
	in := func(name string) bool { _, err := os.Lstat(filepath.Join(s.earlier, name)); return err == nil }
	if in("setup-data/" + marker) {
		return errors.New("a restore into the earlier stack did not finish. Finish it with the earlier version first")
	}
	if !in("auth-config/auth.json") {
		return errors.New("the earlier stack has no data to move. Its setup is not complete")
	}
	// The mount has only the parent folder, so the first run makes the others.
	for _, volume := range volumes {
		if err := os.Mkdir(filepath.Join(s.data, volume), 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
			return err
		}
	}
	release, err := s.lock()
	if err != nil {
		return err
	}
	defer release()
	if !s.moving() || !s.exists(checked) {
		used, err := s.used()
		if err != nil {
			return err
		}
		if used {
			return errors.New("the folder data/ already has data, and a move never replaces data")
		}
		err = s.copyEarlier()
		if err != nil {
			return fmt.Errorf("the move did not finish, and the earlier data did not change. Run the same command again: %w", err)
		}
	}
	if err = s.place(); err != nil {
		return fmt.Errorf("the copy is complete, but it is not in its place. Run the same command again: %w", err)
	}
	fmt.Fprint(s.out, "\nThe data is in the folder data/. Each file was compared with the earlier one.\n"+
		"Now run setup, then start Linchpin:\n  docker compose run --rm init\n  docker compose up -d\n\n"+
		"The earlier Docker volumes still have a copy of all data. Never start the earlier version again:\n"+
		"both have the same Tailscale identity.\n")
	return nil
}

// copyEarlier makes a complete and checked copy beside the data folders. The marker keeps setup from
// starting until the end of the move.
func (s *stack) copyEarlier() error {
	if err := os.RemoveAll(filepath.Join(s.data, staging)); err != nil {
		return err
	}
	if err := s.startRecovery(byMove); err != nil {
		return err
	}
	if err := errors.Join(os.Mkdir(filepath.Join(s.data, staging), 0o700), s.sync(".")); err != nil {
		return err
	}
	from, err := os.OpenRoot(s.earlier)
	if err != nil {
		return err
	}
	defer from.Close()
	to, err := os.OpenRoot(filepath.Join(s.data, staging))
	if err != nil {
		return err
	}
	defer to.Close()
	written, err := copyData(from, to, s.owner)
	if err != nil {
		return err
	}
	if err = syncFolders(to, written); err != nil {
		return err
	}
	return errors.Join(os.WriteFile(filepath.Join(s.data, checked), nil, 0o600), s.sync(staging))
}

// place renames each folder of the copy, in the order of volumes: no program can start before all its
// data is in place. A folder that is not in the copy any more is already in its place.
func (s *stack) place() error {
	if err := s.startRecovery(byMove); err != nil {
		return err
	}
	replace := func(name string) error {
		from, to := filepath.Join(s.data, staging, name), filepath.Join(s.data, name)
		if _, err := os.Lstat(from); errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		return errors.Join(os.RemoveAll(to), os.Rename(from, to), s.sync(filepath.Dir(name)))
	}
	// Keep the setup lock in place while replacing this folder’s content.
	folder := filepath.Join(s.data, staging, "setup-data")
	entries, err := os.ReadDir(folder)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if err = replace(filepath.Join("setup-data", entry.Name())); err != nil {
			return err
		}
	}
	info, err := os.Stat(folder)
	if err != nil {
		return err
	}
	header, err := headerOf("setup-data", info)
	if err != nil {
		return err
	}
	root, err := os.OpenRoot(s.data)
	if err != nil {
		return err
	}
	defer root.Close()
	if err = makeFolder(root, "setup-data", header); err != nil {
		return err
	}
	for _, volume := range volumes {
		if volume != "setup-data" {
			if err = replace(volume); err != nil {
				return err
			}
		}
	}
	// Without the marker, what remains of the copy is not used again.
	if err = s.finishRecovery(); err != nil {
		return err
	}
	return os.RemoveAll(filepath.Join(s.data, staging))
}

// sync makes the names in this data folder durable.
func (s *stack) sync(name string) error {
	folder, err := os.Open(filepath.Join(s.data, name))
	if err != nil {
		return err
	}
	return errors.Join(folder.Sync(), folder.Close())
}

// all includes each file in the earlier installation.
func all(volume, name string) bool {
	return !(volume == "setup-data" && (name == marker || name == setupLock))
}

// copyData copies all data and then compares both sides. It fails if the source changed.
func copyData(from, to *os.Root, user owner) (contents, error) {
	written, seen := contents{}, map[string]string{}
	err := walk(from, firstVolumes, all, func(name string, info fs.FileInfo) error {
		seen[name] = state(info)
		header, err := headerOf(name, info)
		if err != nil {
			return err
		}
		user.apply(header)
		sum := sha256.New()
		if info.IsDir() {
			err = makeFolder(to, name, header)
		} else {
			err = readFile(from, name, func(file io.Reader) error { return makeFile(to, name, header, io.TeeReader(file, sum)) })
		}
		written[name] = describe(header, sum.Sum(nil))
		return err
	})
	if err != nil {
		return nil, err
	}
	compare := func(root *os.Root, check func(name string, info fs.FileInfo) error) error {
		count := 0
		err := walk(root, firstVolumes, all, func(name string, info fs.FileInfo) error { count++; return check(name, info) })
		if err == nil && count != len(written) {
			err = errors.New("the number of files is different")
		}
		return err
	}
	if err = compare(to, func(name string, info fs.FileInfo) error {
		header, err := headerOf(name, info)
		if err != nil {
			return err
		}
		sum := sha256.New()
		if !info.IsDir() {
			err = readFile(to, name, func(file io.Reader) error { _, err := io.Copy(sum, file); return err })
		}
		if err == nil && written[name] != describe(header, sum.Sum(nil)) {
			err = fmt.Errorf("%s is different after the copy", name)
		}
		return err
	}); err != nil {
		return nil, err
	}
	return written, compare(from, func(name string, info fs.FileInfo) error {
		if seen[name] != state(info) {
			return fmt.Errorf("%s changed during the move", name)
		}
		return nil
	})
}

func headerOf(name string, info fs.FileInfo) (*tar.Header, error) {
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok {
		return nil, errors.New("this system does not show the owner of a file")
	}
	kind := byte(tar.TypeReg)
	if info.IsDir() {
		kind = tar.TypeDir
	}
	return &tar.Header{Typeflag: kind, Name: name, Mode: int64(info.Mode().Perm()), Uid: int(stat.Uid), Gid: int(stat.Gid)}, nil
}

func readFile(root *os.Root, name string, use func(io.Reader) error) error {
	file, err := root.Open(name)
	if err != nil {
		return err
	}
	return errors.Join(use(file), file.Close())
}
