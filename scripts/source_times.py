#!/usr/bin/env python3
"""Let Cargo reuse a build cache made from another checkout.

Cargo compares modification times, and a checkout makes every file new. Files
and folders that match the record saved with the cache get their old times
back. The record is then rewritten for this checkout.
"""

import json
import os
from pathlib import Path, PurePosixPath
import subprocess
import sys

FIXED = 946_684_800 * 10**9


def tracked(root):
    listing = subprocess.run(
        ['git', 'ls-files', '--stage', '-z'], cwd=root, check=True, capture_output=True
    ).stdout.decode()
    entries = (entry.split('\t', 1) for entry in listing.split('\0') if entry)
    return {path: content for content, path in entries}


def folders(paths):
    return {str(parent) for path in paths for parent in PurePosixPath(path).parents}


def set_time(path, time):
    os.utime(path, ns=(time, time))


def replay(root, record):
    """Returns how many tracked files kept their time."""
    files = tracked(root)
    before = json.loads(record.read_text()) if record.is_file() else {'files': {}, 'times': {}}
    old = before['files']
    changed = {path for path in files.keys() | old.keys() if files.get(path) != old.get(path)}
    same = (files.keys() - changed) | (folders(files) - folders(changed))
    for path in same & before['times'].keys():
        set_time(root / path, before['times'][path])
    times = {path: os.stat(root / path).st_mtime_ns for path in files.keys() | folders(files)}
    record.parent.mkdir(parents=True, exist_ok=True)
    record.write_text(json.dumps({'files': files, 'times': times}))
    return len(files.keys() - changed)


def fix_standard_library():
    sysroot = subprocess.run(
        ['rustc', '--print', 'sysroot'], check=True, capture_output=True, text=True
    ).stdout.strip()
    for folder, _, names in os.walk(Path(sysroot, 'lib', 'rustlib', 'src')):
        for name in names:
            set_time(Path(folder, name), FIXED)
        set_time(folder, FIXED)


if __name__ == '__main__':
    kept = replay(Path.cwd(), Path(sys.argv[1]))
    fix_standard_library()
    print(f'{kept} source files are unchanged since the cached build')
