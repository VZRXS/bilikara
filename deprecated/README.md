# Retained Python Host and compatibility code

The current desktop, Android and iOS products use the Rust Host and shared
Rust AppState. `bilikara/` in this directory contains the old Python Host,
transport/FFI adapters and frozen compatibility references. It is not a native
product payload or a second business-state authority.

From the repository root, use the explicit standard-library runner:

```sh
python deprecated/run_source.py -m bilikara
python deprecated/run_source.py -m bilikara --no-browser --headless --host 127.0.0.1 --port 8080
python deprecated/run_source.py -m unittest discover -s tests -v
python deprecated/run_source.py scripts/dev_smoke_test.py --help
```

The logical import name remains `bilikara`. The runner adds this directory and
the real repository to module discovery only for its process and child
processes. It preserves the caller's working directory and the existing
resource, default data and FFI-library roots. No root package shim or global
`PYTHONPATH` setup is required. `start_bilikara.sh` and the debug-log wrappers
remain compatibility conveniences and forward through the runner.

Build both current release FFI libraries before the required compatibility
tests. CI retains `BILIKARA_REQUIRE_RUST_LIB=1` and
`BILIKARA_RUST_STRICT_EQUIVALENCE=1`; moving the files does not relax these
gates or permit new Python business semantics. Standalone build, IPA,
publication and third-party tools stay in their maintained locations according
to responsibility, even when they use Python.

See [Source compatibility](../docs/source-compatibility.md) for retained
capabilities and failure semantics, [native development](../docs/native-desktop.md)
for the Rust product, and [AGENTS.md](../AGENTS.md) for ownership and validation
rules. Update those guides with future entry, directory or architecture changes;
keep historical release/research references distinguishable from current usage.
