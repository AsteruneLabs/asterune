import importlib.util
import os
from pathlib import Path
import tempfile
import subprocess
import time
import unittest

SPEC = importlib.util.spec_from_file_location('prune', Path(__file__).with_name('prune-build-cache.py'))
prune = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(prune)


class CachePolicyTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / 'src').mkdir()
        (self.root / 'src/lib.rs').write_text('')
        (self.root / 'Cargo.toml').write_text('[package]\nname="cache-policy-test"\nversion="0.1.0"\nedition="2024"\n')
        self.target = self.root / 'target'
        self.debug = self.target / 'debug'
        self.debug.mkdir(parents=True)
        (self.target / 'CACHEDIR.TAG').write_text('Signature: 8a477f597d28d172789f06886806bc55\n')
        (self.debug / 'old-build').write_bytes(b'x' * 65536)
        (self.debug / '.cargo-lock').touch()
        self.capture = self.target / 'vprobe/capture.png'
        self.capture.parent.mkdir()
        self.capture.write_bytes(b'capture')
        self.release = self.target / 'release/shipping-build'
        self.release.parent.mkdir()
        self.release.write_bytes(b'release')

    def test_preview_never_removes_output(self):
        prune.prune(self.root, max_gib=0.000001)
        self.assertTrue((self.debug / 'old-build').exists())

    def test_under_budget_preserves_warm_cache(self):
        prune.prune(self.root, apply=True)
        self.assertTrue((self.debug / 'old-build').exists())

    def test_clean_preserves_source_release_and_captures(self):
        prune.prune(self.root, max_gib=0.000001, apply=True)
        self.assertFalse((self.debug / 'old-build').exists())
        self.assertEqual(self.capture.read_bytes(), b'capture')
        self.assertEqual(self.release.read_bytes(), b'release')
        self.assertTrue((self.root / 'src/lib.rs').exists())

    def add_copy(self, age, digest, package='asterune-render', target='lib-asterune_render'):
        """One built copy of a crate, `age` hours old: what Cargo leaves for it."""
        files = [
            self.debug / 'incremental' / f'asterune_render-{digest}' / 'state.bin',
            self.debug / '.fingerprint' / f'{package}-{digest}' / f'{target}.json',
            self.debug / 'deps' / f'libasterune_render-{digest}.rlib',
        ]
        for path in files:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b'x' * 2**20)
            built = time.time() - age * 3600
            os.utime(path, (built, built))
            os.utime(path.parent, (built, built))
        return files

    def test_prune_removes_oldest_copies_first(self):
        copies = [self.add_copy(age, f'{age:016x}') for age in range(1, 6)]
        prune.prune(self.root, max_gib=10 / 1024, apply=True)
        left = [[path.exists() for path in files] for files in copies]
        self.assertEqual(left, [[True] * 3] * 3 + [[False] * 3] * 2)
        self.assertTrue((self.debug / 'old-build').exists())

    def test_prune_stops_at_size_limit(self):
        copies = [self.add_copy(age, f'{age:016x}') for age in range(1, 6)]
        prune.prune(self.root, max_gib=13 / 1024, apply=True)
        self.assertTrue(all(path.exists() for path in copies[3]))
        self.assertFalse(any(path.exists() for path in copies[4]))

    def test_prune_preserves_dependency_fingerprints(self):
        for age in range(1, 6):
            self.add_copy(age, f'{age:016x}', package='serde', target='lib-serde')
        names = {path.parent.name for _, paths in prune.superseded(self.debug) for path in paths}
        self.assertEqual(names, {'incremental'})

    def test_prune_distinguishes_targets_within_crate(self):
        for age, target in enumerate(('lib-a', 'test-lib-a', 'bin-a', 'example-a'), 1):
            self.add_copy(age, f'{age:016x}', target=target)
        kinds = {path.parent.name for _, paths in prune.superseded(self.debug) for path in paths}
        self.assertNotIn('.fingerprint', kinds)

    @unittest.skipIf(os.name == 'nt', 'Unix Cargo locks')
    def test_cargo_build_waits_for_cleanup_lock(self):
        marker = self.root / 'build-started'
        (self.root / 'build.rs').write_text('fn main() { std::fs::write("build-started", "started").unwrap(); }')
        with prune.idle_build(self.debug) as idle:
            self.assertTrue(idle)
            process = subprocess.Popen(['cargo', 'check', '--offline', '--color=never'], cwd=self.root,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                # Cargo must not start compiling into a profile being cleaned.
                time.sleep(0.5)
                self.assertIsNone(process.poll())
                self.assertFalse(marker.exists())
            except BaseException:
                process.kill()
                process.communicate()
                raise
        output, error = process.communicate(timeout=60)
        self.assertEqual(process.returncode, 0, error)
        self.assertTrue(marker.exists())
        self.assertIn('Blocking waiting for file lock', error)

    def test_cleanup_keeps_lock_inodes(self):
        with prune.idle_build(self.debug):
            before = {name: (self.debug / name).stat().st_ino for name in prune.LOCKS}
        prune.prune(self.root, max_gib=0.000001, apply=True)
        self.assertEqual(before, {name: (self.debug / name).stat().st_ino for name in prune.LOCKS})

    def test_unknown_cargo_lock_is_rejected(self):
        (self.debug / '.cargo-future-lock').touch()
        with self.assertRaises(RuntimeError):
            prune.prune(self.root, max_gib=0.000001, apply=True)

    def test_refuses_missing_cargo_tag(self):
        (self.target / 'CACHEDIR.TAG').unlink()
        with self.assertRaises(ValueError):
            prune.prune(self.root, max_gib=0.000001, apply=True)

    @unittest.skipIf(os.name == 'nt', 'Unix Cargo lock')
    def test_active_build_is_skipped(self):
        import fcntl
        with (self.debug / '.cargo-lock').open('rb') as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            prune.prune(self.root, max_gib=0.000001, apply=True)
        self.assertTrue((self.debug / 'old-build').exists())

    def test_refuses_symlinked_debug(self):
        moved = self.target / 'saved-debug'
        self.debug.rename(moved)
        self.debug.symlink_to(moved, target_is_directory=True)
        with self.assertRaises(ValueError):
            prune.prune(self.root, max_gib=0.000001, apply=True)

    def test_hardlinks_are_counted_once(self):
        before = prune.allocated_bytes(self.debug)
        os.link(self.debug / 'old-build', self.debug / 'same-build')
        self.assertEqual(prune.allocated_bytes(self.debug), before)


if __name__ == '__main__':
    unittest.main()
