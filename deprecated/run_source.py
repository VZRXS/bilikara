#!/usr/bin/env python3
"""Explicit launcher for the retained Python Host and compatibility tests.

Native product development and packaging do not invoke this entry. Only its
current process and children receive the legacy package search path.
"""
from __future__ import annotations

from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import sys


USAGE = """Usage: python deprecated/run_source.py -m MODULE [args ...]
       python deprecated/run_source.py SCRIPT.py [args ...]

Examples:
  python deprecated/run_source.py -m bilikara --help
  python deprecated/run_source.py -m unittest discover -s tests -v
  python deprecated/run_source.py scripts/dev_smoke_test.py --help

This is the retained Python source/compatibility entry. Native bilikara uses
Rust; this launcher does not change its build, package, or runtime paths.
"""


@contextmanager
def source_scope(script_directory: Path | None = None):
    package_root = Path(__file__).resolve().parent
    repository_root = package_root.parent
    roots = [str(package_root), str(repository_root)]
    import_roots = ([str(script_directory)] if script_directory else []) + roots
    old_path = sys.path[:]
    old_pythonpath = os.environ.get("PYTHONPATH")
    try:
        # Script execution retains its sibling imports. The canonical package
        # name remains bilikara; no deprecated.bilikara alias is installed.
        sys.path[:] = list(dict.fromkeys(import_roots + old_path))
        # Existing compatibility tests launch sys.executable children. Scope
        # their package selection to this invocation instead of requiring a
        # caller to export PYTHONPATH into an unrelated shell/native workflow.
        os.environ["PYTHONPATH"] = os.pathsep.join(
            roots + ([old_pythonpath] if old_pythonpath is not None else [])
        )
        yield
    finally:
        sys.path[:] = old_path
        if old_pythonpath is None:
            os.environ.pop("PYTHONPATH", None)
        else:
            os.environ["PYTHONPATH"] = old_pythonpath


def main(arguments: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if arguments is None else arguments)
    if args in (["--help"], ["-h"]):
        print(USAGE, end="")
        return 0
    if (not args
            or args[0] == "-m" and len(args) < 2
            or args[0].startswith("-") and args[0] != "-m"):
        print(USAGE, file=sys.stderr, end="")
        return 2

    old_argv = sys.argv
    try:
        if args[0] == "-m":
            module, *module_args = args[1:]
            sys.argv = [module, *module_args]
            with source_scope():
                runpy.run_module(module, run_name="__main__", alter_sys=True)
        else:
            script, *script_args = args
            sys.argv = [script, *script_args]
            with source_scope(Path(script).resolve().parent):
                runpy.run_path(script, run_name="__main__")
    finally:
        sys.argv = old_argv
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
