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

Automatic CI requires a complete pull-request or push comparison. Plain Markdown
documentation uses the docs job. Top-level shared CSS and the existing Host,
Remote, controller and audience HTML use the Linux frontend job and auxiliary
contracts. This lane exercises Chromium/WebKit and the actual native Linux Host,
without scheduling the Full CI platform matrix. Full CI uses one five-platform
matrix: Linux (`ubuntu-latest`), Windows (`windows-latest`) and macOS
(`macos-latest`) invoke desktop checks; Android (`ubuntu-latest`) and iOS
(`xcode-27`) invoke mobile checks. JavaScript, generated
compatibility assets, platform/build/dependency/security paths and unknown changes
use Full CI. Missing, truncated or failed comparisons also use Full. Docs-only
and eligible Frontend-only plans skip the entire platform matrix. Manual CI has
no scope selector and always runs Full, as do explicit Full and Release calls.

The preflight emits an explicit job plan. CI Gate rejects failures, cancellations,
missing jobs, unexpected successes and unplanned skips. It validates the actual
five-platform matrix definition and retains the aggregate result check. Full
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

Shared Node suites retain their ordinary npm entry points. CI uses
`node scripts/ci_tests.mjs shared` to select their union, retaining test-worker
isolation while removing repeated source and browser tests. Use `--list` to
inspect selections without running them. The frontend and tooling groups follow
the same rules. Linux native-host Cargo tests belong to Desktop/Linux; iOS keeps
its Apple SDK and native-host checks.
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

Desktop/Linux runs `npm run test:ear-companion` after exporting the rebuilt
`BILIKARA_TEST_LIBAV_COMPANION`. This required gate generates private FLAC
fixtures, sets `BILIKARA_TEST_EAR_FIXTURES`, and executes the two H1 audio ABI
tests, H2's transcode/read/eviction and cancellation/Host-HTTP tests, and the
media-routing and remux cancellation-isolation tests individually with `--exact --ignored`.
Every selection must report exactly one passing test; missing inputs, invalid
companions and renamed or skipped cases fail the job. It reuses the native-host
test artifact selected by Cargo, without rebuilding the upstream C libraries.

Desktop/Linux runs `npm run test:ear-transcode` in its own required step after
all real companion contracts and verified cache saves, before unit tests.
It inherits the same exported companion paths, FFmpeg, Chromium/WebKit, private
IPv4 interface and existing test/job timeouts. W2 checks real preparing/fallback
responses and Chromium per-marker alignment within 5 ms; WebKit verifies decoded
alignment and played marker presence/order, with element-time alignment left
unverified for physical-device gate V.
W2 failure still fails the job, but unit, native business and rendered browser
steps can continue using `!cancelled()` and the failed W2 outcome. W2 itself
retains the default success gate, so its failure proves all earlier preparation
and companion steps passed. Each later test step also requires intervening test
steps to succeed; build/preparation, companion, cache or other test failures do
not gain this exception. Windows/macOS retain their ordinary success-only flow.

CI and Bundle restore exact download caches on all refs. Upstream, only `main`
writes caches. The other allowed writer, `build/next-ci`, exists only in the
repository used to run CI on our behalf. Branches such as `dev` and `work/*`
read caches from `main`. When `main` lags behind a branch, its runners compile
the missing dependencies again on each run.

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
Release caller finishes on a writer branch. Only this maintenance job receives
Actions write permission. It snapshots all pages, keeps the newest creation per
owned family per visible branch scope, and deletes stale IDs. It drops older
disposable families by last access above 9 GB, reserving the macOS test graph
and Linux C libraries. Unrelated caches count toward the budget. The job logs
estimated remaining bytes and warns if protected/unmanaged entries alone exceed
it. Deploy the collector on the default branch for workflow-run delivery.

Sizing estimates per active writer branch (compressed, decimal GB) are Linux
Rust 1.0?1.5, macOS 0.8?1.3, Windows 0.5?1.0, frontend 0.2?0.5, mobile/Bundle
Cargo downloads 0.2?0.5 combined, verified libav/source 0.1?0.4, apt/npm/pip
and tools 0.2?0.6. Windows Bundle compiled cache is zero. Compare the actual
cache inventory after both branches run. Independent branch scopes, concurrent
saves and caches from other workflows can temporarily exceed the target.

Desktop/Linux checks, the frontend job and Android checks and bundles share
the Ubuntu package installer. It refreshes apt indexes before each of up to
three attempts, with 10 and 20 second backoffs and a five-minute limit per
attempt. Before refreshing indexes on attempts two and three, it runs
`dpkg --configure -a` to resume interrupted configuration. If dpkg returns
an error, the installer logs its exit code and still runs apt. Apt uses five
acquisition retries and 60-second HTTP/HTTPS timeouts.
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
set `BILIKARA_SOURCE_COMMIT=<next source SHA>` in the build job's environment
before invoking the Bundle actions. For the separate iOS Ad Hoc lane, set it in
that job too. The value must be the full 40-character lowercase hexadecimal
commit ID. With the variable unset, the build records the checked-out `HEAD`.
A source export without Git metadata requires the explicit declaration.

On the Host, the version in the Settings footer shows the first seven characters
of the source commit. In Settings under Diagnostics, **Copy .md** includes the
full SHA and its origin alongside the version. The desktop diagnostic ZIP also
records `source_commit` and `source_commit_origin` in `environment.json`. The
origin is `declared` for an explicit SHA and `checkout` for `HEAD`. Branch APK
names use seven characters, and branch desktop archive names use twelve. For an
offline distribution rehearsal of a wrapping branch, pass its declared SHA as
`sourceCommit` in the rehearsal JSON while keeping `sha` as the Actions run SHA.

## Known durations and job-splitting options

CI-1's 2026-11-22 Linux runs reached the previous 90-minute job limit:
[round 1](https://github.com/kevinx96/bilikara/actions/runs/44965783431) was cancelled
during `Verify rendered native ratings and media workflows` after that step had
run for 34m06s; [round 2](https://github.com/kevinx96/bilikara/actions/runs/44973193272)
completed in 86m59s, with a separate
browser assertion failure. The rendered step took 35m50s in round 2 (at least
34 minutes in both rounds), `Verify real libav prerequisite contracts` took
18m57s / 19m23s (about 19 minutes), and `Rust Checks and Build` took
14m57s / 8m10s (about 8–15 minutes depending on cache warmth). Linux therefore
has a 120-minute job budget to accommodate the observed cache-dependent variation.
Windows, macOS, Android and iOS retain 90 minutes, including Android on Ubuntu;
the separate frontend and other jobs retain their existing limits. This change
does not relax test assertions or resolve the separate browser failure.
As a follow-up proposal for upstream, split rendered-browser and real-companion
verification from Rust build checks into dependent jobs. Such a split needs
explicit transfer and validation of same-commit Host binaries, companion libraries
and their private dependencies, plus planned cache ownership and complete Gate
coverage; cache reuse alone is not an artifact handoff. No jobs are split here.
