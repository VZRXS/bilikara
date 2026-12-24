# Shared native Host UI

Desktop, Android and iOS Hosts serve the same `static/index.html`, `app.js`,
controls, song cards, dialogs and translations, and all read the authoritative
Rust Host state. Remote is a controller with its own page and permissions; the
audience page is a presentation surface.

This document describes how those shared surfaces are mounted and moved.
[AGENTS.md §5](../AGENTS.md#5-ui-rules) holds the binding sizes, control roles
and gestures, the [design decisions](v0.9-ui-design-audit.md) the reasons and
exceptions, and [component ownership](ui/component-ownership.md) the files.

## Choosing the layout

Viewport size, input method and platform are separate questions. There is no
Auto/Desktop/Phone or screen-direction setting, and values saved by earlier
versions have no effect.

- **Desktop** always keeps its rail and workspace. A narrow window gets compact
  tool sheets, never phone navigation or phone-only restrictions.
- **Android and iOS** use the phone layout below 700 CSS pixels. Android also
  uses it whenever the measured two-column layout does not fit; an iPad window
  keeps the shared compact or two-column layout instead.
- **Android** asks for portrait when even its landscape size cannot hold two
  columns. Larger windows follow system rotation, and player fullscreen may ask
  for landscape until it ends. iOS has its own scene and fullscreen adapter.

`host-layout.js` moves existing controls between the layouts and keeps their
drafts, selection and, where it applies, focus and scroll position. It never
moves the player, recreates its media elements or builds another Signalsmith
graph. The `android-*` DOM names serve both phone platforms.

See [Android layout](android-layout.md) and [iOS Host](ios-host.md) for safe
areas, input, rotation and the limits of device validation.

## Where things are

Desktop workspace and scroll ownership remain explicit:

| Surface | Placement and scroll owner |
| --- | --- |
| Queue and History | Direct destinations on an independent fixed right-side tool rail. Queue's Now Playing card owns the current-song actions; the waiting queue and history list own their scrolling. |
| Cast devices menu | Casting and the external screen, one section each with the same layout. The menu scrolls when a short window cannot hold it. |
| Settings | Appearance, Playback & downloads, Casting and headphones, Catalog contributor key, Account sync, and Advanced Settings. Update, repair, restart, data and diagnostic actions are subgroups of that last card. |
| Request workspaces | Use the same width at a fixed viewport. Search, discovery and source detail keep one scroll owner for the active list, without scrolling their controls away. |
| Player Stage | Uses width-and-height measured Stage modes. Song and playback controls fit the available frame; they do not change the workspace width or replace media nodes. |
| Global toolbar | Keeps one-line icon-plus-label controls. Anchored menus remain viewport-clamped and retain their nodes through exit. |
| Window frame | Uses platform-specific integrated window chrome. Native fullscreen hides the toolbar, tool rail and workspace at every desktop width and restores their existing nodes on exit. |

The rail defines the labels, icons, targets and grouping of the workspaces; the
phone dock and the compact tabs copy those definitions instead of keeping their
own. Phone pages reuse the existing headings and queue actions, whose measured
space counts toward the capacity of result pages.

Runtime settings and the Bilibili account live in the desktop popover and in
phone My as the same nodes. Opening the desktop popover prepares the login QR
code at once, also in a narrow window; phone My waits for the login action.

`native-session.js` asks whether to continue the saved session. Continuing keeps
it; dismissing the banner or letting its 10-second countdown end starts a new
one through the same Rust command. Hover, keyboard focus and a hidden page pause
the countdown. After a failed command the banner stays for a retry and does not
retry by itself.

## Desktop refinements and appearance

`host-desktop.css` holds the desktop-only refinements. Its rules exclude
portrait, Android and iOS Hosts, and Remote does not load it.

- Queue rows show the cover between the badge column and the title; the current
  song adds its cover on a neutral surface.
- The stage's Now Playing tag is followed by the singer and the next song.
- Empty queue and history lists show an icon; the rating dialog names its song.
- The optional **Playback ambience** in Appearance is off by default and exists
  on the desktop Host only. It adds covers to the console's following list and
  covers with a tinted backdrop to the Web up-next screen, and reaches the
  audience window through the scene's `ambience` flag. Cover layouts apply only
  where a cover exists; see `playback-ambience.css`.

`media-list.js` gives each session member one of eight tones by the Host's
`join_order` for the member's stable ID, so the tone survives renames, reordering,
refreshes and restarts. The first tones differ most, and the sequence repeats
after eight members. Queue and current items follow `requester_user_id`. History
and items without an ID match a current member's normalized name; everybody else
gets a tone derived from the recorded name. Multicolor or theme color and tag or
text are preferences of this browser, not part of the member's data.

## Request

The Host's local sources are described in
[source management](source-management.md). A refresh publishes against the
latest source membership, also while the schema is rebuilt, so a deleted source
stays deleted. Deleting one also removes its queue placeholder and retry entry,
and keeps a running worker's lease until that worker ends.

Opening a source hides the row for adding one; going back restores the same field
with its unsent draft.

A category shows the server's exact count when it is supplied. Without it,
paging stays available and no total is guessed.

Song details are a dialog with a page-wide backdrop and a contained keyboard
cycle on phones, and part of the workspace on desktop. The same node survives
reopening and layout changes.

Uncached background metadata that changes nothing visible must keep a card's
image nodes. Dragging the pager's footer or arrows neither turns a page nor
switches tabs. The pager's diagnostic snapshot holds recent numeric geometry and
no query or source identity.

### Short landscape Request

A mobile Host with compact columns or an overlay tool sheet may scroll the whole
Request panel. It does so only when a bounded measurement shows that not even one
complete card row fits beside the contextual bar and the full footer (the 52px
tools and the 52px pager).

- The measurement restores the bounded layout for a moment, at the uninset width
  and without content-dependent scrollbars, and puts styles and scroll offsets
  back before paint. The same measurement decides entry and exit, so the height
  of the scrolling panel cannot influence it. There is no device or width
  breakpoint and no polling.
- The panel is then the only vertical scroll owner: header, content, source tools
  and pager scroll together, and inner lists take their natural height. A page
  keeps its configured minimum of rows; natural height adds none.
- The scrollport ends with 12px of space plus the keyboard inset, so the pager
  stays reachable.
- Source dragging uses this owner's bounds, offset and edge scrolling, and its
  scrolling cancels a pending hold.

## Session users

`session-user-editor.js` owns selection, renaming, ordered group dragging and
deletion by stable ID; `app.js` connects it to snapshots and HTTP actions.
Existing tag nodes survive reordering and layout changes.

- A tag is 36px high with a separate 44px touch target.
- Touch: holding a tag for 350ms starts dragging it. Movement of more than 8px
  before that belongs to scrolling. In selection mode the drag starts at once,
  except on the checkbox. A short tap opens no menu; Rename and Select are
  explicit tools.
- Mouse dragging stays available on devices with touch, and a narrow window does
  not disable it.
- Alt+Up/Down on a focused name moves that user through the same
  version-checked command.
- Roster changes and interrupted gestures cancel holds and drags without
  submitting an edit.
- Tags and tool rows suppress text selection and callouts. Fields, page numbers
  and copyable addresses keep them.

## Playback controls

**Parts** (`part-selector.js`, both clients). A part that is not cached yet has a
dashed outline. Choosing it requests its audio in place and never adds a queue
entry. The pill keeps its label and shows a horizontal progress fill; paints
coalesce to once per second, and final states appear at once. When the audio is
verified, the outline becomes solid and the part can be chosen; the playing part
does not switch by itself. A failed request or download releases the pill for a
retry, marks it and reports the reason once per attempt. The diagnostics include
the bounded status, page, attempt and reason.

**Restart** (`playback-restart.js`) becomes available once the current playback
generation is ready. The Host always shows it beside Next, as does Remote in
landscape. In portrait, Remote opens a capsule from Next by a half-second hold,
the context menu or the arrow keys; a hint shows it once. Sliding onto Restart
arms it and releasing there submits it; moving away or cancelling does nothing.
The capsule may open while Restart is still disabled. Next keeps its node and its
layer throughout. The stage recognizes a restart from an adjacent seek-to-zero
and play of the same playback generation.

**Remote's playback sheet** uses one motion for taps and drags. It lays the sheet
out once and moves and clips its outer surface, so the content is not resized on
every frame. Buttons may start a vertical drag: 12px of mainly vertical movement
claims the gesture, and that release does not press the button. Text, range and
select fields keep their own gestures, and a scrollable content area owns its
whole gesture; the header can always dismiss the sheet. The first touch on the
hidden seek thumb only reveals it. Without a song the dock stays visible and
opens the same sheet with disabled controls.

**Ratings** from Host and Remote keep the identity of the play across layout
changes, release a failed submission for a retry, and count as sent only after
the HTTP and service checks pass. Rust checks identity and eligibility on its own.

**Single-screen fullscreen** shows the audience screen's cache status while a
song is prepared and hides it when playback is ready or fullscreen ends.

## Scanner

The live scanner reserves its stage before the camera opens and paints the first
frame with a centered `object-fit: cover`, without size transitions. The decoder
receives the same visible part of the picture; imported images are read whole.

## Platform adapters

Android and iOS embed the same `static/` directory and link the Rust services in
process; desktop bundles stage it beside the native Host. The desktop startup and
update checks name the required shared modules, so an incomplete package fails
explicitly.

- **Desktop** (Tauri) owns window preferences, native dialogs, exports, validated
  external links and update activation. Shell commands verify the main window and
  its native Host origin; a frontend capability flag grants nothing.
- **Android** owns orientation and fullscreen, background playback, permission and
  share dialogs, and APK verification with system consent. `android-host.js`
  contains window and display hooks only.
- **iOS** uses bridges scoped to the exact main frame, origin and document for
  Files and sharing, scene presentation and its release page. The in-app Remote is
  a separate, nonpersistent view without a Host bridge.
- `host-updates.js` gives the shared controls one interface to these update paths.
  iOS only compares GitHub versions and opens the release page, and keeps its two
  update choices in the page's `localStorage`. See [upgrading](upgrading.md).

Checks in desktop browsers do not certify device WebViews, long sessions,
physical output or casting.
