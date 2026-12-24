# Internet Remote asset deployment

The Host and the online Remote use the same frontend files. The workflow **Sync
Internet Remote Production** (`.github/workflows/internet-remote-sync.yml`) tests
them and asks a separately maintained private Worker repository to deploy. That
repository mirrors the triggering source commit, commits the shared assets,
validates the Worker and deploys to `rtc.kevinx96.icu`. Worker source, Cloudflare
credentials and deployment configuration stay there; this repository never
deploys the Worker itself.

The workflow runs on pushes to the branches in its `push` filter (`dev` and
`work/v0.8.0`), and only when a file changed that
`scripts/sync_internet_remote_assets.ps1` copies, or that script itself. Its
`dispatch` job accepts the same two branches; a new release branch must be added
in both places. Changes only to tests, workflows or Host-only assets request no
deployment. Use **Run workflow** on one of these branches when a configuration
change alone needs a redeployment. The workflow has no pull-request trigger; CI
runs the same tests for pull requests (`npm run test:remote-sync`), without the
deployment token.

The copied assets are a one-way mirror. The sync script overwrites its files, so a
manual edit in the Worker repository is lost on the next sync. Fix shared UI in
the bilikara source branch and push it. Worker code and configuration outside the
copied files belong to the Worker repository.

Asset synchronization does not enable TURN. That needs credential issuance in the
Worker and an administrator-controlled relay; see
[networking and the companion contract](internet-remote-network.md). Local tests
never dispatch this workflow.

## Public repository configuration

Configure these under **Settings → Secrets and variables → Actions** in each
public repository that should request production deployments:

| Kind | Name | Value |
| --- | --- | --- |
| Variable | `INTERNET_REMOTE_WORKER_REPOSITORY` | The private deployment repository, as `owner/repository` |
| Secret | `INTERNET_REMOTE_WORKER_TOKEN` | A GitHub token permitted to send dispatch events to that private repository |

A fine-grained token needs **Contents: read and write** on the selected private
repository. The built-in `GITHUB_TOKEN` cannot reach another repository. Prefer a
dedicated token or GitHub App installation credential over a maintainer's general
credential. See the
[GitHub dispatch permission reference](https://docs.github.com/en/rest/repos/repos#create-a-repository-dispatch-event).

Without the variable the tests still run and deployment is disabled. With the
variable but a missing or invalid token, the dispatch job fails visibly. No
Cloudflare secret is needed in bilikara.

## Private deployment repository configuration

The receiver workflow must be on the private repository's **default branch** for
`repository_dispatch` to run. It checks out the production Worker branch and
validates the dispatch's source repository, branch and full commit SHA before it
fetches any public source. It deploys exactly that commit and skips requests
superseded by newer changes of the Remote assets or the sync script. Later
commits that touch only tests, workflows or Host-only files do not replace a
pending deployment, so the receiver must keep its validated source SHA. Keep its
changed-input checks aligned with the public workflow's path filter.

Only one public source owns production at a time. The private repository's
variables `BILIKARA_PRODUCTION_REPOSITORY` and `BILIKARA_PRODUCTION_REF` name it.
Requests from any other source are skipped with an explanation. To move
production to another repository or branch:

1. Configure the variable and the token secret in the new public repository;
   forks and pull requests do not copy them.
2. Change both private variables together.
3. Run the private production workflow once by hand. This publishes the branch
   head even without a new frontend commit.

Production deployments run one after another and are not cancelled halfway. The
private repository alone holds `CLOUDFLARE_API_TOKEN` and the
`CLOUDFLARE_ACCOUNT_ID` variable, separate from the GitHub dispatch credential.
See [Cloudflare's GitHub Actions setup](https://developers.cloudflare.com/workers/ci-cd/external-cicd/github-actions/).

## Compatibility with installed Hosts

A deployment affects newly loaded Remote pages, not installed Hosts. Remote
protocol changes must keep working with released Hosts, or a compatible Host
release must come first. For example, same-document KTV recovery needs a Host that
advertises `ktv_page_presence`; with an older Host the page uses the
Host-approved recovery. See the
[KTV assistance protocol](internet-remote-v1-protocol.md#ktv-assistance-extension).

The KTV section uses `ktv-remote.css`, `ktv-remote.js`, `ktv-scanner.js` and the
pinned local `qr-decoder.js`; its license and provenance files travel with it. It
needs no runtime CDN or additional CSP script origin. A deployment that sets CSP
must allow `blob:` in `img-src` for local photo decoding. Camera access still
requires a secure context and browser permission. Asset sync provides neither TLS
for a native HTTP LAN Host, nor a tunnel to the receiver's network, nor permission
to submit KTV credentials over HTTP.
