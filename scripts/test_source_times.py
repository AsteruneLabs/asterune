#!/usr/bin/env python3
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from source_times import replay


class SourceTimes(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.record = self.root / 'target' / 'times.json'
        self.git('init', '-q')
        for name in ('a/one.rs', 'a/two.rs', 'b/three.rs'):
            (self.root / name).parent.mkdir(exist_ok=True)
            (self.root / name).write_text(name)
        self.stage_at(1_000)
        replay(self.root, self.record)

    def git(self, *args):
        subprocess.run(['git', *args], cwd=self.root, check=True)

    def stage_at(self, seconds):
        self.git('add', 'a', 'b')
        for path in [*self.root.glob('[ab]/*'), self.root / 'a', self.root / 'b']:
            os.utime(path, (seconds, seconds))

    def time(self, name):
        return (self.root / name).stat().st_mtime

    def test_new_checkout_keeps_unchanged_times(self):
        self.stage_at(2_000)
        self.assertEqual(replay(self.root, self.record), 3)
        self.assertEqual([self.time(name) for name in ('a', 'a/one.rs', 'b/three.rs')], [1_000] * 3)

    def test_edit_keeps_new_time_for_file_and_folder(self):
        (self.root / 'a/one.rs').write_text('edited')
        self.stage_at(2_000)
        self.assertEqual(replay(self.root, self.record), 2)
        self.assertEqual([self.time(name) for name in ('a', 'a/one.rs')], [2_000] * 2)
        self.assertEqual([self.time(name) for name in ('a/two.rs', 'b')], [1_000] * 2)

    def test_removed_file_marks_folder_new(self):
        (self.root / 'a/two.rs').unlink()
        self.stage_at(2_000)
        replay(self.root, self.record)
        self.assertEqual([self.time(name) for name in ('a', 'a/one.rs', 'b')], [2_000, 1_000, 1_000])

    def test_second_checkout_compares_with_the_last(self):
        (self.root / 'a/one.rs').write_text('edited')
        self.stage_at(2_000)
        replay(self.root, self.record)
        self.stage_at(3_000)
        replay(self.root, self.record)
        self.assertEqual([self.time(name) for name in ('a/one.rs', 'a/two.rs')], [2_000, 1_000])


if __name__ == '__main__':
    unittest.main()
