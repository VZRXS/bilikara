# CI and Bundle

CI checks source behavior; Bundle constructs and verifies install packages.
Release calls Full CI before Bundle and retains the six-target artifact and
publication integrity gates. The six distributable targets are Windows x64,
Windows ARM64, macOS ARM64, macOS Intel, Android ARM64 and iOS ARM64 unsigned.
The original unsigned IPA is a direct GitHub Release asset and is included in
the R2 mirror, metadata and checksums; it normally needs signing before device
installation. A manual Bundle is independent of CI, defaults to all six targets
and never publishes a release. Optional iOS Ad Hoc signing adds a package;
the unsigned IPA remains available regardless.

CI runs only in the public `VZRXS/bilikara` repository. Private development in
`VZRXS/bilikara-next` uses local checks; keep its CI workflow disabled. Both
Plan and Gate are also rejected by
job conditions before runner allocation, and all other CI jobs depend on Plan.
This also applies to manual and reusable CI calls in the private repository.
Public CI, Bundle and Release validation retain their existing gates.

For an authorized private-source export, compare the actual product tree with
the public temporary validation branch, preserving unrelated work and explicit
workflow-only differences. Some public snapshots carry `ci-bundle.yml` as a
dispatch wrapper; it is not required in private and must not be copied back as
product source. Inspect the actual push filters before relying on automatic CI;
a temporary branch outside them requires an explicit Full CI/Bundle dispatch.
Commit grouping, authorized amend and exact `--force-with-lease` rules live in
[AGENTS.md](../AGENTS.md#62-commit-organization-and-repository-flow).

Automatic CI requires a complete pull-request or push comparison. Plain Markdown
documentation uses the docs job. Top-level shared CSS and the existing Host,
Remote, controller and audience HTML use the Linux frontend job and auxiliary
contracts. This lane exercises Chromium/WebKit and the actual native Linux Host,
without scheduling the Full CI platform matrix. Full CI uses one static matrix with five base
platforms and independent Linux suites. Linux (`ubuntu-latest`), Windows (`windows-latest`) and macOS
(`macos-latest`) invoke desktop checks; Android (`ubuntu-latest`) and iOS
(`xcode-27`) invoke mobile checks. JavaScript, generated
compatibility assets, platform/build/dependency/security paths and unknown changes
use Full CI. Missing, truncated or failed comparisons also use Full. Docs-only
and eligible Frontend-only plans skip the entire platform matrix. Manual CI has
no scope selector and always runs Full, as do explicit Full and Release calls.

The preflight emits an explicit job plan. CI Gate rejects failures, cancellations,
missing jobs, unexpected successes and unplanned skips. It validates the complete
platform and suite matrix in the workflow and checks its aggregate result. Full
plans additionally read paginated Jobs API results for the current run using
the existing `actions: read` permission. Each platform's latest execution must
be completed and successful, even if the aggregate reports success. All attempts
are read so partial reruns can reuse older successful jobs that were not rerun;
newer failed, cancelled, skipped or incomplete executions cannot be masked by
older successes. Duplicate latest executions, missing jobs, malformed responses
and API failures fail closed. Exact job names share the running Gate's
workflow-call prefix, preventing unrelated jobs from satisfying the check.
Lightweight plans keep their explicit expected skips without a Jobs API call.
Branch/PR deduplication
requires an open PR for the same repository, branch and commit; release and
explicit Full calls bypass this optimization.
Explicit Full calls have separate concurrency groups so they cannot cancel a
caller's parallel package construction. Automatic branch/PR checks still cancel
stale automatic runs.

The four Linux shared jobs call `node scripts/ci_tests.mjs shared --shard i/4`.
The selector expands import-only npm aggregates to their leaf files, removes
overlap, and checks the sorted union of the four assignments against the
entire selection, including multiplicity. Each shard runs one Node test runner
with two file workers and both installed Playwright engines. To reproduce the
partition, list the unsharded group with `node scripts/ci_tests.mjs shared --list`
and repeat with `--shard 1/4` through `--shard 4/4`. Stdout contains one file
per line. Stderr reports the count and estimated wall time at concurrency two.
Frontend and tooling retain their existing unsharded execution.

The table was backfilled from CI-13 (two hosted runs of the split shards): 143
of the 145 files are measured. The two Android WebView compatibility files only
run behind environment gates, so they keep the 8.64-second estimate. Files
that failed in one run use the other run; a file that failed in both keeps its
previous value. Fast contract files are floored to 0.1 seconds because zero
weights are rejected. To refresh the table, save the four shared jobs' spec
logs and use `--list --shard i/4` at the run's commit to identify each job's files.
Match top-level case names in each log to their leaf source files, sum passing
top-level durations per file, and convert milliseconds to seconds. Count suites
once, excluding their nested case durations. For each fully measured file, set
its value in `measuredSeconds` in `scripts/ci_shared_timings.json` and remove
it from `estimatedFiles`. Keep ambiguous or incomplete measurements estimated
until a comparable per-file run supplies the missing duration. Rerun all four
list commands and the shared CLI union contract, then compare the new predicted
loads with observed shared-test step times in the next run.

Dropped files no longer contribute to load. A new path absent
from the table goes to SHA-256(path)'s first big-endian uint32 modulo N.
Longest-processing-time-first then assigns known files to the least loaded
shard, with path order breaking duration ties. Durations affect assignment only.

`sharedSeparations` in `scripts/ci_tests.mjs` lists file pairs that must run on
different shard runners. Both placement steps skip a shard that already holds
the other file of a pair. If no shard remains, or the table names a file outside
the shared group, the selector fails instead of ignoring the pair, and every
result is checked again before use. The table currently keeps
`ear_monitor_browser.test.mjs` (W1) apart from `ios_playback_browser.test.mjs`
and `ios_output_ui_browser.test.mjs`: under W1's sustained load the WebKit iOS
playback tail misses its deadline. This separation is only a CI mitigation. The
underlying product behavior is tracked separately, and assertions, thresholds
and the per-runner concurrency of two are unchanged. Remove a pair once its
product issue is fixed.

Each Linux libav, companion, shared and business job prepares its Runtime
executables with `scripts/ci_prepare_fixtures.mjs`, using the same locked host
target, features and test profile as the fixture helpers. The selected files
determine the extra shared fixtures if weights change.

| Job (assignment with the CI-13 timings) | Prepared Runtime targets |
| --- | --- |
| Linux libav | The default-feature Runtime lib test binary |
| Linux companion | The `native-host` Runtime lib test binary and `native_host_alpha` |
| All four shared jobs | `native_host_alpha` and `bilikara-desktop-host` with `native-host` |
| Shared with `portable_loudness.test.mjs` (1/4) | Also `portable_loudness_alpha` and the lib test binary, both with `native-host,portable-loudness` (Symphonia) |
| Shared with `app_update_startup_browser.test.mjs` (2/4) | Also `update_preferences_fixture` with `native-host` |
| Linux native business | Both ordinary Host targets, portable alpha, `native_host_http` and `validate_announcements` with their Host features, plus default-feature `bilikara-catalog-refresh`, `native_images`, `native_desktop_login`, `native_playlist_stress` and `libav_metadata` |

Preparation pins each Cargo-reported executable beside the original so later
feature switches cannot replace it. Timed fixture hooks resolve the exact
argument list in the job manifest without invoking Cargo or taking the build
lock. A missing variant fails immediately. The business job separately builds
both release FFI libraries before Python tests. Retained application/FFI tests
run through `python deprecated/run_source.py -m unittest ...`, preserving
`BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1`. The
runner exposes `deprecated/bilikara/` only within that Source process tree;
independent Python build/IPA/publication tools retain their ordinary entries.

The update-preferences browser fixture compiles the shell's actual file adapter
as a test-only Runtime example, reusing the prepared Host graph without building
unrelated Linux windowing dependencies. Browser teardown stops polling before
retiring its Host and isolated data.

Native desktop dev builds and Node's explicit `host-tuple` builds share one
native target directory; Bundle also passes that target to the Tauri CLI so
artifact discovery uses the same directory. The retained Python FFI release
builds keep their original implicit output paths. Bundle's timestamp regression reuses the
release/native-host test profile prepared by `libav-finish`; Cargo still selects
the current artifact. Release, debug, target and feature distinctions remain
under Cargo's validation.

### Linux runner inputs

The former single Linux job ran tooling and compiled the native graphs before
the media and business tests. Full CI now starts each row from a separate
checkout. Each desktop Linux runner creates `.tmp/`, installs Node 24 and the
locked npm dependencies, Python and `requirements-packaging.txt`, the pinned
Rust toolchain and the apt packages in `desktop-checks` (including GStreamer
and WebKit development files, a C++ compiler and FFmpeg). Tests serve the
tracked `static/` tree, including `static/compat83/`, and use checked-in test
media and cast samples. No row needs another job's `npm run build` output.
Shared tests that compile Android Java fixtures or exercise Remote asset sync
also use the JDK and PowerShell supplied by the Ubuntu runner image.

Every non-core row restores or builds its own verified FFmpeg C prefix, builds
the production and test companion libraries from this checkout, checks both
files and exports their absolute paths as `BILIKARA_TEST_LIBAV_COMPANION` and
`BILIKARA_TEST_CAST_COMPANION`. Cargo creates the selected target directories.
The C cache key includes the prefix path. A cold miss uses verified signed
source to build the libraries at the selected prefix.

| Linux job | Input formerly available from earlier steps | Preparation on this runner |
| --- | --- | --- |
| core | Scratch space for construction, native Cargo graphs for import and smoke | Creates the workspace scratch directory before tooling. Builds xtask and the core, Runtime and shell graphs before their checks. Import fixtures select the current Host from Cargo. |
| libav | Verified C prefix, product companion, xtask and default-feature Runtime test executable | Builds the companions and pins the default-feature lib test executable before the real-library tests. Tests compile their probe and operate on isolated copies of the prefix. |
| companion / W2 | Both companion libraries, native-host lib test executable, alpha Host, FFmpeg and browser engines | Pins the native-host lib test and `native_host_alpha` before the hooks. Installs Chromium and WebKit with their system dependencies. W2 generates its media fixtures with FFmpeg. |
| cast 1/2 and 2/2 | Test companion, native-host lib test executable and ignored-case list | Each runner builds the native-host test executable via Cargo, compares Cargo's ignored list and the sorted union of both shards to the tracked manifest, then runs its exact subset with one thread and checks the passing count. |
| native business | Release FFI libraries, Host and integration fixtures, browser engines and per-test data | Builds both release cdylibs at the implicit paths used by Python and enables the required Rust/strict-equivalence flags. Prepares the business fixture manifest listed above and installs both browsers. Each test owns its data directory. |
| shared 1/4 through 4/4 | Workspace scratch directory, Host binaries, browser engines, generated evidence and media fixtures | Each runner installs both browsers and pins the variants required by its actual file list. The tests create their own temporary directories and evidence as needed. The runner supplies the remote-sync requirement and runner-local playback/presentation evidence paths. |

Windows and macOS keep their native business and Python groups locally.

The matrix has fail-fast disabled. A failed W2 still fails Gate while other
runners finish. Every new suite exposes successful test-step outcomes. A
separate workflow step checks the suite name and executed shard. Gate checks the latest exact job
name, terminal success and successful receipt step through the paginated Jobs API.
Each runner rebuilds its same-checkout fixtures from read-only Rust dependency
and verified upstream C caches. Budget about five minutes for a warm Host
build, one for C restore/companion and three to five for cast's test binary.
A cold C miss adds about five minutes per consumer. This avoids transferring
executable trees, ABI-specific libraries and absolute-prefix metadata.

CI and Bundle restore exact download caches on all refs. Upstream, only `main`
writes caches. The other allowed writer, `build/next-ci`, exists only in the
repository used to run CI on our behalf. Branches such as `dev` and `work/*`
read caches from `main`. When `main` lags behind a branch, its runners compile
the missing dependencies again on each run.
Cache saves require all preceding steps to succeed. Rust and dependency
download post-job saves skip failed jobs, so an early tooling failure cannot
publish a partial Cargo target under an immutable key.

To let another long-lived branch write caches, run
`rg -n 'build/next-ci' .github scripts/ci_cache.mjs` from the repository root.
Add its full ref (for example, `refs/heads/dev`) to each matching writer
`if:` or `save-if:` condition. In `.github/actions/download-cache/action.yml`,
also exclude that ref from the `reader` condition. Add the short branch name to
`on.workflow_run.branches` in `.github/workflows/cache-cleanup.yml` and the
full ref to the managed refs in `scripts/ci_cache.mjs`. Budget for a full set
of branch-scoped caches per additional writer. All writers share the
repository's 10 GB cache limit.

Desktop Test retains Cargo dependencies and
rebuilds workspace crates. Mobile and package Rust caches retain Cargo downloads
only. Windows Bundle creates neither Rust nor libav caches. Gradle is read-only.
Cache keys still include SDK, ABI, toolchain and lockfile identities. Every
restored XcodeGen archive and libav input receives its ordinary verification.

The default branch's Prune build caches workflow runs after CI, Bundle or their
Release caller finishes on a writer branch. Only `VZRXS/bilikara-next` and `kevinx96/bilikara-next` enable deletion.
Other repositories, including `kevinx96/bilikara`, log the reason and skip the
write-enabled job. Only this maintenance job receives
Actions write permission. It snapshots all pages, keeps the newest creation per
owned family, cache version and visible branch scope, and deletes stale IDs.
The version encodes the cached paths and compression, so two live entries that
share a key but differ in version are both kept; only the budget below can
remove one of them. A deletion returning HTTP 404 counts as already gone;
other deletion errors fail the job. It drops older
disposable families by last access above 9 GB, reserving the macOS test graph
and Linux C libraries. Unrelated caches count toward the budget. The job logs
estimated remaining bytes and warns if protected/unmanaged entries alone exceed
it. Deploy the collector on the default branch for workflow-run delivery.

Sizing estimates per active writer branch (compressed, decimal GB) are Linux
Rust 1.0–1.5, macOS 0.8–1.3, Windows 0.5–1.0, frontend 0.2–0.5, mobile/Bundle
Cargo downloads 0.2–0.5 combined, verified libav/source 0.1–0.4, apt/npm/pip
and tools 0.2–0.6. Windows Bundle compiled cache is zero. Compare the actual
cache inventory after both branches run. Independent branch scopes, concurrent
saves and caches from other workflows can temporarily exceed the target.

Desktop/Linux checks, the frontend job and Android checks and bundles share
the Ubuntu package installer. It refreshes apt indexes before each of up to
three attempts, with 10 and 20 second backoffs. Refreshing indexes and
downloading packages share a five-minute limit. Installing the downloaded
packages has its own five-minute limit and requires no downloads. On attempts
two and three, `dpkg --configure -a` resumes interrupted configuration after
the index refresh. If dpkg returns an error, apt repairs dependencies with
`--fix-broken --no-remove` before downloading the requested packages. Apt uses
five acquisition retries and 60-second HTTP/HTTPS timeouts.
The official Actions cache stores only downloaded `.deb` archives, keyed by
runner OS, architecture, image version and package-list hash. Apt reuses valid
archives and downloads missing versions. The final failure fails the job.

iOS puts `--standalone-icon-behavior all` in the generated Xcode project's
`ASSETCATALOG_OTHER_FLAGS` before building, retaining
both primary icon PNG scales alongside `Assets.car` for
exact pixel verification without changing the sealed app. Before the direct iOS
Cargo check, the pinned Tauri CLI initializes the project and aligns manifest
features with the iOS configuration. Desktop Cargo checks retain their existing
manifest and features.

Actions summaries record selected jobs/targets, removed duplicate selections,
cache restore outcomes, completed step timings and native test Cargo freshness.
Post-job logs remain authoritative for cache save results and transfer overhead.
Compare matching targets, profiles, inputs and cache states before attributing
wall-clock changes to an optimization. No additional compiler cache is enabled
without evidence that its transfer/setup cost benefits the remaining workload.

Validate workflow changes with `npm run test:auxiliary`,
`node scripts/ci_tests.mjs tooling` and actionlint. Platform and extracted-package
checks still require their actual operating systems and native prerequisites.

## Build source commit

When a packaging branch adds workflow-only commits or carries a source snapshot,
set `BILIKARA_SOURCE_COMMIT=<final private source SHA>` in the build job's environment
before invoking the Bundle actions. For the separate iOS Ad Hoc lane, set it in
that job too. The value must be the full 40-character lowercase hexadecimal
commit ID. With the variable unset, the build records the checked-out `HEAD`.
A source export without Git metadata requires the explicit declaration. In a
private-to-public snapshot, record the final private source SHA and the public
checkout/Actions SHA separately; update the declaration after source changes
and verify it in the packaged output. A commit message alone does not prove
that the two business trees match.

On the Host, the version in the Settings footer shows the first seven characters
of the source commit. In Settings under Diagnostics, **Copy .md** includes the
full SHA and its origin alongside the version. The desktop diagnostic ZIP also
records `source_commit` and `source_commit_origin` in `environment.json`. The
origin is `declared` for an explicit SHA and `checkout` for `HEAD`. Branch APK
names use seven characters, and branch desktop archive names use twelve. For an
offline distribution rehearsal of a wrapping branch, pass its declared SHA as
`sourceCommit` in the rehearsal JSON while keeping `sha` as the Actions run SHA.

## GPU cast test builds

The manual Bundle input **cast_gpu** compiles `BILIKARA_CAST_GPU_DEFAULT=on` into
the packages, so a phone or a Mac application started from Finder tries the
unconfirmed GPU cast path without an environment variable. It is off by default
and works for branches only. `workflow_call` does not declare the input, so
Release cannot pass it, and a build of a tag ignores it. Use such packages for
device tests, never for distribution. `BILIKARA_CAST_GPU=off` still turns the
path off at run time. See
[GPU compositing](purek-media-output.md#gpu-合成companion默认关闭).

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

## Full run budget

Full CI can use 15 simultaneous runners: five base platforms, one Linux libav,
one companion, two cast, one native business, four shared, and Checks. Plan
and Gate run outside that peak. Frontend and Docs have separate Fast plans.
With warm dependency caches, budget about 13–15 minutes per shared job
(roughly 8–12 minutes of tests plus fixture preparation), 8–13 minutes for cast
and companion, about 19 minutes for Linux business including both release FFI
builds, and about 20 minutes for the Windows platform job. Windows and business
form the critical path, so the full workflow takes about 20 minutes including
startup, compared with 107 minutes in the former serial run; a run with cold
Rust caches takes about 26 minutes. Hosted runner variance, a cold release
dependency graph or queue delays can increase this. Refresh these figures from
per-step timings when the job layout changes.
