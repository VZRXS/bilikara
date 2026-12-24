# CI and Bundle

CI checks source behavior; Bundle builds and verifies install packages. A `v*`
tag starts Release, which calls Full CI, then Bundle, then publishes.

CI runs only in the public `VZRXS/bilikara` repository: Plan and Gate are
rejected by job conditions elsewhere, before a runner is allocated, and all
other CI jobs depend on Plan. This also applies to manual and reusable CI calls.
Private development in `VZRXS/bilikara-next` uses local checks; keep its CI
workflow disabled. Exporting private source, the public-only `ci-bundle.yml`
wrapper, commit grouping and `--force-with-lease` are covered in
[AGENTS.md](../AGENTS.md#62-commit-organization-and-repository-flow).

## Plans

Plan compares the complete change list of the pull request or push:

| Plan | Changed files | Jobs |
| --- | --- | --- |
| Docs | Only `docs/**/*.md`, `README*.md`, `AGENTS.md` or `LICENSE` | Docs |
| Frontend | The above, plus top-level `static/*.css` or `index.html`, `remote.html`, `presentation.html`, `controller.html` | Frontend, Checks |
| Full | Everything else, including JavaScript, `static/compat83/`, Markdown in other directories, build, dependency, platform and workflow files | Platform matrix, Checks |

Missing, truncated, forced or failed comparisons also use Full. Manual CI has no
scope selector and always runs Full, as do Release and other explicit Full calls.
The Frontend job tests Chromium, WebKit and the actual native Linux Host.

Automatic push CI covers only the branches in `on.push.branches` of
`.github/workflows/ci.yml`; any other branch needs a pull request or an explicit
dispatch. A push is skipped when an open pull request of the same repository has
the same branch and commit; Release and explicit Full calls are never skipped.
Automatic branch and pull-request checks cancel their stale predecessors. A
reusable Full call has its own concurrency group, so it cannot cancel a caller's
parallel package build.

## Full matrix

One static matrix in `ci.yml` has five base platforms and nine Linux suites:

- desktop checks: Linux (`ubuntu-latest`), Windows (`windows-latest`), macOS
  (`macos-latest`);
- mobile checks: Android (`ubuntu-latest`), iOS (`xcode-27`);
- Linux suites: libav, companion, cast 1/2 and 2/2, native business,
  shared 1/4 to 4/4.

With Checks, a Full run uses up to 15 runners at once. Plan and Gate run outside
that peak. Job limits are 120 minutes for the Linux base platform, 90 for the
other matrix rows, 60 for Frontend and 10 for Checks. Runs without warm Rust or
C caches take clearly longer; the step timings are in the Actions summaries.

## Gate

Plan emits an explicit job plan. Gate rejects failures, cancellations, missing
jobs, unexpected successes and unplanned skips. It checks the complete matrix in
the workflow file and its aggregate result. For Full plans it also reads the
paginated Jobs API of the current run (`actions: read`): the latest execution of
every platform job must be completed and successful, even if the aggregate says
success. All attempts are read, so a partial rerun can reuse older successful
jobs, but a newer failed, cancelled, skipped or incomplete execution cannot be
hidden by an older success. Duplicate latest executions, missing jobs, malformed
responses and API errors fail closed. Job names must carry the running Gate's
`workflow_call` prefix, so that unrelated jobs cannot satisfy the check. Docs and
Frontend plans expect their skips and make no Jobs API call.

The matrix has fail-fast disabled: a failed row still fails Gate while the other
runners finish. A separate workflow step compares the executed suite and shard
with the matrix row, and Gate requires that step to have succeeded.

## Shared browser shards

The four Linux shared jobs call `node scripts/ci_tests.mjs shared --shard i/4`.
The selector expands import-only npm aggregates to their files, removes overlap
and checks that the four assignments together are exactly the whole selection.
Each shard runs one Node test runner with two file workers and both Playwright
engines. Frontend and tooling run unsharded.

`node scripts/ci_tests.mjs shared --list` prints the whole group, one file per
line; add `--shard 1/4` to `--shard 4/4` for the parts. Stderr reports the count
and the estimated time at concurrency two.

Durations in `scripts/ci_shared_timings.json` affect assignment only. Files in
`estimatedFiles` use `estimatedSeconds`. A file absent from the table goes to
SHA-256(path)'s first big-endian uint32 modulo N. The measured files are then
placed longest first on the least loaded shard, with path order breaking ties.
Entries of dropped files do not count.

To refresh the table, save the spec logs of the four shared jobs and use
`--list --shard i/4` at the run's commit to identify each job's files. Match the
top-level case names to their files, sum the passing top-level durations per file
(suites once, without their nested cases) and convert to seconds. Put fully
measured files in `measuredSeconds` and remove them from `estimatedFiles`; leave
incomplete measurements estimated. Values must be above zero; use at least 0.1.
Then rerun the four list commands and `node --test tests/ci_tests.test.mjs`.

`sharedSeparations` in `scripts/ci_tests.mjs` lists file pairs that must run on
different runners. If no shard is possible, or a pair names a file outside the
group, the selector fails. It keeps `ear_monitor_browser.test.mjs` apart from
`ios_playback_browser.test.mjs` and `ios_output_ui_browser.test.mjs`, because the
WebKit iOS playback tail misses its deadline under that sustained load. This is
only a CI mitigation: assertions, thresholds and concurrency are unchanged.
Remove a pair once its product issue is fixed.

A test file that reports no progress for 20 minutes
(`BILIKARA_CI_QUIET_MINUTES`) is killed and reported as failed; the other files
go on.

## Linux runner inputs

Every matrix row starts from its own checkout; no row needs another job's output.
Each desktop Linux runner creates `.tmp/` and installs Node 24, the locked npm
dependencies, Python, `requirements-packaging.txt`, the pinned Rust toolchain and
the apt packages named in `desktop-checks` (GStreamer and WebKit development
files, a C++ compiler, FFmpeg). Tests serve the tracked `static/` tree, including
`static/compat83/`, and use checked-in media and cast samples. The JDK and
PowerShell for some shared tests come from the Ubuntu runner image.

Every row except the Linux base platform restores or builds its own verified
FFmpeg C prefix, builds the production and test companion libraries from this
checkout and exports their absolute paths as `BILIKARA_TEST_LIBAV_COMPANION` and
`BILIKARA_TEST_CAST_COMPANION`. The C cache key includes the prefix path; a miss
builds from verified signed source. This avoids transferring executable trees,
ABI-specific libraries and absolute-prefix metadata between jobs.

| Linux job | Preparation on this runner |
| --- | --- |
| Base platform | Builds xtask and the core, Runtime and shell graphs before their checks. Import and smoke fixtures select the current Host from Cargo. |
| libav | Pins the default-feature Runtime lib test binary before the real-library tests, which compile their probe and work on isolated copies of the prefix. |
| companion | Pins the `native-host` lib test binary and `native_host_alpha`, installs Chromium and WebKit. The ear transcode tests generate their media with FFmpeg. |
| cast | Builds the `native-host` test binary, compares Cargo's ignored cases and the union of both shards with `cast-session-companion-tests.txt`, runs its exact part with one thread and checks the passing count. |
| native business | Pins both ordinary Host targets, the portable alpha, `native_host_http` and `validate_announcements`, plus default-feature `bilikara-catalog-refresh`, `native_images`, `native_desktop_login`, `native_playlist_stress` and `libav_metadata`. Builds both release FFI libraries at the implicit paths used by Python and installs both browsers. |
| shared | Pins `native_host_alpha` and `bilikara-desktop-host` with `native-host`. The shard with `portable_loudness.test.mjs` adds `portable_loudness_alpha` and the lib test binary with `native-host,portable-loudness`; the shard with `app_update_startup_browser.test.mjs` adds `update_preferences_fixture`. Installs both browsers. |

`scripts/ci_prepare_fixtures.mjs` prepares these executables (except cast) with
the same locked host target, features and test profile as the fixture helpers. It
pins each Cargo-reported executable beside the original, so that a later feature
switch cannot replace it. Timed test hooks then resolve the exact argument list
in the job manifest without calling Cargo; a missing variant fails immediately.

Retained application and FFI tests run through
`python deprecated/run_source.py -m unittest ...` with
`BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1`, on Linux
in native business and on Windows and macOS in their own platform job.

Native desktop builds, Node's explicit `host-tuple` builds and the Bundle's Tauri
build share one native target directory. The Python FFI release builds keep their
implicit output paths.

## Caches

CI and Bundle restore exact download caches on all refs. Only `main` and
`build/next-ci` write caches; other branches read what `main` wrote and compile
missing dependencies again on each run. Cache saves require all preceding steps
to succeed, so an early failure cannot publish a partial Cargo target under an
immutable key.

Desktop checks and Frontend cache Cargo dependencies and rebuild workspace
crates. Mobile and package Rust caches hold Cargo downloads only. Windows Bundle
saves neither Rust nor libav caches. Gradle is read-only. Keys include SDK, ABI,
toolchain and lockfile identities. Every restored XcodeGen archive and libav
input is verified like a download.

To let another long-lived branch write caches, run
`rg -n 'build/next-ci' .github scripts/ci_cache.mjs`. Add its full ref (for
example `refs/heads/dev`) to each writer `if:` or `save-if:` condition, exclude it
from the `reader` condition in `.github/actions/download-cache/action.yml`, add
the short name to `on.workflow_run.branches` in
`.github/workflows/cache-cleanup.yml` and the full ref to the managed refs in
`scripts/ci_cache.mjs`. Each writer needs a full set of branch-scoped caches
within the repository's 10 GB limit.

**Prune build caches** runs from the default branch after CI, Bundle or Release
finishes on a writer branch. It deletes only in the repositories listed in
`scripts/ci_cache.mjs`; elsewhere, including the public repository, it logs the
reason and stops. Only its prune job has Actions write permission. It snapshots
all pages, keeps the newest entry per owned family, cache version and branch
scope and deletes stale IDs. The version encodes the cached paths and
compression, so entries that differ only in version are both kept. Above 9 GB it
drops the least recently used families, sparing the macOS test graph and the
Linux C libraries. Unrelated caches count toward the budget; the job warns if
protected or unmanaged entries alone exceed it. HTTP 404 on deletion counts as
gone; other errors fail the job.

The Ubuntu package installer is shared by the desktop, Frontend and Android jobs.
It makes up to three attempts, 10 and 20 seconds apart. Refreshing the indexes
and downloading share a five-minute limit; installing the downloaded packages has
its own five minutes and needs no network. Attempts two and three first resume an
interrupted `dpkg` configuration and repair dependencies with
`--fix-broken --no-remove`. The cache holds only `.deb` archives, keyed by OS,
architecture, image version and package list.

Actions summaries record the plan, targets, removed duplicate selections, cache
restore results, the longest steps and native test Cargo freshness. Post-job logs
are authoritative for cache saves. Compare matching targets, profiles, inputs and
cache states before attributing a time difference to an optimization. Do not add
another compiler cache without evidence that it pays for its transfer.

Validate workflow changes with `npm run test:auxiliary`,
`node scripts/ci_tests.mjs tooling` and actionlint. Platform and extracted-package
checks still need their own operating systems.

## Bundle and Release

A manual Bundle is independent of CI, builds all six packages by default and
never publishes. **target** selects All, Desktop, Mobile or one platform:

| Package | Runner |
| --- | --- |
| Windows x64 / ARM64 | `windows-latest` / `windows-11-arm` |
| macOS ARM64 / Intel | `macos-latest` / `macos-15-intel` |
| Android ARM64 | `ubuntu-latest` |
| iOS ARM64 unsigned | `xcode-27` |

The Android job also uploads the libav source kit (`bilikara-android-libav-…-source-kit.zip`),
the corresponding source of the libraries in the APK. The APK binds it by file
name and SHA-256.

**ios_adhoc** adds an Ad Hoc IPA for registered devices. It needs a target that
includes iOS, a branch of `VZRXS/bilikara` or `VZRXS/bilikara-next` and the
secrets `IOS_CERTIFICATE`, `IOS_CERTIFICATE_PASSWORD` and `IOS_MOBILE_PROVISION`;
missing ones fail before any build starts. The unsigned IPA is always built. It
normally needs signing before it can be installed on a device.

Release accepts tags `vMAJOR.MINOR.PATCH` and `vMAJOR.MINOR.PATCH-preview.N`. It
requires exactly the six packages and the Android source kit from the same run and
commit, verifies them, adds `SHA256SUMS` and uploads them to a draft. It reads the
draft and the R2 mirror back and compares the bytes before the release is
published; the mirrored metadata is checked the same way. The unsigned IPA and
the source kit are ordinary release assets, mirrored like the packages. A
published release is never rewritten.

iOS puts `--standalone-icon-behavior all` in the generated Xcode project's
`ASSETCATALOG_OTHER_FLAGS`, which keeps both primary icon PNG scales beside
`Assets.car` for exact pixel verification without changing the sealed app. Before
the direct iOS Cargo check, the pinned Tauri CLI initializes the project and
aligns the manifest features with the iOS configuration.

## Build source commit

When a packaging branch adds workflow-only commits or carries a source snapshot,
set `BILIKARA_SOURCE_COMMIT=<final private source SHA>` in the build job's
environment before the Bundle actions run, and also in the separate iOS Ad Hoc
job. The value must be the full 40-character lowercase hexadecimal commit ID.
Without the variable the build records the checked-out `HEAD`; a source export
without Git metadata needs the explicit declaration. For a private-to-public
snapshot, record the private source SHA and the public checkout SHA separately,
update the declaration when the source changes and verify it in the packaged
output. A commit message alone does not prove that the two trees match.

On the Host, the version at the end of Settings shows the first seven characters
of the source commit. **Settings → Advanced Settings → Diagnostics → Copy report**
includes the full SHA and its origin; `system.json` in the diagnostic package has
them as `source_commit` and `source_commit_origin`. The origin is `declared` for
an explicit SHA and `checkout` for `HEAD`. Names of APKs built from
a branch use seven characters, those of desktop archives twelve. For an offline
distribution rehearsal of a wrapping branch, pass its declared SHA as
`sourceCommit` in the rehearsal JSON and keep `sha` as the Actions run SHA.

## GPU cast test builds

The manual Bundle input **cast_gpu** compiles `BILIKARA_CAST_GPU_DEFAULT=on` into
the packages, so a phone or a Mac application started from Finder tries the
unconfirmed GPU cast path without an environment variable. It is off by default
and works for branches only. `workflow_call` does not declare the input, so
Release cannot pass it, and a build of a tag ignores it. Use such packages for
device tests, never for distribution. `BILIKARA_CAST_GPU=off` still turns the
path off at run time. See
[GPU compositing](cast-media-output.md#gpu-合成companion默认关闭).

## Skia test builds

The manual Bundle input **cast_skia** builds the Android package with the Cargo
feature `cast-skia`, which draws the composited cast's overlay with Skia. It adds
about 5 MB to the installed package. Like **cast_gpu** it is off by default, works
for branches only and cannot be passed by Release. Every Android bundle checks that
Skia's licenses are in the package exactly when the input was set.

Skia is never compiled. `cargo run --manifest-path xtask/Cargo.toml -- cast-skia
--target <triple> --out <directory>` downloads the prebuilt archive of the locked
`skia-bindings`, compares its size and SHA-256 with the pins in
`xtask/src/cast_skia.rs`, and prints the two variables the build needs. Without
them, or when no archive fits the enabled features, the build fails. An update of
`skia-safe` changes its version, commit and hashes there together.

The painter's own tests run on Linux with software Mesa (`libegl1`,
`libgl1-mesa-dri`, FreeType and Fontconfig development files) and need no GPU:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  cast-skia --target x86_64-unknown-linux-gnu --out .tmp/skia > .tmp/skia.env
env $(cat .tmp/skia.env) cargo test --manifest-path rust-runtime/Cargo.toml \
  --locked --features cast-skia --lib overlay::skia
```

They compare Skia with the pixel renderer and the blur with its definition. CI does
not run them, and they say nothing about a phone's driver. On a device or emulator,
`HostCastCompositorTest` contains two tests that skip themselves without the feature.
