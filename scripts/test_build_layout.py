from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]


class BuildLayoutTests(unittest.TestCase):
    def test_integration_suite_includes_all_game_core_scenarios(self):
        crate = ROOT / 'crates/game-core'
        manifest = tomllib.loads((crate / 'Cargo.toml').read_text())
        self.assertFalse(manifest['package']['autotests'])
        target = next(test for test in manifest['test'] if test['name'] == 'integration')
        suite = crate / target['path']
        standalone = {crate / test['path'] for test in manifest['test'] if test != target}
        self.assertTrue(all(path.is_file() for path in standalone))
        scenarios = {path.stem for path in suite.parent.glob('*.rs')
                     if path != suite and path not in standalone}
        modules = re.findall(r'^mod (\w+);$', suite.read_text(), re.MULTILINE)
        self.assertEqual(set(modules), scenarios)
        self.assertEqual(len(modules), len(scenarios))

    def test_examples_require_explicit_registration_and_feature(self):
        for name in ['game-core', 'core-scripts', 'engine', 'studio']:
            with self.subTest(crate=name):
                crate = ROOT / 'crates' / name
                manifest = tomllib.loads((crate / 'Cargo.toml').read_text())
                self.assertFalse(manifest['package']['autoexamples'])
                self.assertIn('examples', manifest['features'])

                examples = crate / 'examples'
                sources = set(examples.glob('*.rs')) | set(examples.glob('*/main.rs'))
                registered = set()
                for target in manifest['example']:
                    self.assertIn('examples', target['required-features'], target['name'])
                    if 'path' in target:
                        path = crate / target['path']
                    else:
                        flat = examples / f"{target['name']}.rs"
                        path = flat if flat.is_file() else examples / target['name'] / 'main.rs'
                    self.assertTrue(path.is_file(), path)
                    self.assertNotIn(path, registered)
                    registered.add(path)
                self.assertEqual(registered, sources)


if __name__ == '__main__':
    unittest.main()
