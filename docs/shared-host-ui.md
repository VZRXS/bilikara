# Shared native Host UI

The [v0.9 UI rules](v0.9-ui-design-audit.md#action-roles-and-appearance) define action emphasis, the Host wordmark and Settings form spacing. This document describes how shared Host surfaces and navigation are mounted.

Desktop, Android and iOS Hosts serve the same `static/index.html`, `app.js`,
controls, song cards, dialogs and translations. All consume the authoritative
Rust Host state. Remote remains a controller with its own page and permissions;
the audience page remains a presentation surface.

The baseline is the current approved shared behavior and platform contracts,
including preserved desktop flows and subsequent mobile/UI changes. Mobile
adapters reuse the same components; they do not create independent copies.
Viewport width, input method and native capabilities are separate concerns:
a compact desktop must not inherit mobile-only action restrictions. The compact
Android/iOS account page waits for an explicit login action, while opening desktop
Runtime settings retains automatic QR preparation even in a narrow window.

`native-session.js` presents the persisted-session choice on the shared Host.
Continuing keeps the saved session; dismissing the banner or letting its
10-second countdown finish starts a new session through the same Rust command.
Hover, keyboard focus and a hidden page pause the countdown. A failed command
leaves the banner available for retry without retrying automatically.
The desktop rail has separate Tools & Devices and Settings destinations, also
in the compact desktop sheet. Phone navigation retains Playback, Queue,
Request, Session Users and My; My → Settings starts with Casting devices and
LAN ear monitor before the ordinary preference groups. `host-layout.js` moves
the same device sections between these destinations. It alone owns placement,
hidden/inert state and focus restoration; device controllers keep their existing
nodes, handlers and state. Returning to a rail layout reveals Tools before
restoring focus to a device control. No extra phone dock item or duplicate card
is created.

The desktop runtime popover and phone My retain cache occupancy/count,
capacity, advance delay, quality, Hi-Res, the default audio track for new
requests and the existing account/login path. Settings → Playback & downloads
contains the original playback-engine and downloader controls plus automatic
AV-delay reset. The quick-settings shortcut reveals that group, scrolls its
whole card into view and focuses its heading, including when a narrow desktop
Settings sheet is already selected. Quality and Hi-Res apply to new download
tasks; AV-delay reset applies at song changes. Native engine admission and
downloader preparation/login rules are unchanged. See the
[design audit](v0.9-ui-design-audit.md#host-settings-and-tools) for feedback rules.
The shared Host song controls expose the existing rating dialog for the selected
session requester. Host and Remote submissions retain their playback identity
across layout changes, release failed submissions for retry, and check HTTP and
service failures before retaining a successful submission. The native backend
validates identity and eligible plays independently of these presentation gates.
`host-layout.js` adapts the shared controls to a phone navigation dock or the
existing desktop workspace rail. There is no Auto/Desktop/Phone or manual
screen-direction selector. Mobile widths below 700 CSS pixels use the phone
layout; Android also requires the measured shared two-column layout to fit
before adopting the desktop arrangement. iPad windows retain their shared
compact/two-column fallback. Desktop keeps its rail and compact tool sheets at
narrow widths instead of adopting phone navigation. Earlier manual preferences
do not override this responsive policy. Android requests portrait when even
landscape cannot fit the two-column layout; eligible tablets follow system
rotation, and player fullscreen temporarily requests landscape before restoring
the current windowed policy. iOS owns its separate UIKit scene/fullscreen
adapter. See [Android layout](android-layout.md) and [iOS Host](ios-host.md) for
native safe areas, input, rotation and device-validation limits.

Layout changes move existing non-media controls, retaining their drafts,
selection and applicable focus/scroll state. They do not reparent the player,
recreate its media elements or create another Signalsmith graph. The existing
`android-*` DOM hooks remain stable while the layout implementation is shared.

Uncached part-audio pills request an in-place audio supplement. They retain
their label, use a dashed outline and show a horizontal progress fill without
percentage/status text or a plus. Progress-only snapshots retain pill nodes,
expanded lists and scroll position; paints coalesce to once per second, with
terminal state delivered immediately. Verified completion gives the pill a
solid outline and enables selection, without switching the playing part.
Desktop/mobile Hosts and Remote share this presentation in `part-selector.js`.
The action never adds another playlist entry. HTTP admission and background
worker failures both release the pill for explicit retry, retain the reason
and mark the failed page. Existing error feedback reports once per attempt,
including retries whose queued frame was not observed. The diagnostic copy
includes bounded supplement status, page, attempt and reason. Reduced motion removes the
indeterminate sweep and progress transitions.

Playback circles share their ordinary outline; disabled controls have no hover
feedback or help. Restart becomes available after the current Host playback
generation is ready. Desktop Host shows it inline and supports mouse-hover or
keyboard-focus help; Remote keeps held-touch help. A portrait capsule first
grows around Next, then extends left. Sliding onto Restart arms its pressed
state; releasing there submits it, while moving away or cancelling does nothing.
Opening the capsule is independent of media readiness: a visible, enabled Next
can reveal it while Restart stays disabled, including across state refreshes.
Only an enabled Restart may arm or submit a playback command.
Next keeps its original node and visual layer throughout the animation.

Remote's playback sheet uses the same surface morph for taps and drags. Its
persistent top handle crossfades with the sheet content and has a wider invisible
click target; rating and refresh retain priority where targets meet. Animation
lays out the sheet once and moves/clips its outer surface instead of resizing
its content every frame. Sheet surfaces and ordinary buttons may start a
vertical drag. A button retains its normal press/tap feedback until at least
12px of predominantly vertical movement claims the gesture; that release
cannot activate the button. Text, range and select inputs retain their own
gestures. An overflowing content body owns its
whole scroll gesture, including at the top edge; the header remains available
to dismiss. A first pointer gesture on the hidden seek thumb only reveals it;
subsequent gestures seek, while keyboard navigation remains immediate.
Single-screen fullscreen uses the audience screen's
shared cache-status presentation, including indeterminate/progress and failure
states, and hides it again when playback is ready or fullscreen exits.
Fullscreen and the audience output both show incoming-request notices,
including the first accepted song while idle. Restart is recognized from the
existing adjacent, current-generation seek-to-zero and play commands after
playback is observed; it shares a feedback slot with seek and play/pause.

Desktop workspace and scroll ownership remain explicit:

Sources and Session Users keep the same 8px list-to-tool spacing; desktop also
shares their platform panel inset. Every Host/Remote result pager uses one
52px outer slot: 44px controls with 4px above and below. Host keeps that slot
outside list scrolling at the same bottom anchor; Remote keeps document flow.
Arrow targets are separate 44px squares. Below a 375px viewport, previous/next
and numeric entry remain visible; numeric entry and Home/End reach boundaries.
Source tools retain their approved 52px trash slot and 1.15 drag enlargement.
There is no extra gap between tools and pager: the trash slot's 4px lower inset
and the pager's 4px upper inset preserve 8px between visible controls. The two
slots occupy 104px together. Hiding tools collapses their slot without moving
the pager's bottom edge. A source page filled by the pager's content remains
within that pager's gesture ownership; change source tabs by tapping (N1).
Only the result viewport supports swipe paging. Dragging the footer or its
arrows does not turn pages or switch sub-tabs; short arrow presses turn pages.
Session-user name actions retain horizontal ellipsis and a 20px
line with vertical paint room, so descenders such as `g` fit without increasing
the badge's height.

| Surface | Placement and scroll owner |
| --- | --- |
| Queue and History | Direct destinations on an independent fixed right-side tool rail. Queue's Now Playing card owns the current-song actions; the waiting queue and history list own their scrolling. |
| Tools & Devices | A separate rail destination for casting and LAN ear monitoring. Phone layout moves those original sections to the top of Settings, retaining the five-item dock. |
| Settings | Appearance, Playback & downloads, contributor/account forms and Advanced & system maintenance retain their existing controllers. Update, repair, diagnostics and data actions are subgroups of that single maintenance card. Desktop section headings sit outside cards; phone section surfaces include their headings, without a second inner card. |
| Request workspaces | Use the same width at a fixed viewport. Search, discovery and source detail keep one scroll owner for the active list, without scrolling their controls away. |
| Player Stage | Uses width-and-height measured Stage modes. Song and playback controls fit the available frame; they do not change the workspace width or replace media nodes. |
| Global toolbar | Keeps one-line icon-plus-label controls. Anchored menus remain viewport-clamped and retain their nodes through exit. |
| Window frame | Uses platform-specific integrated window chrome. Native fullscreen hides the toolbar, tool rail and workspace at every desktop width and restores their existing nodes on exit. |

Common components have one maintained structure, action definition and base
style, rather than a shared initial render followed by a separate phone render:

Source management combines ordering with selection on both pointer types.
Checkbox regions select without starting a drag; the rest of each selected-mode
card uses the grab cursor and moves the selected group, with a translucent
preview. Clicking anywhere still selects. Ordinary mouse clicks browse, and
phone holds enter selection. Both source and session-user selections use an
inset border without changing their outer dimensions.
Footer actions use the shared localized help bubble, including the inert
source trash target. Switching workspaces or UP/favorites tabs exits selection;
pagination retains it. Automatic source-completion reloads coalesce while a
card is held or dragged, then resume after release/cancellation. Actual source
version conflicts still reject edits. Both detail views keep their header and
search controls fixed with hover paint room; only the result list scrolls.
Interior insertion guides bisect the measured card gap; row edges keep their
guides within the scroll boundary. Existing card/media nodes remain stable.
Bounded local source edits use the repository commit lock without replacing a
network refresh's status lease. Refresh publication retains the latest source
membership, including during schema rebuilds, so deleted sources stay deleted.
Deletion also prunes active queue placeholders and failure retry entries while
retaining the in-flight worker's lease until it retires; late completion uses
only the remaining source selection.
The favorite chooser presents its folder count beside the section heading using
the shared small count style. Its single body/footer gap equals the outer inset.
UP/favorites details hide the outer source-add row and retain their own search.
Returning restores the same add-input nodes and their unsubmitted drafts.
The UID field and add/fetch/manual-refresh actions stay on one shared row.
`request-tabs.css` reserves a 128px input minimum for English Remote; its narrow
button treatment uses intrinsic text widths, compact inline padding and natural
word wrapping. Action tracks reserve their longest word as well as the ordinary
44px button minimum, including busy labels. Remote UID addition uses the existing
`search.adding` translation; the generic `gatcha.adding` label keeps its other uses.
At 360px, labels may occupy two 18px lines at 16px within the same
44px control, without stacking actions or clipping text. At 393px and wider,
labels remain single-line; Chinese and Japanese keep their existing single-line
treatment. Rendered input width, line count and text bounds require browser checks.
Android and iOS source lists share horizontal pagination and selection tools.
Their browse pages measure the available viewport and fit complete card rows;
desktop retains its existing workspace layout. Background source metadata that
does not change visible card content must retain the card's image nodes.
Search results fill the panel's remaining height after visible query/status
content; empty status nodes leave neither a track nor a gap. Native name/artist
contextual navigation stays above its result frame in portrait, landscape and
two-column tablet layouts, including when a session-user notice is visible.
The complete contextual bar, including its search toggle, shares the outer
query/source-form axis. RequestTopSlot spacing is owned by `request-tabs.css`:
`--request-top-content-gap` is 12px from the bar's bottom to the first card,
including the grid's 2px `--request-content-paint-inset`. Search, discovery,
source lists and source details use this same contract on Host and Remote;
only visible status/notice content adds an intermediate row. Sources add any
extra top spacing at the TopSlot, retaining the independent 8px list-to-tools
gap. Header hover paint room extends outside the measured TopSlot/content gap
without shifting the header.
Category cover strips preserve their Preview 2 geometry and scroll cues: Host
74px covers (64px at widths up to 760px), Remote 64px, with their existing
padding and scrollbar behavior. Their content-role height is an explicit
exception to ordinary TopSlot height equality; their lower-edge-to-first-card
gap remains 12px. Only the existing phone text-button strip uses the ordinary
44px control track. Do not shrink covers or hide desktop horizontal scrollbars
to make the entire strip match an ordinary query row.
Desktop name/artist browsing keeps its persistent alphabet filter as separate
navigation above the contextual TopSlot. Its multi-row height is excluded from
TopSlot equal-height and cross-page y comparisons, without hiding or collapsing
the filter. The alphabet-to-TopSlot sequence remains in normal flow, and the
following TopSlot's lower edge to the first card still measures the shared 12px
gap. This exception does not apply to native/Remote contextual levels.
Song results and large category covers default to `--request-song-grid-gap: 8px`;
UP/favorites and name/artist entry grids default to `--request-compact-grid-gap: 10px`.
`ui-surfaces.css` owns both tokens and all scoped values; Host and Remote sheets
only consume them. Native Android/iOS Hosts, including tablets, portrait Host
and Remote retain 8px song gaps and 10px compact gaps at every width.
Desktop Host preserves Preview 2 spacing with token overrides: song grids use
10px; category covers use 16px, or 12px at widths up to 760px; 220px tag grids
use 12px, while the workspace's 104px compact entries retain 10px. Desktop here
means non-portrait, non-Remote Host whose `data-host-platform` is neither
`android` nor `ios`; an unmarked Web Host counts as desktop. Platform markers
select this exception, not viewport width. The category breakpoint only retains
the existing desktop spacing response; grid columns and the 200px default
admission are unchanged.
Host song grids retain a 200px minimum by default. In a workspace already
admitted as `data-host-columns="two"`, CSS may yield toward 178px only when
the actual grid width can hold two cards plus the shared SongGrid gap. Wider
tracks retain 200px, while insufficient width keeps one column. This follows
measured stage/workspace admission, never a device name or 1180px threshold.
Equal-width song cards use nonshrinking 16:9 covers and the existing two-line
title box. `ui-surfaces.css` reserves a 16px metadata row whether or not an
owner is present, keeping complete card heights equal without truncating more
title text or changing the existing title-overflow behavior.
Category pagination uses the server's exact matched count when supplied; when
the provider omits it, keep navigation available without displaying a guessed
total. Phone category switches use ordinary 44px controls and 16px text, with
accent color and bold text for the selected category, without a glow.
Mobile Host song details use a page-wide backdrop, dialog semantics and a
contained keyboard focus cycle; desktop details retain their contextual
workspace surface. The same detail node survives reopening and layout changes.
Host queue and history action popovers stay horizontal when their commands fit.
They use equal 8px gaps between visible controls and wrap when translated
labels need more room. Compact 36px visuals on touch retain 44px hit regions. The
popover tracks its trigger within the visible list and above the dock.
See [Media lists and contextual actions](v0.9-ui-design-audit.md#media-lists-and-contextual-actions)
for appearance and action roles. Shared Host/Remote toasts fit their content up
to 75% of viewport width with at least 16px at each viewport edge. Short notices
stay compact.
Remote keeps its playback dock visible without a song: it opens a localized
empty sheet with disabled transport/seek/rating controls. New snapshots and
reconnections reuse that sheet; a missing item cannot submit playback commands.

- `host-desktop.css` holds desktop Host visual refinements. Desktop layout
  treatments are scoped away from portrait, Android and iOS Hosts, and Remote
  does not load it; shared font and component rules retain their owners.
  Queue rows show the song cover between the unchanged badge column
  (order, cache ring, drag handle) and the title, separated by dividers; the
  now-playing card adds its cover on a neutral surface. The stage's Now Playing
  tag is followed by the singer and the next song; an idle stage offers the
  local Remote QR code and full clickable address, including its protocol,
  with the shared link underline. It retains the existing QR/image nodes and
  the unavailable-address guidance. Only `.empty-state.is-idle` uses the
  spacious invitation grid: non-fullscreen cache preparation keeps the compact
  summary and track/byte log together. Stage-context layout does not override
  the separate dual-screen/network-output console header. Category
  labels sit at the lower left over a scrim, empty queue/history lists show an
  icon, the rating dialog names its song and leads with the previous/current
  switch. The lowercase wordmark remains single-color in the system display
  face; its neutral repository icon/label group follows the wordmark's visual
  center with a small upward optical correction, including the icon-only state. Shared action
  tokens own button colors rather than a desktop-only paired-button override.
- `media-list.js` gives each session member one tone (0–7) by the Host's
  `join_order` for the member's stable ID, so it survives renames, roster
  reordering, refreshes and restarts; the sequence puts the most distinct hues
  first and cycles after eight members. Queue and current items follow their
  `requester_user_id`; history and legacy labels match a current member's
  normalized name; other requesters, and items of a member who has left, keep a
  tone derived from the recorded name. Queue, now-playing, history, roster and
  stage names share that palette on Host and local/public Remote. Appearance offers multicolor (default) or theme
  color and badge (default) or text inside one named requester settings block,
  with two compact internal rows and no nested card. Badges hide only the visible requester
  prefix; text keeps the context and makes the name semibold. These are viewer
  preferences in local storage, not session-user identity or command data.
  `ui-surfaces.css` owns their theme palettes and compact row-menu appearance.
  Current and pending queue rows share title/requester typography; a neutral
  fill and thin accent border identify the current row without a clipped shadow.
  Circular horizontal ellipsis controls, number rings and existing permissions
  remain intact. The shared geometry owner preserves DOM nodes, follows scroll,
  and restores keyboard focus when the menu closes.
- `playback-ambience.css` implements the optional Appearance setting "Playback
  ambience" (desktop Host only, off by default). It is a local appearance
  preference like the theme and reaches the audience window through the
  presentation scene's `ambience` flag; the up-next model carries cover URLs.
  When on, the up-next screen shows covers over a blurred cover-tinted backdrop
  and the dual-screen console's following list shows covers. Cover layouts apply
  only when a cover exists; with the setting off the screens are unchanged.
- `session-user-editor.js` owns shared stable-ID roster editing, selection, rename,
  ordered batch dragging and deletion. `app.js` connects it to authoritative
  snapshots and HTTP actions,
  including pending state, translations and retry feedback. Existing badge and
  button nodes survive reordering and responsive changes. Both layouts expose
  the same keyboard-accessible actions; pointer layouts also retain dragging.
  Touch targets adapt to input capability; narrow width alone does not disable
  desktop dragging. A mixed mouse/touch device retains its mouse operations.
  Tags keep the same 36px pill body on touch devices, with a separate 44px hit
  region. In ordinary mode a 350ms hold anywhere on the tag starts its visible
  drag; movement before the hold belongs to native scrolling. Selection mode
  retains immediate group dragging outside the checkbox. Ordinary short taps
  no longer open a second action menu: Rename and Select remain explicit tools.
  Alt+Up/Down on a focused name reorders by stable ID through the same
  version-checked command. Roster changes and interrupted gestures cancel holds
  and drags without submitting an edit.
  These rules implement V6 N04 and C01/C02: application long-press dragging is
  retained, while browser text selection/callouts are suppressed on tags and
  editing-tool chrome, including tool-row gaps and trash icons. Source tools
  use the same distinction. Editable fields, page numbers and copyable URLs
  retain native selection. Shared surfaces suppress the browser's default tap
  tint while preserving application pressed states and keyboard focus outlines.
- `index.html` groups account status and login into one section. Layout code
  moves that section and the cache-settings container as units. Cache fields
  retain their common order and wrap through shared Flex rules; a new field
  does not need adding to a second phone placement list.
- The desktop workspace rail defines equivalent navigation labels, icons,
  targets and compact-page grouping. The dock and compact workspace tabs reuse
  those definitions. Playback and My remain compact outer-page entries.
  Phone navigation selects the accent-colored icon and bold label without a
  filled tile; all five complete button targets and pressed/focus states remain.
  V7 restores visible localized title pairs on phone pages; queue actions and
  contextual tabs retain their own rows. Existing headings are reused and their
  measured space participates in result capacity. Desktop headings stay visible.
- `styles.css` owns component visuals and tokens. `host-layout.css` adapts
  placement, available space and touch geometry without a second component
  renderer. A shared component change must reach the affected desktop, Android and iOS
  Hosts from that shared definition; a layout preference alone does not establish this.

`ui-surfaces.css` owns the primary action's theme-paired background/foreground,
neutral/destructive roles and shared setting switches. Light uses a locally
calibrated warm orange with light text; Dark and Blue keep their own readable
pairs. Solid selected language segments use that shared pair. Routine
update checks and diagnostics remain secondary; an eligible update may use the
primary role. Inputs/selects share their role's fill, boundary, typography and
quiet focus treatment. Keyboard focus is visible without heavy stacked rings;
all clients use a single 1px line with the paired foreground on filled primaries.
Only editable fields and selects add the 3px soft external halo. Help opens from the actual named info button, not the surrounding
label or action row; its 32px desktop / 44px coarse-pointer slot occupies normal
layout space. Switch labels retain their associated row target without overlapping
neighbors, while the 48×30px visual track remains fixed. Normal ear-monitor
On/Off text is redundant with the switch and stays hidden; saving/error feedback
and the stable accessible name remain. Gacha's scope tabs start 12px below their
dialog header and use a pointer cursor when enabled. Clearing history is a
destructive action with a scope-specific confirmation. Danger actions retain
a tinted surface and a transparent resting border. Reset player uses this restrained warning
role at entry and confirmation; its copy explains playback reload/defaults,
100% volume and unmuting while keeping queue/history/cache.

The desktop rail's bottom utility group contains Tools & Devices immediately
above Settings, with flexible space before the group and reachable short-height
overflow. Diagnostic report actions occupy their own row below the heading/help,
including platform-specific format/save/share controls under their existing gates.

Platform adapters stay narrow:

- Android and iOS link the shared Rust application services in process, with no Python
  backend, sidecar or media-CLI requirement. Pure domain logic stays independent
  of Tauri, FFI transport and platform adapters.
- Desktop Tauri owns window preferences, native dialogs, exports, validated
  external links and update activation. Shell commands verify the main window
  and its native Host origin; a frontend capability flag grants no permission.
- Android owns orientation/fullscreen, background playback handling,
  permission/share dialogs and APK verification/system installation consent.
  `android-host.js` contains only Android window/display hooks. Its playback,
  export and presentation adapters remain separate from the shared UI.
- iOS uses exact main-frame/origin/document-scoped bridges for Files/sharing,
  scene presentation and its restricted Release opener. The Playback toolbar
  Remote action uses a separate ephemeral WKWebView with no Host bridge;
  Rust owns the Host suspension/return contract. Device permission and native
  lifecycle checks do not transfer to an arbitrary peer Remote page.
- `host-updates.js` supplies one update action interface to the shared controls.
  Desktop uses the private shell activation boundary; Android uses its APK
  adapter and Rust operation settlement. iOS only checks GitHub versions and
  opens an admitted Release page; it has no update-package installer. Its
  preferences currently remain origin-localStorage rather than the native
  desktop/Android preference adapters. See [upgrading](upgrading.md) and the
  platform guides for the actual persistence and installation boundaries.

Tauri embeds the same maintained `static/` directory for Android and iOS. Desktop
bundles stage that directory alongside the native backend. The desktop startup
and update validators require the shared layout/session/update modules, so a
package missing these resources fails explicitly.

Mobile native capabilities remain subject to each platform guide. Android
service/lock handling is not an iOS background guarantee, and the current iOS
path has no PiP keep-alive implementation. Shared UI and modern desktop browser
checks do not certify device WebViews, long sessions, physical output or
casting. The iOS Host/Audience capability fallback does not apply automatically
to the isolated peer Remote; its page resources remain peer-owned.

### V7 scanner, selection and bounded result geometry

The shared live scanner reserves its stage before acquisition and paints the
first frame with centered `object-fit: cover`, without scale/size transitions.
The decoder receives that same visible source rectangle; image imports still
use their entire image. Lens autofocus/zoom behavior is a separate device gate.

Compact preference selects retain native selection semantics, 34px pill geometry
and a 1px `--line` boundary in each theme. Fixed heading/label/status chrome
suppresses selection; inputs, copyable links, user prose and diagnostic/error
details retain native copying. This does not install a document-wide gesture
blocker.

Compact columns and an overlay tool sheet make a landscape mobile Host eligible
for whole-panel scrolling. Admission additionally requires that the bounded
layout cannot fit one complete card row after its TopSlot and full footer,
including the visible 52px tools and 52px Pager, reserve their normal space.
Overlays with enough height retain their internal owner and Pager bottom anchor,
including when tools hide. Pagination temporarily restores the bounded layout
at uninset width with content-dependent scrollbars suppressed to measure that
budget, then restores styles and scroll offsets
before paint. This same baseline governs entry and exit, so natural whole-panel
height cannot feed back into admission. The existing observer also watches the
panel and its header/body tracks for height and toolbar changes; no polling is
added. No device or viewport-size breakpoint selects this mode, and portrait,
two-column and desktop geometry stay unchanged.
When admitted, the complete Request tool panel is the sole vertical scroll owner.
Its header, active content, source tools and Pager scroll together. Internal
source/list/result wrappers use natural height and visible overflow.
Each page retains its configured minimum rows (at least one complete row),
measured from real columns; natural content height cannot increase capacity.
The same outer frame retains safe-area clearance; the scrollport adds 12px
trailing space and the actual keyboard overlay inset so the Pager stays reachable.
Source editing cancels pending holds on the actual owner's scroll and uses that
owner's bounds/offset for drag placement and edge scrolling.

Bounded result grids measure layout border boxes rather than animated paint
bounds. The first card is observed alongside viewport/content/font changes.
Headings, footer, safe area and native dock occupy their existing layout tracks
once. The first native page measures an unpainted real card before committing
capacity. Hidden, inert or inactive panels wait until visible. A visible panel
with no measurable height still displays one page: its real grid columns and
configured minimum rows (at least one) determine capacity even when no full row
fits. Short-screen scroll ownership remains a separate layout decision.
Fit cache keys include the actual card border-box height and available fit
height, along with columns, spacing, fonts, minimum rows and scroll-owner policy.
The existing coalesced ResizeObserver and font events remeasure current geometry
after text scaling, rotation, dock/keyboard or tool-row changes. Hiding a page
clears fit geometry and releases its observed card; re-entry's existing render
lifecycle observes the new card and schedules a fresh measurement. No timer or
polling is added. B3's uninset-width overflow decision stays unchanged.
Loading and refresh retain fitted capacity. Complete rows follow the measured
floor policy; phone song pages keep their approved minimum of three rows and
scroll within the same viewport when those rows cannot fit. Remote uses shared
document-flow budgets of 6 songs or 12 compact/category entries, because its
content itself expands the document height. Numeric recent geometry is available
through the shared pager's
bounded diagnostic snapshot; no query or source identity is recorded.
