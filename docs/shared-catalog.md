# Shared catalog service

`rust-runtime/src/shared_catalog/` owns catalog behavior for the native Host, both
Internet Remote adapters and, through the runtime-service FFI, the retained Python
Host. Python `shared_catalog.py` only transports configuration, validates native
results and keeps the public entry signatures. The service uses the HTTP client and
bounded append scheduling of `cloudflare_service`.

## Requests and automatic contributions

The native Host checks Bilibili video details when accepting a request and checks
the playback response before downloading each part. Series and films, courses,
paid, supporter-only, VIP and preview content are refused even for an entitled
account. The checks use platform flags and official redirect paths. Titles and
missing flags cannot establish a restriction. A missing playable stream or a
part shorter than expected by more than the greater of five seconds and 2% stops
that download. Only an explicit restriction can retire existing files.

An older restored item without a decision needs a metadata check before a new
download. Temporary lookup errors are retried while the item is in the cache
window. Random draws look up candidates because pool entries lack rights
information. The Host can reuse a successful lookup for another draw for one
minute, redraw up to three times after a refusal and still show a candidate if
the lookup fails. Adding the song always checks its own request.

Automatic contributions start enabled. The first Host notice offers a choice
and the Host can change it later in Settings. An explicit Bilibili request
can contribute public metadata only once that queue entry is ready. Restoring
a queue, retrying or adding a track creates no new contribution. Source refreshes
filter known refusals and structured flags without fetching details for every
entry. Turning sharing off revokes pending contributions, including those from
ongoing refreshes. Turning it back on does not revive them. Requests already
sent cannot be recalled. The switch also gates automatic removal of entries for
missing videos (Bilibili error -404). Browsing, searching, ratings and explicit
administrator actions remain available either way.

## Providers and access

Cloudflare/D1 is primary for search, name/artist browse and category pages. A valid
empty result is success. Only search falls back to the read-only Google Sheets copy,
and only after a transport, timeout, invalid-JSON or size failure or HTTP/service
status 408, 429, 500, 502, 503 or 504. Authorization, validation, other semantic
errors and local admission failures stay errors. Browse and privileged operations
never use Sheets. Search results are not written back to D1.

The public source is spreadsheet `18IFzVZh7HhxgcKJP-1qzodFzBsJ4AXoF4ZA6lWSSvOk`, tab
`gid=0`, read as
`https://docs.google.com/spreadsheets/d/18IFzVZh7HhxgcKJP-1qzodFzBsJ4AXoF4ZA6lWSSvOk/gviz/tq?gid=0&tqx=out:csv`.
It is a public catalog snapshot, not the rating backup or an Apps Script service.
Requests use GET without credentials or redirects; nothing returned is evaluated.

Required CSV headers are `bvid`, `title`, `url`, `mid` and `owner_name`. Optional ones
are owner and cover URLs, `tag_1`–`tag_5`, rank, played count and
`preserved_1`–`preserved_5`; missing values stay absent. UTF-8, quoting, duplicate
headers, row widths and field sizes are checked. Both sources share BVID/URL
normalization and deduplication. Sheets search matches all case-insensitive
whitespace-separated tokens against BVID, title, owner MID/name and tags, in snapshot
order.

## Search pagination

Search returns `items`, `offset`, `next_offset`, `has_more` and `matched_count`. The
provider may also call the total `total` or `total_count`. A paged `/search` response
must echo the requested `offset`; `has_more` may be explicit or derived from the
total. Totals count keyword matches, not the whole table. An ignored later offset
fails instead of showing the first page again.

Host scrolling and Remote paging request only the needed range, within the per-request
limit, cache, concurrency and outage bounds. There is no polling, separate count
request or growing-prefix query. Remote keeps its current page while loading and
reuses cached pages when going back. The Sheets fallback counts the cached, filtered
snapshot without another read.

A provider that returns only a list exposes that prefix; the UI labels it as returned
results and cannot load later pages.

## Frontend search contract

Host, LAN Remote and Internet Remote share one provider-neutral search UI:
`sharedSearch*` JavaScript names, `shared-search-*` DOM IDs and `search.shared*` /
`error.sharedSearchFailed` translation keys. The route is `/api/catalog/search`.
Drafts, request generations, cached pages, selection and focus on return from a detail
belong to the client state. The internal `shared` source selects UI feedback and
return context only; it is not sent as a song field or stored in queue or history.
`source: sheets` in a provider response is something else.

Translation catalogs must have unique keys in each object; frontend checks scan the
JSON text before parsing, because duplicate keys would silently replace text. Loading
text promises no duration. Valid empty results use the empty-state message, failures
the error path. There is no partial-failure state.

## Random draws from the catalog

The native Host's draw scopes "Category" and "Tag" use a local index of a daily
catalog CSV; "My pool" does not. A background task downloads `/catalog-snapshot.csv`
from the catalog Worker, or else the public sheet, at most 4 MiB/s, and keeps it in
`.gatcha/` in the media cache directory. It revalidates once a day with the ETag;
after a failure it waits one hour, then longer, up to a day. The last valid snapshot
stays in use and draws from it are marked stale. A snapshot with fewer than half of
the previous songs is rejected until the same one was seen at least three times over
two days. Draws also skip the removals described below.

## Configuration and cache

The default D1 installation (`https://api.kevinx96.icu`) enables the Sheets source.
Custom `BILIKARA_CF_API_URL` installations do not inherit it. Host-owned
`BILIKARA_CATALOG_SHEETS_URL`, or the FFI field `sheets_url`, can select the exact
public URL, a loopback fixture URL or, as an empty string, no fallback. Public
HTTP/Internet clients cannot select providers or tabs.

D1 reads have short budgets: 8 seconds, and 2 seconds for searches of the retained
Python Host. A Sheets refresh has its own 20 seconds, a 32 MiB response bound, 100,000
rows and 64 KiB per field.

AppState owns all transient catalog cache metadata:

- D1: 60-second TTL, 48 entries, 512 KiB per cached result, two distinct uncached
  reads in flight and 30 seconds of outage backoff. Identical reads share one result;
  others wait for a slot within their caller's deadline.
- Sheets: one normalized snapshot for all keywords and adapters, 60-second TTL after
  parsing, one refresh in flight and 30 seconds of failure backoff. Competing refresh
  requests return `catalog_busy` and may retry.

Expired data is discarded and never served on error. Network, parsing and keyword
scanning run outside the AppState mutex. A mutation advances a generation, so earlier
reads in flight cannot publish or return invalidated results. Fallback results do not
enter the D1 cache.

## Removal coverage

Confirmed video deletion, invalid-video deletion, review rejection and MID deletion,
and ambiguous service or transport outcomes of them, record process-local BVID/MID
exclusions. Explicit authorization or validation rejections do not. Exclusions survive
cache refresh, are not undone by restore and clear on process restart. At 10,000
exclusions, further ones disable Sheets rather than lose coverage; D1 stays available.

The public sheet has no verified deletion or blacklist flag; `tag_status` is not one.
Its publication cadence and the synchronization of external removals are unverified, so
records removed elsewhere or before a restart may reappear from a new sheet. Results
carry `source: sheets`, and raw read responses also state the snapshot age bound and
the limited exclusion coverage.

## Compatibility and responsibilities

In-repo callers use `/api/catalog/search`; `/api/lark/search` is a thin alias. A
`table` selector returns `410 catalog_table_retired`. There is no direct Feishu access.
Protocol fields such as `feishu_queued` keep their upstream meanings.

The Python helper `refresh_gatcha_cache_in_background` accepts the keyword
`upload_default_uids_to_shared_catalog` and its old alias
`upload_default_uids_to_lark`. Both are no-ops kept for source integrations; supplying
both raises `TypeError` before a task starts. Rust alone selects eligible new rows for
catalog indexing.

`node --test tests/catalog_cleanup_contract.test.mjs` checks the expectations of the
developer smoke script against the product assets, including the `shared-search-*`
controls, event hooks and search route. It does not replace the smoke flow or browser
tests.

Rust also owns validation and response handling for review, administration, ratings
and maintenance. The monthly maintenance runner, local rating identities, login and
cache lifecycle, UI flow and public permissions have their own owners.

## Developer review transport

Review needs the Worker's review API. An older Worker fails explicitly; there is no
fallback through `/export` or delete/reinsert. Requests are authenticated and not
cached.

- `POST /admin/review/snapshot`: one linear query of `bvid,title,url,preserved_3` in
  row order. Rust applies keyword filtering, validity checks, normalization and
  deduplication and computes the pending count from it.
- `POST /admin/review/records`: hydrates at most 20 selected keys. Rust restores
  snapshot order and rechecks eligibility, so a concurrently approved or deleted
  record cannot reappear.
- `POST /admin/review/approve`: at most 20 BVs in one atomic D1 batch that updates
  `preserved_3` in place. Unchanged approvals are not rewritten; metadata, blacklist,
  search and browse projections stay intact.
- If an approval is committed but the page refresh fails, the result has
  `approved_bvids` and `refresh_error`. The UI removes the acknowledged entries and
  offers a reload, without repeating the write.

The count and the hydrated page need not come from one snapshot, and every refresh
scans the catalog once. Deletions in the Worker clean only the terms orphaned by that
mutation; actual links, not `video_count`, decide whether a shared term survives.
Worker code and deployment belong to its separate project. A local fixture is not a
production deployment: verify that the deployed Worker supports these APIs before
using developer review.
