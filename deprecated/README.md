# Retained Python Host and compatibility code

The desktop, Android and iOS products use the Rust Host and its shared AppState.
`bilikara/` in this directory contains the old Python Host, its transport/FFI
adapters and frozen compatibility references. It is neither a native product payload
nor a second business-state authority, and it gets no new business rules.

From the repository root, use the explicit standard-library runner:

```sh
python deprecated/run_source.py -m bilikara
python deprecated/run_source.py -m bilikara --no-browser --headless --host 127.0.0.1 --port 8080
python deprecated/run_source.py -m unittest discover -s tests -v
python deprecated/run_source.py scripts/dev_smoke_test.py --help
```

The import name is `bilikara`. The runner adds this directory and the repository root
to module discovery only for its own process and children, so no root package shim or
global `PYTHONPATH` is needed. It keeps the caller's working directory; resources,
default data and FFI libraries still belong to the repository root.
`start_bilikara.sh` and the debug-log wrappers in `scripts/` forward to it.

Build both release FFI libraries first (`npm run build:rust`). CI runs the tests with
`BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1`.

See [Source compatibility](../docs/source-compatibility.md) for retained capabilities
and failure semantics, [native development](../docs/native-desktop.md) for the Rust
product, and [AGENTS.md](../AGENTS.md) for ownership and validation rules.
