#!/usr/bin/env python3
"""Disposable synthetic Auth initialization, not a deployment installer."""
import argparse
from contextlib import closing
import os
from pathlib import Path
import re
import sqlite3
import stat
import subprocess
import sys

EMAIL = 'admin@example.invalid'
NAME = 'Synthetic Admin'
MARKER = b'linchpin-synthetic-auth-init-v1\n'


def protected(path, directory):
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or info.st_uid != os.getuid():
        raise ValueError('unprotected path')
    if (not stat.S_ISDIR(info.st_mode) if directory else not stat.S_ISREG(info.st_mode)) or info.st_mode & 0o077:
        raise ValueError('unprotected path')
    if not directory and info.st_nlink != 1:
        raise ValueError('linked file')


def inspect(auth):
    """Read-only fixture assertions, not a general Auth identity API."""
    entries = {p.name for p in auth.iterdir()}
    if not entries:
        return 'empty'
    if entries != {'auth.db', 'code-hmac.key'}:
        raise ValueError('ambiguous Auth state')
    db = auth / 'auth.db'
    protected(db, False)
    protected(auth / 'code-hmac.key', False)
    if (auth / 'code-hmac.key').stat().st_size != 32:
        raise ValueError('invalid Auth key length')
    # immutable disables all SQLite sidecar creation; active services are forbidden.
    uri = db.as_uri() + '?mode=ro&immutable=1'
    try:
        with closing(sqlite3.connect(uri, uri=True)) as conn:
            conn.execute('PRAGMA query_only=ON')
            firms = conn.execute('SELECT id FROM firm').fetchall()
            users = conn.execute('SELECT id, firm_id, email, display_name, active, is_admin FROM users').fetchall()
            installations = conn.execute('SELECT id, auth_installation_id FROM installation').fetchall()
    except sqlite3.Error as error:
        raise ValueError('unverifiable Auth state') from error
    if firms != [('firm',)] or len(users) != 1:
        raise ValueError('unexpected firm or users')
    user = users[0]
    if not isinstance(user[0], str) or not user[0] or user[1:] != ('firm', EMAIL, NAME, 1, 1):
        raise ValueError('unexpected administrator')
    if not installations:
        return 'bootstrapped'
    if len(installations) != 1 or installations[0][0] != 1 or not isinstance(installations[0][1], str) or not re.fullmatch(r'lpa_[0-9a-f]{32}', installations[0][1]):
        raise ValueError('unexpected installation')
    return 'installed'


def run(root, command):
    if not root.is_absolute() or root == Path('/') or any(part in ('.', '..') for part in str(root).split('/')):
        raise ValueError('invalid root')
    # Avoid following symlinks in ancestors. Caller must prevent concurrent changes.
    current = Path('/')
    for part in root.parts[1:]:
        current /= part
        metadata = current.lstat()
        if (not stat.S_ISDIR(metadata.st_mode) or metadata.st_mode & 0o022
                or metadata.st_uid not in (0, os.getuid())):
            raise ValueError('invalid or unprotected root ancestor')
    protected(root, True)
    marker = root / '.synthetic-auth-init'
    auth = root / 'auth'
    entries = {p.name for p in root.iterdir()}
    if not entries:
        # Persistent ownership intent precedes any Auth writes.
        fd = os.open(marker, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, 'wb') as output:
            output.write(MARKER)
            output.flush()
            os.fsync(output.fileno())
        entries = {marker.name}
    if entries not in ({marker.name}, {marker.name, 'auth'}):
        raise ValueError('unexpected root contents')
    protected(marker, False)
    if marker.read_bytes() != MARKER:
        raise ValueError('unexpected marker')
    for path, flags in ((marker, os.O_RDONLY), (root, os.O_RDONLY | os.O_DIRECTORY)):
        fd = os.open(path, flags)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    if 'auth' not in entries:
        auth.mkdir(mode=0o700)
    protected(auth, True)
    state = inspect(auth)
    if state == 'empty':
        command(['bootstrap', '--data-dir', str(auth), '--admin-email', EMAIL, '--admin-name', NAME])
        if inspect(auth) != 'bootstrapped':
            raise ValueError('bootstrap postcondition failed')
        state = 'bootstrapped'
    if state == 'bootstrapped':
        command(['installation', 'init', '--data-dir', str(auth)])
        if inspect(auth) != 'installed':
            raise ValueError('installation postcondition failed')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--synthetic-root', required=True)
    parser.add_argument('--auth-server', required=True, help='absolute path to trusted local Auth binary')
    args = parser.parse_args()
    binary = Path(args.auth_server)
    try:
        if not binary.is_absolute() or binary.is_symlink() or not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError('trusted Auth binary unavailable')
        def command(argv):
            subprocess.run([str(binary), *argv], check=True, stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env={})
        run(Path(args.synthetic_root), command)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print('SYNTHETIC_INIT_FAILED: ' + type(error).__name__, file=sys.stderr)
        return 2
    print('SYNTHETIC_AUTH_INITIALIZED: not deployment readiness')
    return 0


if __name__ == '__main__':
    sys.exit(main())
