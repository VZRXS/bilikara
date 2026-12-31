# Internet Remote asset deployment

The Host and the online Remote use the same frontend files. The workflow **Sync Internet Remote
Production** (`.github/workflows/internet-remote-sync.yml`) tests them and asks a separately
maintained private Worker repository to deploy. That repository mirrors the triggering source
commit, commits the shared assets, validates the Worker and deploys to `rtc.kevinx96.icu`. Worker
source, Cloudflare credentials and deployment configuration stay there; this repository never
deploys the Worker itself.

Only `dev` deploys. The workflow runs on a push to it when a file changed that
`scripts/sync_internet_remote_assets.ps1` copies, or that script itself; its `dispatch` job accepts
no other branch. A work or release branch reaches production through `dev`. Use **Run workflow** on
`dev` when only a configuration change needs a redeployment. CI runs the same tests for pull
requests (`npm run test:remote-sync`), without the deployment token. Local tests never dispatch.

The copied assets are a one-way mirror: a manual edit in the Worker repository is lost on the next
sync. Fix shared UI here and push it. Asset synchronization does not enable TURN; see [networking
and the companion contract](internet-remote-network.md).

## Configuration

Set these under **Settings → Secrets and variables → Actions** of the public repository:

| Kind | Name | Value |
| --- | --- | --- |
| Variable | `INTERNET_REMOTE_WORKER_REPOSITORY` | The private deployment repository, as `owner/repository` |
| Secret | `INTERNET_REMOTE_WORKER_TOKEN` | A GitHub token permitted to send dispatch events to that repository |

A fine-grained token needs **Contents: read and write** on that repository only. Prefer a dedicated
token or GitHub App credential over a maintainer's general one. Without the variable the tests still
run and deployment is disabled; with it, a missing token fails the dispatch job visibly. No
Cloudflare secret belongs in bilikara.

In the private repository:

- The receiver workflow must be on the **default branch** for `repository_dispatch` to run. It
  validates the dispatch's source repository, branch and full commit SHA before it fetches any
  public source, deploys exactly that commit and skips requests superseded by newer changes of the
  Remote assets. Later commits that touch only other files do not replace a pending deployment, so
  the receiver must keep its validated SHA. Keep its changed-input checks aligned with the public
  path filter.
- The variables `BILIKARA_PRODUCTION_REPOSITORY` and `BILIKARA_PRODUCTION_REF` name the one public
  source that owns production. Requests from any other source are skipped. To move production,
  configure the variable and the token in the new public repository, change both private variables
  together, then run the private production workflow once by hand.
- Production deployments run one after another and are not cancelled halfway. Only this repository
  holds `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`.

## Compatibility with installed Hosts

A deployment affects newly loaded Remote pages, not installed Hosts. Remote protocol changes must
keep working with released Hosts, or a compatible Host release must come first. For example,
same-document KTV recovery needs a Host that advertises `ktv_page_presence`; with an older Host the
page uses the Host-approved recovery. See the [KTV assistance
protocol](internet-remote-v1-protocol.md#ktv-assistance-extension).

The page needs no runtime CDN or additional CSP script origin; licenses and provenance files travel
with the copied QR readers (`zxing-reader.*`, `qr-decoder.*`). A deployment that sets CSP must name the
hosts of the covers in `img-src`, `https://*.hdslb.com` and `https://i.ytimg.com`, and should allow
`blob:` in `img-src`: the scanner then reads any picture the browser can show. Without it a chosen JPEG,
PNG or WebP file is still read, within the same size limits, and other kinds are refused. It must allow
`'wasm-unsafe-eval'` in `script-src` for the better reader; without it the page falls back to jsQR, which
misses small and blurred codes. Icons and ticks are files in
`pic/` and markup carries no `style` attribute, so `data:` and `'unsafe-inline'` are not needed. Serve
`.wasm` as `application/wasm`. A `Permissions-Policy` must keep `camera=(self)`, or the page cannot open the
camera. Camera access still requires a secure context and browser permission. The Android App sends the
same policies with its bundled copy (`RemoteBuiltin.kt`); change both together.
