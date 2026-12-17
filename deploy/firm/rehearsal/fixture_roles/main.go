// Command fixture-roles exercises disposable synthetic state only.
package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"filippo.io/age"
	backup "linchpin.local/firm-backup-fixture"
)

// validateInit is a synthetic layout validator, not an Auth installer.
// Its root is freshly created and exclusively owned by this process.
func validateInit(root string) error {
	entries, err := os.ReadDir(root)
	if err != nil || len(entries) != 0 {
		return errors.New("scratch is not empty")
	}
	for _, name := range []string{"auth", "share", "linchpin-web", "tailscale-staff", "tailscale-recipient", "share/blobs"} {
		path := filepath.Join(root, name)
		if err := os.Mkdir(path, 0700); err != nil {
			return err
		}
		info, err := os.Lstat(path)
		if err != nil || !info.IsDir() || info.Mode()&os.ModeSymlink != 0 {
			return errors.New("invalid layout")
		}
		probe := filepath.Join(path, ".probe")
		f, err := os.OpenFile(probe, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
		if err != nil {
			return err
		}
		if err := f.Close(); err != nil {
			return err
		}
		if err := os.Remove(probe); err != nil {
			return err
		}
	}
	return nil
}

func backupFixture(path string) (result error) {
	root, err := os.OpenRoot(path)
	if err != nil {
		return err
	}
	defer func() { result = errors.Join(result, root.Close()) }()
	identity, err := age.GenerateX25519Identity()
	if err != nil {
		return err
	}
	return backup.Create(root, backup.Fixture(), identity.Recipient(), identity)
}

func exercise(flag string) (result error) {
	// /tmp must be an isolated tmpfs supplied by the container runner.
	root, err := os.MkdirTemp("/tmp", "linchpin-synthetic-")
	if err != nil {
		return err
	}
	defer func() { result = errors.Join(result, os.RemoveAll(root)) }()
	switch flag {
	case "--synthetic-init":
		return validateInit(root)
	case "--synthetic-backup":
		return backupFixture(root)
	default:
		return errors.New("invalid role")
	}
}

func run(args []string, out io.Writer) int {
	if len(args) != 1 || (args[0] != "--synthetic-init" && args[0] != "--synthetic-backup") {
		fmt.Fprintln(out, "SYNTHETIC_ROLE_FAILED")
		return 2
	}
	if exercise(args[0]) != nil {
		fmt.Fprintln(out, "SYNTHETIC_ROLE_FAILED")
		return 1
	}
	if args[0] == "--synthetic-init" {
		fmt.Fprintln(out, "SYNTHETIC_LAYOUT_VALIDATED NOT_DEPLOYMENT_READY")
	} else {
		fmt.Fprintln(out, "SYNTHETIC_FIXTURE_RESTORE_VERIFIED NOT_DEPLOYMENT_READY")
	}
	return 0
}

func main() { os.Exit(run(os.Args[1:], os.Stdout)) }
