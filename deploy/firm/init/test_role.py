from contextlib import closing
import importlib.util
import os
from pathlib import Path
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('firm_role', Path(__file__).with_name('role.py'))
role = importlib.util.module_from_spec(spec)
spec.loader.exec_module(role)


class RoleTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path.home())
        self.root = Path(self.temp.name)
        self.calls = []
        self.fail_install = False

    def tearDown(self):
        self.temp.cleanup()

    def command(self, argv):
        self.calls.append(argv[0])
        db = self.root / 'auth' / 'auth.db'
        if argv[0] == 'bootstrap':
            with sqlite3.connect(db) as conn:
                conn.executescript('CREATE TABLE firm(id TEXT); CREATE TABLE users(id TEXT, firm_id TEXT, email TEXT, display_name TEXT, active INTEGER, is_admin INTEGER); CREATE TABLE installation(id INTEGER, auth_installation_id TEXT);')
                conn.execute('INSERT INTO firm VALUES (?)', ('firm',))
                conn.execute('INSERT INTO users VALUES (?, ?, ?, ?, ?, ?)', ('user1', 'firm', role.EMAIL, role.NAME, 1, 1))
            conn.close()
            (db.parent / 'code-hmac.key').write_bytes(b's' * 32)
            os.chmod(db, 0o600)
            os.chmod(db.parent / 'code-hmac.key', 0o600)
        elif self.fail_install:
            raise RuntimeError('simulated interruption')
        else:
            with sqlite3.connect(db) as conn:
                conn.execute('INSERT INTO installation VALUES (1, ?)', ('lpa_' + 'a' * 32,))
            conn.close()

    def test_first_run_and_idempotence(self):
        role.run(self.root, self.command)
        before = (self.root / 'auth' / 'auth.db').read_bytes()
        role.run(self.root, self.command)
        self.assertEqual(self.calls, ['bootstrap', 'installation'])
        self.assertEqual((self.root / 'auth' / 'auth.db').read_bytes(), before)

    def test_interrupted_retry_preserves_identity(self):
        self.fail_install = True
        with self.assertRaises(RuntimeError):
            role.run(self.root, self.command)
        with closing(sqlite3.connect(self.root / 'auth' / 'auth.db')) as db:
            identity = db.execute('SELECT id FROM users').fetchone()
        self.fail_install = False
        role.run(self.root, self.command)
        with closing(sqlite3.connect(self.root / 'auth' / 'auth.db')) as db:
            self.assertEqual(db.execute('SELECT id FROM users').fetchone(), identity)
        self.assertEqual(self.calls, ['bootstrap', 'installation', 'installation'])

    def test_preexisting_mismatch_is_not_modified(self):
        role.run(self.root, self.command)
        with sqlite3.connect(self.root / 'auth' / 'auth.db') as db:
            db.execute("UPDATE users SET email = 'other@example.invalid'")
        db.close()
        before = (self.root / 'auth' / 'auth.db').read_bytes()
        with self.assertRaises(ValueError):
            role.run(self.root, self.command)
        self.assertEqual((self.root / 'auth' / 'auth.db').read_bytes(), before)
        self.assertEqual(len(self.calls), 2)

    def test_sidecar_is_ambiguous_and_untouched(self):
        role.run(self.root, self.command)
        sidecar = self.root / 'auth' / 'auth.db-journal'
        sidecar.write_bytes(b'unknown')
        with self.assertRaises(ValueError):
            role.run(self.root, self.command)
        self.assertEqual(sidecar.read_bytes(), b'unknown')
        self.assertEqual(len(self.calls), 2)

    def test_unowned_existing_state_fails_without_writing(self):
        (self.root / 'auth').mkdir()
        with self.assertRaises(ValueError):
            role.run(self.root, self.command)
        self.assertEqual(list(self.root.iterdir()), [self.root / 'auth'])

    def test_invalid_key_is_not_adopted_or_replaced(self):
        role.run(self.root, self.command)
        key = self.root / 'auth' / 'code-hmac.key'
        key.write_bytes(b'truncated')
        with self.assertRaises(ValueError):
            role.run(self.root, self.command)
        self.assertEqual(key.read_bytes(), b'truncated')
        self.assertEqual(len(self.calls), 2)

    def test_retry_syncs_marker_before_any_auth_command(self):
        original = os.fsync
        with patch.object(role.os, 'fsync', side_effect=OSError('synthetic failure')):
            with self.assertRaises(OSError):
                role.run(self.root, self.command)
        self.assertEqual(self.calls, [])
        marker = (self.root / '.synthetic-auth-init').stat()
        directory = self.root.stat()
        expected = [(marker.st_dev, marker.st_ino), (directory.st_dev, directory.st_ino)]

        for failure in range(2):
            syncs = []

            def fail_sync(fd):
                item = os.fstat(fd)
                syncs.append((item.st_dev, item.st_ino))
                if len(syncs) == failure + 1:
                    raise OSError('synthetic retry sync failure')
                original(fd)

            with patch.object(role.os, 'fsync', side_effect=fail_sync):
                with self.assertRaises(OSError):
                    role.run(self.root, self.command)
            self.assertEqual(syncs, expected[:failure + 1])
            self.assertEqual(self.calls, [])

        syncs = []

        def sync(fd):
            item = os.fstat(fd)
            syncs.append((item.st_dev, item.st_ino))
            original(fd)

        def command(args):
            self.assertEqual(syncs[:2], expected)
            self.command(args)

        with patch.object(role.os, 'fsync', side_effect=sync):
            role.run(self.root, command)


if __name__ == '__main__':
    unittest.main()
