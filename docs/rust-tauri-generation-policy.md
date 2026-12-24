# Rust and Tauri version policy

What is pinned, when to raise it and how to go back. [CI and Bundle](ci.md) owns
the test matrix, [native desktop](native-desktop.md) the build commands.

## What is pinned

| Item | Version | Pinned in |
| --- | --- | --- |
| Rust compiler for CI and release builds | 1.97.0 stable | `rust-toolchain.toml` |
| `tauri` crate | 2.12.3, exact | `src-tauri/Cargo.toml` |
| `@tauri-apps/cli` | 2.12.3, exact | `package.json` |
| Node.js | 24 | `.nvmrc`, `engines` in `package.json` |
| Legacy Python FFI, C ABI generation | 1 | `rust/src/ffi.rs`, `rust-runtime/src/ffi.rs` |

The minimum compiler (`rust-version`) is a separate number per crate:

| Crate | Edition | Minimum Rust |
| --- | --- | --- |
| `rust/` | 2024 | 1.85 |
| `rust-runtime/` | 2024 | 1.88 |
| `xtask/` | 2024 | 1.88 |
| `src-tauri/` | 2024 | 1.90 |
| `media-engine/` | 2021 | 1.90 |

Edition 2024 sets the floor of 1.85, locked dependencies the higher ones (Tauri
2.12 needs 1.90); `media-engine/` follows the shell that links it. The whole project
therefore needs 1.90. Raise a `rust-version`
only when the code or a needed dependency requires it, not to match the pinned
compiler.

The lockfiles are release inputs: `Cargo.lock` in each of the five crates above and
`package-lock.json`. They describe the exact graph that was tested. CI and release
builds use `cargo ... --locked` and `npm ci`; fix a locked-build failure with a
deliberate dependency update, never by resolving another graph. Review manifest and
lockfile changes together, and do not edit a single transitive package by hand.

## Limits

- Stable Rust only: no nightly, beta, unstable features or unreviewed Git revisions.
- Tauri v2 only: no v1 compatibility branches, v1 allowlist or v1 plugins, and no v3
  prereleases in product builds.
- Tauri's internal crates (`tauri-build`, `tauri-runtime-wry`, `tauri-utils` and
  others) have their own release cadence. Do not force them to the patch number of
  `tauri`.
- Keep the C ABI and its strict tests while the retained Python Source Host uses them.
  The libraries are not part of any native product.

## When to raise a version

A newer release alone is not a reason, and no automation opens pull requests for patch
releases. Raise the compiler or Tauri when

- a security advisory affects the project (at once, after checking impact and fix);
- a relevant bug is fixed, or a feature or dependency needs it;
- a supported platform build is broken;
- the dependency review is due, about every two to three months; or
- a larger application release refreshes its baseline.

A review may group compatible updates. Keep unrelated application changes out of it.

## How to raise it

1. Use a dedicated commit that changes the toolchain or manifests and all affected
   lockfiles together. Some tests name the Tauri version, for example
   `tests/macos_tauri_source_contract.test.mjs`.
2. Inspect the resolved Tauri graph.
3. Run Full CI and a Bundle of all six packages on that commit. They cover the locked
   formatting, Clippy and test runs, the Source/FFI tests with
   `BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1`, and the
   verification of extracted packages.
4. Report each platform on its own. A result on one OS or architecture says nothing
   about another, and signing, installation and device tests are separate results.

## How to go back

Find the last good commit and revert the change as a whole: `rust-toolchain.toml`,
manifests, lockfiles and package files together. Then run the affected builds and tests
again. Never move a release tag; withdraw or replace the broken release. If a security
advisory affects the old version, choose another fixed stable Rust or Tauri v2 version
instead of returning to it.
