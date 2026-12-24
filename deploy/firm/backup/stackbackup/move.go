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

// move copies the whole data of an earlier stack from its Docker volumes to the data folders. The
// volumes do not change, so a person can go back to them. A person who runs it again after an
// interruption starts it from the beginning.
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
	if !s.exists("setup-data/" + marker) {
		used, err := s.used()
		if err != nil {
			return err
		}
		if used {
			return errors.New("the folder data/ already has data, and a move never replaces data")
		}
	}
	earlier, err := os.OpenRoot(s.earlier)
	if err != nil {
		return err
	}
	defer earlier.Close()
	if err = s.replace(func(root *os.Root) (contents, error) { return copyData(earlier, root, s.owner) }); err != nil {
		return fmt.Errorf("the move did not finish, and the earlier data did not change. Run the same command again: %w", err)
	}
	fmt.Fprint(s.out, "\nThe data is in the folder data/. Each file was compared with the earlier one.\n"+
		"Now run setup, then start Linchpin:\n  docker compose run --rm init\n  docker compose up -d\n\n"+
		"The earlier Docker volumes still have a copy of all data. Never start the earlier version again:\n"+
		"both have the same Tailscale identity.\n")
	return nil
}

// all includes each file, also the Sign drafts that a backup leaves out.
func all(volume, name string) bool {
	return !(volume == "setup-data" && (name == marker || name == setupLock))
}

// copyData copies all data and then compares both sides. It fails if the source changed.
func copyData(from, to *os.Root, user owner) (contents, error) {
	written, seen := contents{}, map[string]string{}
	err := walk(from, all, func(name string, info fs.FileInfo) error {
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
		err := walk(root, all, func(name string, info fs.FileInfo) error { count++; return check(name, info) })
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
