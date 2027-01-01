#!/usr/bin/env python3
"""Bound the workspace's regenerable debug cache; preview unless --apply.

Above the limit, superseded copies go first, oldest first: every feature
selection, profile and compiler leaves its own copy of each workspace crate.
The whole cache goes only when that is not enough.
"""

import argparse
from contextlib import contextmanager, ExitStack
import math
import os
from pathlib import Path
import re
import shutil
import stat

LOCKS = ('.cargo-lock', '.cargo-build-lock', '.cargo-artifact-lock')

KEPT_COPIES = 3
HASHED = re.compile(r'^(?P<name>.+)-(?P<hash>[0-9a-z]+)$')
OUTPUT = re.compile(r'-(?P<hash>[0-9a-f]{16})(?:\.|$)')
OURS = ('asterune-', 'asterune_')


def allocated_bytes(directory):
    if not directory.is_dir():
        return getattr(directory.lstat(), 'st_blocks', 0) * 512
    seen = set()
    total = 0
    for parent, directories, files in os.walk(directory, followlinks=False):
        directories[:] = [name for name in directories if not (Path(parent) / name).is_symlink()]
        for name in files:
            try:
                info = (Path(parent) / name).lstat()
            except FileNotFoundError:
                continue
            identity = (info.st_dev, info.st_ino)
            if not stat.S_ISREG(info.st_mode) or identity in seen:
                continue
            seen.add(identity)
            total += getattr(info, 'st_blocks', (info.st_size + 511) // 512) * 512
    return total


@contextmanager
def idle_build(directory):
    """Hold all Cargo profile locks until cleanup finishes; never wait on a build."""
    try:
        import fcntl
    except ImportError:
        raise RuntimeError('Automatic cleanup requires Unix file locks') from None
    unknown = {p.name for p in directory.glob('.cargo*lock')} - set(LOCKS)
    if unknown:
        raise RuntimeError(f'Unrecognized Cargo lock files; refusing cleanup: {unknown}')
    with ExitStack() as stack:
        for name in LOCKS:
            descriptor = os.open(directory / name, os.O_RDWR | os.O_CREAT | getattr(os, 'O_NOFOLLOW', 0), 0o644)
            handle = stack.enter_context(os.fdopen(descriptor, 'r+b'))
            try:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                yield False
                return
        yield True


def superseded(debug):
    """`(built, paths)` of each copy of a workspace crate past its newest few, oldest first.

    Copies are alike when Cargo builds them from the same target of the same
    package. Dependencies are left out: they are built once and stay in use,
    so their age says nothing.
    """
    copies = {}
    if (debug / 'incremental').is_dir():
        for path in (debug / 'incremental').iterdir():
            if match := HASHED.match(path.name):
                copies.setdefault(('incremental', match['name']), []).append(
                    (path.stat().st_mtime, [path]))
    outputs = {}
    for folder in ('deps', 'examples'):
        if (debug / folder).is_dir():
            for path in (debug / folder).iterdir():
                if match := OUTPUT.search(path.name):
                    outputs.setdefault(match['hash'], []).append(path)
    if (debug / '.fingerprint').is_dir():
        for path in (debug / '.fingerprint').iterdir():
            match = HASHED.match(path.name)
            if not match or not match['name'].startswith(OURS):
                continue
            described = sorted(path.glob('*.json'))
            if not described:
                continue
            paths = [path, debug / 'build' / path.name, *outputs.get(match['hash'], [])]
            copies.setdefault((match['name'], described[0].name), []).append(
                (described[0].stat().st_mtime, [each for each in paths if each.exists()]))
    old = [copy for group in copies.values()
           for copy in sorted(group, key=lambda copy: copy[0], reverse=True)[KEPT_COPIES:]]
    return sorted(old, key=lambda copy: copy[0])


def remove(path):
    if path.is_symlink() or not path.is_dir():
        path.unlink(missing_ok=True)
    else:
        shutil.rmtree(path)


def prune(root, max_gib=64, apply=False):
    root = Path(root).resolve()
    target = root / 'target'
    debug = target / 'debug'
    if target.is_symlink() or debug.is_symlink():
        raise ValueError('Refusing a symlinked build directory')
    if not debug.exists():
        print('[build-cache] No debug cache to clean.')
        return
    tag = target / 'CACHEDIR.TAG'
    if not (root / 'Cargo.toml').is_file() or not tag.is_file() or not tag.read_text().startswith(
        'Signature: 8a477f597d28d172789f06886806bc55'
    ):
        raise ValueError('Refusing an unrecognized Cargo target directory')
    with idle_build(debug) as idle:
        if not idle:
            print('[build-cache] Build active; leaving the cache alone.')
            return
        size = allocated_bytes(debug)
        print(f'[build-cache] Debug cache: {size / 2**30:.2f} GiB; limit: {max_gib:g} GiB.')
        if size <= max_gib * 2**30:
            return
        verb = 'Removed' if apply else 'Would remove'
        count = 0
        for _, paths in superseded(debug):
            if size <= max_gib * 2**30:
                break
            count += 1
            for path in paths:
                size -= allocated_bytes(path)
                if apply:
                    remove(path)
        print(f'[build-cache] {verb} {count} superseded copies; {size / 2**30:.2f} GiB left.')
        if size <= max_gib * 2**30:
            return
        if not apply:
            print('[build-cache] Would then clean all debug artifacts. Pass --apply to clean.')
            return
        for child in debug.iterdir():
            if child.name in LOCKS:
                continue
            remove(child)
        print('[build-cache] Cleaned debug artifacts; kept Cargo lock files.')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--max-gib', type=float, default=64)
    parser.add_argument('--apply', action='store_true')
    args = parser.parse_args()
    if not math.isfinite(args.max_gib) or args.max_gib <= 0:
        parser.error('--max-gib must be a positive finite number')
    prune(Path(__file__).resolve().parents[1], args.max_gib, args.apply)


if __name__ == '__main__':
    main()
