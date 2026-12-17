#!/usr/bin/env python3
"""Exercise synthetic retries between completed Auth commands and postcondition checks."""
import argparse
import importlib.util
from pathlib import Path
import sqlite3
import subprocess
import tempfile

spec = importlib.util.spec_from_file_location('firm_init', Path(__file__).with_name('role.py'))
role = importlib.util.module_from_spec(spec)
spec.loader.exec_module(role)


def identity(root):
    with sqlite3.connect(root / 'auth' / 'auth.db') as db:
        return (db.execute('SELECT id FROM users').fetchone(),
                db.execute('SELECT auth_installation_id FROM installation').fetchone())


def rehearse(binary, interrupt):
    with tempfile.TemporaryDirectory(prefix='linchpin-real-init-', dir=Path.home()) as tmp:
        root = Path(tmp)

        def command(args):
            subprocess.run([str(binary), *args], check=True, timeout=30, env={},
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
            if args[0] == interrupt:
                raise InterruptedError('synthetic interruption after command')

        try:
            role.run(root, command)
        except InterruptedError:
            pass
        else:
            raise AssertionError('interruption did not occur')
        before = identity(root)

        def resume(args):
            subprocess.run([str(binary), *args], check=True, timeout=30, env={},
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)

        role.run(root, resume)
        after = identity(root)
        if before[0] != after[0] or after[1] is None:
            raise RuntimeError('synthetic identity was lost on retry')
        if before[1] is not None and before[1] != after[1]:
            raise RuntimeError('installation identity changed on retry')
        role.run(root, lambda _: (_ for _ in ()).throw(AssertionError('unexpected initialization')))
        if identity(root) != after:
            raise RuntimeError('repeated initialization changed identity')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--auth-server', required=True, type=Path)
    binary = parser.parse_args().auth_server
    if not binary.is_absolute() or binary.is_symlink() or not binary.is_file():
        parser.error('provide an absolute path to a trusted locally built Auth binary')
    for step in ('bootstrap', 'installation'):
        rehearse(binary, step)
    print('PASS: real Auth retries after completed commands preserve synthetic identities')


if __name__ == '__main__':
    main()
