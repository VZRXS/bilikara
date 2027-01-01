# CI and Bundle

CI checks source behavior; Bundle builds and verifies install packages. A `v*` tag starts Release,
which calls Full CI, then Bundle, then publishes. The workflows, `.github/actions/`, `package.json`
and `scripts/ci_*.mjs` are the exact definition; this guide holds the rules behind them.

CI runs only in the public `VZRXS/bilikara` repository: job conditions stop it elsewhere, manual and
reusable calls included. Private development in `VZRXS/bilikara-next` uses local checks. Exports,
the public-only `ci-bundle.yml` wrapper, commit grouping and `--force-with-lease` are covered in
[AGENTS.md](../AGENTS.md#62-commit-organization-and-repository-flow).

## Plans

Plan compares the complete change list of the pull request or push:

| Plan | Changed files | Jobs |
| --- | --- | --- |
| Docs | Only `docs/**/*.md`, `README*.md`, `AGENTS.md` or `LICENSE` | Docs |
| Frontend | The above, plus top-level `static/*.css` or `index.html`, `remote.html`, `controller.html` | Frontend, Checks |
| Full | Everything else, including JavaScript, `static/compat83/`, Markdown in other directories, build, dependency, platform and workflow files | Platform matrix, Checks |

Missing, truncated, forced or failed comparisons also use Full. Manual CI and Release always run
Full. The Docs job checks only encoding and merge markers, not links or commands.

Automatic push CI covers only the branches in `on.push.branches` of `ci.yml`; any other branch needs
a pull request or an explicit dispatch. A push is skipped when an open pull request of the same
repository has the same branch and commit; Release and explicit Full calls never are.

## Full matrix and Gate

One static matrix in `ci.yml` has desktop checks on Linux, Windows and macOS, mobile checks for
Android and iOS, and ten Linux suites: libav, companion, cast 1/3 to 3/3, native business, shared
1/4 to 4/4. Every row starts from its own checkout and no row depends on another's output; each
Linux suite builds or restores its own verified FFmpeg libraries. The matrix has fail-fast disabled.

Gate rejects failures, cancellations, missing jobs, unexpected successes and unplanned skips. For
Full plans it also reads the Jobs API of the current run: the latest execution of every platform job
must be completed and successful, even if the aggregate says success. A partial rerun can reuse
older successful jobs, but a newer failed, cancelled or incomplete execution cannot be hidden by an
older success. Missing or duplicate jobs, malformed responses and API errors fail closed. Each Linux
suite must also report that its own test step ran.

## Test selection

`node scripts/ci_tests.mjs <tooling|frontend|shared>` runs the union of the npm entries of a group,
each file once. The four shared jobs add `--shard i/4`; the selector checks that the shards together
are exactly the whole group. `--list` prints the files instead. `scripts/ci_shared_timings.json`
affects only the distribution; a file without a measured time is placed by its name.
`sharedSeparations` keeps file pairs on different runners when one disturbs the other under load.
This is a CI mitigation: remove a pair once its product issue is fixed.

`scripts/ci_prepare_fixtures.mjs` builds the executables of a suite before the timed tests; a
missing variant fails immediately instead of being built inside a test. A test file that reports no
progress for 20 minutes (`BILIKARA_CI_QUIET_MINUTES`) is killed and reported as failed; the other
files go on.

Python application and FFI tests run through `python deprecated/run_source.py -m unittest ...` with
`BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1` on Linux, Windows and macOS.

### What CI does not run

CI starts only the test files that a group or a step of `.github/actions/*-checks` names.
`tests/ci_tests.test.mjs` fails for a file that is named nowhere, unless `localOnly` there says what the
runners lack; page tests without a suite of their own belong to `test:page-contracts`. An npm entry
that no group names is a local command: a green CI says nothing about the rest of its files.

The shared group takes `local_video_files.test.mjs` and `local_videos_browser.test.mjs` from
`test:page-contracts`. The latter serves [example replies](local-video-api.md) to Chromium and
WebKit. These tests do not exercise native pickers, codecs or a real network transfer.

Some checks stay local on purpose because they need a desktop session, sound, private source or much
time: `test:native-launcher`, `test:native-login-window`, `test:native-gstreamer-desktop`,
`test:native-shared`, `test:local-video-playback`, `test:user-sync-d1`, `test:media`, `test:media-fixtures`, `test:native-relay`,
`test:playlist-stress`, `node tests/run_cast_l2_endurance.mjs` and the [Skia painter
tests](#skia-test-builds). Android's Gradle unit tests run in Bundle, not in CI; its instrumentation
tests are only compiled there and run on a device.

## Caches

CI and Bundle restore caches on all refs. Only `main` and `build/next-ci` write them; other branches
compile missing dependencies again on each run. A save requires all preceding steps to succeed, so
that a partial Cargo target cannot be published under an immutable key. Every restored tool archive
and libav input is verified like a download. Do not add another compiler cache without evidence that
it pays for its transfer.

To let another long-lived branch write caches, find `build/next-ci` in `.github` and
`scripts/ci_cache.mjs` and add the branch at every writer condition, at the `reader` condition of
`download-cache`, in `cache-cleanup.yml` and in the managed refs of `ci_cache.mjs`. Each writer
needs a full set of caches within the repository's 10 GB limit.

**Prune build caches** deletes superseded entries only in the repositories listed in
`scripts/ci_cache.mjs`; the public repository is not one of them, so there GitHub's own eviction
applies.

Validate workflow changes with `npm run test:auxiliary`, `node scripts/ci_tests.mjs tooling` and
actionlint. Platform and extracted-package checks still need their own operating systems.

## Bundle and Release

A manual Bundle is independent of CI, builds all six packages by default and never publishes.
**target** selects All, Desktop, Mobile or one platform:

| Package | Runner |
| --- | --- |
| Windows x64 / ARM64 | `windows-latest` / `windows-11-arm` |
| macOS ARM64 / Intel | `macos-latest` / `macos-15-intel` |
| Android ARM64 | `ubuntu-latest` |
| iOS ARM64 unsigned | `xcode-27` |

The Android job also uploads `bilikara-third-party-sources.zip`, the corresponding source of the FFmpeg
libraries in all six packages. Every package names it and none carries a copy; the APK binds its SHA-256
as well. **ios_adhoc** adds a signed IPA for registered
devices, see [iOS Host](ios-host.md#optional-ad-hoc-distribution). The unsigned IPA is always built
and normally needs signing before it can be installed. Releases publish this same IPA, so it is a release
build in every Bundle, like the other packages.

Release accepts tags `vMAJOR.MINOR.PATCH` and `vMAJOR.MINOR.PATCH-preview.N`. It requires exactly
the six packages and the source kit from the same run and commit, verifies them, adds
`SHA256SUMS` and uploads them to a draft, reads the draft and the R2 mirror back and compares the bytes.
**It never publishes.** A person reads the draft under Releases and publishes it there; this starts the
workflow again, which checks the published files against `SHA256SUMS` and the mirror and only then updates
the release index that the apps ask. Before that no app offers the version.

Notes may be written before the tag exists: create a draft with the tag's name, the exact commit as its
target and the prerelease mark of a preview. The tag then fills this draft and leaves its text alone. Do
not publish it without packages: GitHub would make the tag itself, and a published release is never
rewritten.

## Construction rules

For `xtask/`, the media recipes, packaging, caches, workflows and tests that start platform tools.

- **Paths and manifest keys**: Keep native paths apart from slash-separated manifest keys. Validate
  untrusted keys before joining: reject traversal, absolute or rooted paths, drive/UNC/device
  prefixes, alternate streams, disallowed roots and excluded payloads; never clean an unsafe key
  into an accepted one. Check containment and relative links at every copy and restore. Windows
  `canonicalize()` gives `\\?\` paths that external tools may reject: keep them for validation and
  pass relative arguments under an owned cwd, as the MSVC companion does. Do not strip prefixes or
  weaken containment to repair a tool call.
- **Arguments and fixtures**: Use native path APIs and argument arrays; JSON is not shell escaping.
  Cover spaces, CJK and literal metacharacters. Windows fixtures use legal Windows names; POSIX-only
  names get their own tests. A simulated platform value on Linux is no Windows evidence.
- **Windows batch files**: `cmd.exe` quotes differently. Set `windowsVerbatimArguments` only for a
  trusted, quoted batch call in a Node test, never `shell: true`, and exercise the real file with
  Unicode, spaces and metacharacters from an unrelated cwd.
- **Filesystem identity**: Compare existing paths through `fs.realpathSync.native` or an equal
  native call: short names such as `RUNNER~1` and extended paths can name the same directory.
  Resolve a DLL path natively before `LoadLibraryExW`, which needs backslashes. Do not strip
  prefixes or lowercase strings to hide a wrong destination.
- **Text and bytes**: Keep binary payloads unchanged. Decode platform streams in their real encoding
  (`cmd /u` gives UTF-16). Normalize CRLF only at a documented text boundary, and pin LF for shell
  startup files.
- **Windows compiler**: Initialize the requested MSVC environment before the first Cargo or C build.
  Git Bash puts its GNU `link.exe` first, so exporting PATH once through `GITHUB_ENV` is not enough:
  keep `setup_msvc.ps1` and its `BASH_ENV` initializer, and check which tools are really found. No
  MinGW, no change of `/MD`, no recording fixture as proof of the linker. Windows variable names are
  case-insensitive (`Path`), POSIX names are not. Check a tool published through `GITHUB_PATH` in a
  fresh process before an expensive build.
- **Cargo and rustup**: Run build tools from the checkout or the rebuild-kit root; `--manifest-path`
  does not select the Cargo configuration or toolchain override. Shared recipe helpers use a
  subshell. Keep `--locked`, `RUSTUP_TOOLCHAIN` and the target, profile and feature distinctions.
  Find binaries through Cargo metadata or compiler artifacts, `CARGO_TARGET_DIR` included, never by
  a glob.
- **Cleanup and publication**: Validate the destination and its overlap with source and cache before
  a recursive delete. Never clean an installation, a real `runtime/`, unrelated artifacts, the
  checkout or a whole Cargo target tree. Stage in small owned directories, invalidate old completion
  markers after a failure, publish metadata last and keep a valid earlier output where the contract
  says so.
- **Archives, links and modes**: Verify a pinned download before extracting or running it, and bound
  its size. Reject missing, ambiguous, linked or unsafe executable entries. Keep relative symlinks,
  executable modes and archive roots; compare inventories, link targets, permissions and bytes after
  a round trip, not only names.
- **Dependency closure**: Inspect the real machine type, imports, delay imports and loader paths.
  Tell system libraries from declared private ones and permitted redistributables, and never collect
  a library from PATH. Packages keep one vendor tree, manifests and license, source and rebuild
  materials, and contain no user data, Python payload or private test program.
- **macOS sealing**: Keep loader paths, plist fields, relative vendor links and the order of nested
  signing. Change nothing in a bundle after its final seal. Ad-hoc signing is not notarization.
- **Processes**: Bound output and deadlines, keep nonzero exits, end owned process trees and let
  shell recipes pass on failures through pipelines. Keep `GITHUB_OUTPUT` values apart from logs.
  Reproduce a race or watcher limit; do not hide it with blanket retries or longer timeouts.
- **Caches**: Look at the real key, hit, timestamps and save result before you explain a slow run.
  The C-library cache holds only upstream libraries: a new SHA or an application, Runtime or
  companion edit must not invalidate it, and everything downstream is rebuilt after a restore.
  Verify hashes, modes, links, target and key before a restore changes its destination. Do not
  rotate keys or widen a cache to get a hit.
- **Android corresponding source**: A Release needs the six packages plus the Android libav source
  kit of the same run and commit. Publish that original ZIP beside the APK and keep its name
  (`libav-source.txt`) and SHA-256 (`build-info.json`) in checksums, metadata and the R2 readback.
- **Evidence**: Fixtures, local native runs, remote CI, extracted packages and signatures, and
  physical devices are separate evidence; none replaces another, and a pushed commit is no release
  acceptance.
- **Dependency updates**: Reinstall the Playwright browsers after updating its client, and tell
  defects of the automation client from defects of the product.

## Build source commit

When a packaging branch adds workflow-only commits or carries a source snapshot, set
`BILIKARA_SOURCE_COMMIT=<final private source SHA>` in the build job's environment before the Bundle
actions run, and also in the separate iOS Ad Hoc job. The value must be the full 40-character
lowercase commit ID. Without it the build records the checked-out `HEAD`; a source export without
Git metadata needs it. Record the private source SHA and the public checkout SHA separately, update
the declaration when the source changes and verify it in the package. A commit message does not
prove that two trees match.

The end of Settings shows the first seven characters of the source commit; the diagnostic report has
the full SHA and its origin, `declared` or `checkout`.

## Test packages

**A Bundle of a branch is built like a release**: the same build types, optimization, shrinking and defaults on all
six platforms. Whoever tests it learns what the release will do. Only what lets both stand beside each other differs:
the package name, the key and the version name of the Android APK, and the missing signature of the iOS IPA.

The input below breaks that on purpose, to look at one unconfirmed path. Never hand out such a package as a test
of the release, and never leave a switch on in one of the two only. Whether a cast is composed on the GPU is no
matter of the build: the program decides it by its system, see
[GPU compositing](cast-media-output.md#gpu-合成companion).

## Skia test builds

The manual Bundle input **cast_skia** builds the Android package with the Cargo feature `cast-skia`,
which draws the composited cast's overlay with Skia. The input works for branches only: `workflow_call` does not
declare it, so Release cannot pass it, and a build of a tag ignores it.
Every Android bundle checks that Skia's licenses are in the package exactly when the input was set.

Skia is never compiled. `xtask cast-skia` downloads the prebuilt archive of the locked
`skia-bindings`, compares it with the pins in `xtask/src/cast_skia.rs` and prints the two variables
the build needs; without them the build fails. An update of `skia-safe` changes its version, commit
and hashes there together. The painter's own tests run on Linux with software Mesa (`libegl1`,
`libgl1-mesa-dri`, FreeType and Fontconfig development files):

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  cast-skia --target x86_64-unknown-linux-gnu --out .tmp/skia > .tmp/skia.env
env $(cat .tmp/skia.env) cargo test --manifest-path rust-runtime/Cargo.toml \
  --locked --features cast-skia --lib overlay::skia
```

They say nothing about a phone's driver. On a device or emulator, `HostCastCompositorTest` contains
two tests that skip themselves without the feature.

## Toolchain and Tauri versions

`rust-toolchain.toml` pins the compiler of CI and release builds, `src-tauri/Cargo.toml` and
`package.json` pin `tauri` and `@tauri-apps/cli` to one exact version. The `rust-version` of a crate
is only its minimum: raise it when the code or a needed dependency requires it, not to match the
pinned compiler. The five `Cargo.lock` files and `package-lock.json` are release inputs. Repair a
failed `--locked` build or `npm ci` with a deliberate dependency update, never by resolving another
graph.

- Stable Rust only: no nightly, beta, unstable features or unreviewed Git revisions. Tauri v2 only:
  no v1 plugins or allowlist and no v3 prereleases. Tauri's internal crates have their own release
  cadence; do not force them to the patch number of `tauri`.
- A newer release alone is no reason to update, and no automation opens pull requests for it. Raise
  a version for a security advisory (at once), a relevant bug, a needed feature, a broken platform
  build, a dependency review every two to three months or a larger release.
- Use a dedicated commit with toolchain, manifests and all affected lockfiles together, and check
  the resolved Tauri graph. Some tests name the Tauri version. Run Full CI and a Bundle of all six
  packages on that commit.
- To go back, revert the change as a whole and run the affected builds again. Never move a release
  tag; withdraw or replace the broken release. If an advisory affects the old version, choose
  another fixed one instead.
