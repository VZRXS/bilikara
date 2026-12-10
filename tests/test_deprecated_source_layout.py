"""Actual entry, import and resource-path checks for the retained source Host."""
from __future__ import annotations

import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
RUNNER = ROOT / "deprecated" / "run_source.py"
PACKAGE = ROOT / "deprecated" / "bilikara"


class DeprecatedSourceLayoutTest(unittest.TestCase):
    def test_help_from_unrelated_working_directory_does_not_start_the_host(self):
        with TemporaryDirectory(prefix="source entry 空 ") as temporary:
            directory = Path(temporary)
            home = directory / "home"
            home.mkdir()
            env = {**os.environ, "BILIKARA_HOME": str(home)}
            # This entry must select its package itself, including in a fresh
            # child that did not inherit the compatibility test runner.
            env.pop("PYTHONPATH", None)
            for args, expected in ((["--help"], "retained Python"),
                                   (["-m", "bilikara", "--help"], "--headless")):
                with self.subTest(args=args):
                    result = subprocess.run(
                        [sys.executable, str(RUNNER), *args], cwd=directory,
                        env=env, capture_output=True, encoding="utf-8", timeout=20,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn(expected, result.stdout)
                    self.assertEqual(list(home.iterdir()), [])

    def test_source_wrappers_forward_arguments_and_failure_status(self):
        if os.name == "nt":
            commands = [[os.environ.get("ComSpec", "cmd.exe"), "/d", "/c",
                         str(ROOT / "scripts" / "start_debug_log.bat")]]
        else:
            commands = [["bash", str(ROOT / name)] for name in
                        ("start_bilikara.sh", "scripts/start_debug_log.sh")]
        with TemporaryDirectory(prefix="source wrapper 空 ") as temporary:
            directory = Path(temporary)
            home = directory / "home"
            home.mkdir()
            env = {**os.environ, "BILIKARA_HOME": str(home)}
            env.pop("PYTHONPATH", None)
            for command in commands:
                for argument, expected_status in (("--help", 0), ("--unknown-source-option", 2)):
                    with self.subTest(command=command, argument=argument):
                        result = subprocess.run(
                            [*command, argument], cwd=directory, env=env,
                            capture_output=True, encoding="utf-8", timeout=20,
                        )
                        self.assertEqual(result.returncode, expected_status, result.stderr)
                        self.assertIn("usage:", result.stdout + result.stderr)
                        self.assertEqual(list(home.iterdir()), [])

    def test_script_preserves_arguments_siblings_and_canonical_child_imports(self):
        with TemporaryDirectory(prefix="source script 空 ") as temporary:
            directory = Path(temporary)
            script_directory = directory / "scripts with spaces"
            script_directory.mkdir()
            (script_directory / "neighbor.py").write_text("VALUE = 'sibling fixture'\n", encoding="utf-8")
            script = script_directory / "probe.py"
            script.write_text(
                "import json, os, subprocess, sys\n"
                "from pathlib import Path\n"
                "import bilikara, neighbor\n"
                "child = subprocess.run([sys.executable, '-c', "
                "'import bilikara; print(bilikara.__file__)'], check=True, "
                "capture_output=True, encoding='utf-8', timeout=10)\n"
                "print(json.dumps({'cwd':str(Path.cwd()), 'argv':sys.argv[1:], "
                "'sibling':neighbor.VALUE, 'package':bilikara.__file__, "
                "'child':child.stdout.strip(), 'alias': 'deprecated.bilikara' in sys.modules}))\n",
                encoding="utf-8",
            )
            arguments = ["literal $(no-shell)", "two words", "中文 & value"]
            env = dict(os.environ)
            env.pop("PYTHONPATH", None)
            result = subprocess.run(
                [sys.executable, str(RUNNER), str(script), *arguments], cwd=directory,
                env=env, capture_output=True, encoding="utf-8", timeout=20,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            observed = json.loads(result.stdout)
            # Windows may report the inherited cwd through its 8.3 alias;
            # require the same directory, not an identical path spelling.
            self.assertTrue(
                Path(observed["cwd"]).samefile(directory),
                f"runner changed cwd: {observed['cwd']!r} != {str(directory)!r}",
            )
            self.assertEqual(observed["argv"], arguments)
            self.assertEqual(observed["sibling"], "sibling fixture")
            self.assertEqual(Path(observed["package"]).resolve(), PACKAGE / "__init__.py")
            self.assertEqual(Path(observed["child"]).resolve(), PACKAGE / "__init__.py")
            self.assertFalse(observed["alias"])

    def test_runner_restores_environment_and_propagates_system_exit(self):
        spec = importlib.util.spec_from_file_location("source_entry_under_test", RUNNER)
        entry = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(entry)
        with TemporaryDirectory(prefix="source scope 空 ") as temporary:
            script = Path(temporary) / "exit.py"
            script.write_text("raise SystemExit(7)\n", encoding="utf-8")
            for inherited in (None, "", "caller-owned-path"):
                with self.subTest(inherited=inherited), patch.dict(os.environ):
                    if inherited is None:
                        os.environ.pop("PYTHONPATH", None)
                    else:
                        os.environ["PYTHONPATH"] = inherited
                    previous_path, previous_argv = sys.path[:], sys.argv
                    previous_cwd = Path.cwd()
                    with self.assertRaises(SystemExit) as failure:
                        entry.main([str(script)])
                    self.assertEqual(failure.exception.code, 7)
                    self.assertEqual(sys.path, previous_path)
                    self.assertIs(sys.argv, previous_argv)
                    self.assertEqual(os.environ.get("PYTHONPATH"), inherited)
                    self.assertEqual(Path.cwd(), previous_cwd)

    def test_source_resources_and_default_data_stay_at_the_repository_root(self):
        from bilikara import config, launcher

        with patch.dict(os.environ, {}, clear=True), patch.object(sys, "frozen", False, create=True):
            self.assertEqual(config._resource_root(), ROOT)
            self.assertEqual(config._default_app_home(), ROOT)
            self.assertEqual(launcher._fallback_app_home(), ROOT)
        self.assertEqual(config.STATIC_DIR, ROOT / "static")
        self.assertEqual(config.APP_VERSION_FILE, ROOT / "APP_VERSION")

    def test_ffi_lookup_uses_source_root_and_preserves_frozen_candidates(self):
        from bilikara import rust_backend, rust_runtime

        with TemporaryDirectory(prefix="source FFI 空 ") as temporary:
            root = Path(temporary).resolve()
            executable = root / "application" / "python"
            source = root / "deprecated" / "bilikara"
            with patch.dict(os.environ, {}, clear=True), patch.object(sys, "frozen", False, create=True), \
                    patch.object(sys, "executable", str(executable)), \
                    patch.object(rust_backend.platform, "system", return_value="Linux"), \
                    patch.object(rust_backend, "__file__", str(source / "rust_backend.py")), \
                    patch.object(rust_runtime, "__file__", str(source / "rust_runtime.py")):
                core = root / "rust" / "target" / "release" / "libbilikara_rust.so"
                core.parent.mkdir(parents=True)
                core.touch()
                self.assertEqual(rust_backend._get_rust_lib_path(), core)
                self.assertEqual(rust_runtime._runtime_library_candidates()[:2], [
                    root / "rust-runtime" / "target" / "release" / "libbilikara_runtime.so",
                    root / "rust-runtime" / "target" / "debug" / "libbilikara_runtime.so",
                ])

            frozen_root = root / "frozen"
            frozen_package = frozen_root / "bilikara"
            meipass = root / "extracted"
            with patch.dict(os.environ, {}, clear=True), patch.object(sys, "frozen", True, create=True), \
                    patch.object(sys, "_MEIPASS", str(meipass), create=True), \
                    patch.object(sys, "executable", str(executable)), \
                    patch.object(rust_backend.platform, "system", return_value="Linux"), \
                    patch.object(rust_backend, "__file__", str(frozen_package / "rust_backend.py")), \
                    patch.object(rust_runtime, "__file__", str(frozen_package / "rust_runtime.py")):
                frozen_core = meipass / "rust" / "libbilikara_rust.so"
                frozen_core.parent.mkdir(parents=True)
                frozen_core.touch()
                self.assertEqual(rust_backend._get_rust_lib_path(), frozen_core)
                candidates = rust_runtime._runtime_library_candidates()
                self.assertEqual(candidates[:2], [
                    frozen_root / "rust-runtime" / "target" / "release" / "libbilikara_runtime.so",
                    frozen_root / "rust-runtime" / "target" / "debug" / "libbilikara_runtime.so",
                ])
                self.assertIn(meipass / "rust" / "libbilikara_runtime.so", candidates)
                self.assertIn(executable.parent / "rust" / "libbilikara_runtime.so", candidates)
                from bilikara import config
                self.assertEqual(config._resource_root(), meipass)


if __name__ == "__main__":
    unittest.main()
