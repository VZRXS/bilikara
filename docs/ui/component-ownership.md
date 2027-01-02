# Shared component ownership

Which file owns a shared piece of the interface, and the variants that are allowed.
[AGENTS.md §5](../../AGENTS.md#5-ui-rules) holds the rules and names the tests, the
[design decisions](design-decisions.md) give the reasons. Change a shared piece at its
owner. Client sheets add only the variants listed here.

## Tokens, text and controls

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Text styles, `--font-sans`, `--font-display` | `static/ui-surfaces.css` | One system stack for Host, Remote and audience; clients never declare the font tokens. |
| Theme palettes | `static/accent-palette.css`, client token sheets, `static/ui-surfaces.css` | One foreground/background pair per theme for primary actions and solid language selection. The Light pair has a [recorded contrast limit](design-decisions.md#action-roles-and-appearance). |
| Pill actions | `static/ui-surfaces.css` | One rule sizes every pill. Client sheets add color and place only; long names beside the phone QR code may take a second line. |
| Top-bar triggers | `static/styles.css` | The chip around a trigger is its surface; one without a chip takes `.top-control-button`, which owns size, corners and feedback. `static/network-diagnostics.css` and `static/host-layout.css` add only padding, text and icon size. |
| Compact touch targets | `static/ui-surfaces.css` | The control needs a positioned box; `position: relative` on a corner action must not replace its own absolute place. |
| Field and action focus | `static/ui-surfaces.css`, field shells | Each wrapped field delegates to its shell, which draws the line once. Filled actions use the paired foreground, set 3px into the fill so it never merges with a light page; checkboxes and radios carry the line 2px outside. |
| Setting switches | `static/ui-surfaces.css` | One drawn switch on every platform. The external-screen switch, a button, shares track and thumb. |
| Help buttons and bubbles | `static/ui-surfaces.css`, `static/help-text.js`, `static/styles.css`, `static/remote.css`, `static/app.js` | `--info-gap` and the targets are shared; each client positions its own bubble from the icon. Host adds hover for a fine pointer. |
| Room above and below rows | The sheet of each card | Name a new card or a new hidden state in `tests/card_room_browser.test.mjs`. |
| Dialog headers and close icons | `static/ui-surfaces.css` | Header actions, rating, gacha scope tabs and close icons share one title axis and `--panel-header-content-gap`. |
| Width of dialogs on phones | `static/host-layout.css`, `--remote-modal-inset-*` in `static/remote.css` | 14px from both sides of the screen. `static/ui-surfaces.css` lifts the limit that browsers set for a modal `dialog`. |
| Toast | `static/ui-surfaces.css` | Up to 75% of the viewport and 16px from each edge; short messages stay compact. Client sheets set only the stacking layer; `static/host-layout.css` lifts it above the phone dock and keyboard. |

## Request

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Request tabs, rating and gacha scope tabs | `static/request-tabs.css` | Client rating drafts, eligibility and submission guards stay with the client dialogs. |
| Grid gaps | `static/ui-surfaces.css` | Song and compact gaps with scoped desktop values. Client sheets only read the tokens. |
| Song-grid columns | `static/styles.css` | The measured two-column admission alone allows the narrower minimum. |
| List title and count | `static/media-list.js` (`fitListCount`), `static/ui-surfaces.css` | Measured on content, size and font changes, on every Host layout and the Remote. English and Japanese phone pages always have the count on the small line (`static/host-layout.css`). |
| Song-card rows | `static/ui-surfaces.css` | Equal cover, title and metadata rows, also without an owner name. |
| Local video devices, requests and transfers | `static/local-videos.js`, `static/local-videos.css`, `static/local-video-files.js` | The two pages share compact cards, the picker adapter and the device dialog. `static/song-detail.js` owns the detail actions. Only a LAN web Remote holds Files and answers private block orders. See the [contract](../local-video-api.md). |
| Page capacity, pager and scroll inset | `static/result-pagination.js`, `static/styles.css` | Native panels fit measured rows; Remote uses the fixed budgets of `documentPageSize`. The pager's parts look the same on the phone Host and the Remote. `static/remote.css` hides the outer arrows earlier than the Host. |
| Gesture ownership | `static/result-pagination.js`, `static/subtab-swipe.js` | The pager owns every free place of a view while there is more than one page of cards (`data-turns-pages`); otherwise the resolver changes the tab. `host-subtab-swipe.js` and `remote.js` commit the route and name in `stage()` the page, its neighbor, both tabs and the box that clips them. |
| A local song after its request | `static/local-video-playback.js`, `static/styles.css`, `static/remote-queue.css` | One module for Host and Remote: how far the copy is, why it failed, its retry and the panel of a song that this device cannot play. |
| Tab motion | `static/tab-motion.js` | Slides the selected block and brings the content in after a press; `follow()` moves the block while a finger holds the page. `cross()` does it between two levels of a phone, `reveal()` scrolls a row to a tab. A row names content without `aria-controls` in `data-tab-content`. The desktop rail moves its content through the workspace transition in `app.js` and `styles.css`. |
| Short landscape scrolling (iPhone only) | `static/host-layout.css`, `static/result-pagination.js`, `static/source-removal.js` | See [whole-panel scrolling](../shared-host-ui.md#short-landscape-request). |
| Category strip position | `static/catalog-categories.js` (`revealStrip`) | Input of the reader ends a reveal where it stopped. |
| Pool weights and source counts | `static/catalog-categories.js` (`syncPoolBalance`, `syncPoolSides`), `static/ui-surfaces.css` | Below 600px two tabs, UID and Favorites, show one source list at a time; both selections stay in one draft and save together. On every width the UID share stands at the slider's start and the favorites share at its end, never in the tabs, with the caption between them; below 360px the caption takes its own row, only the numbers of the count show and the word stays for assistive technology. The dialog keeps the height of its tallest view, and a short list leaves the rest empty. |

## Queue, history and requesters

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Requester identity and appearance | `static/media-list.js`, `static/ui-surfaces.css` | One tone resolver for Host, local and public Remote. Color supplements the name and is never an authorization or identity key. |
| Row actions | `static/media-list.js`, `static/ui-surfaces.css` | Geometry follows the trigger, stays inside the visible list and above the dock, and never replaces row or action nodes. Host animates in `app.js`; Remote enters through CSS and closes at once. Arrow keys, Home and End skip disabled actions; Escape closes the row menu before its workspace. |
| Current and pending rows | `static/styles.css`, `static/host-layout.css`, `static/host-desktop.css` | Covers and dividers on desktop, the same covers on one-column tablets, compact rows on phones. Stage and playback-sheet headings have their own roles. |

## Host layout and settings

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Phone scrollports | `static/host-layout.css`, `static/host-layout.js`, `static/ios-host.js` | The style sheet owns the bounds, the layout script page clipping, visibility and saved offsets, `ios-host.js` the transient indicators above the native dock. |
| Phone My/Settings groups | `static/host-layout.css` | The section owns surface and heading; desktop keeps heading and card apart. The legacy relation adapter tracks the QR state for Chromium 83. |
| Cast devices menu and casting preferences | `static/index.html`, `static/media-output.js`, `static/cast-ui.js`, `static/app.js`, `static/cast-ui.css`, `static/styles.css` | `media-output.js` owns the DLNA switch, the state line and the player page's notice, `cast-ui.js` the connection and its dialog, `app.js` the icon state. The same nodes serve every layout; nothing moves. |
| Quick and playback settings | `static/index.html`, `static/app.js`, `static/host-layout.js` | One controller per field; the layout script moves the original nodes to phone My. |
| Direct forms and account status | `static/styles.css`, `static/host-layout.css`, `static/user-sync.css` | `.settings-form-card` and `.settings-field-actions`; the live status stands at the heading's right. |
| Bilibili login | `static/app.js`, `static/login-messages.js`, `static/index.html`, `static/styles.css` | `syncBBDownLoginControls` alone sets the busy state of the badge and of the code button; `login-messages.js` words what the Host says. |
| Requester preferences and diagnostics | `static/ui-surfaces.css`, Host/Remote markup, `static/styles.css` | One named two-row requester block on both clients. Hidden controls reserve no track. |
| Local video selection on the Host | `static/local-video-picker.js` | Single selection through the desktop command or a [mobile shell](../local-video-mobile.md). It draws nothing. |
| Settings finder | `static/settings-find.js`, `static/index.html`, `static/styles.css`, `static/host-layout.css` | Locates the original row and never copies a setting. Focus goes to the label's own control, to the row's first control when the label has none, or to the group heading. |
| Wordmark and repository link | `static/index.html`, `static/styles.css` | The link keeps its accessible name when the label collapses. |

## Playback and stage

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Volume editor | `static/volume-control.js`, `static/volume-control.css` | Shares step, reset and number shells with delay and owns the slider/buttons choice of the inline row. The unfilled track of every volume and weight slider is `--range-track-bg` from `ui-surfaces.css`. |
| Restart | `static/playback-restart.js`, `static/ui-surfaces.css` | Inline on the Host and in landscape Remote, a capsule in portrait Remote. |
| Remote drawer settings | `static/remote.css`, `static/remote.html`, `static/remote.js` | `media-output.js` owns the single conditional output line. The guide-vocal switch reflects the engine state. |
| Idle invitation and cache status | `static/app.js`, `static/host-desktop.css` | Reuses the shared QR image, address checks and retries. |
| Stage and transitions | `static/app.js`, `static/host-desktop.css`, `static/presentation-renderer.js`, `static/playback-ambience.css` | One title; it shares its row only with the fullscreen action, and the output notice spans both heading columns. The ambience preference gates covers and backdrop. |
| Audience-screen map | `static/app.js`, `static/styles.css` | Numbered buttons mirror the list for 2–6 screens; invalid, mirrored, overlapping or too small geometry leaves the list alone. |

## Checks

`tests/ui_toast_ownership.test.mjs` (in `test:auxiliary`) parses the CSS and
rejects a second owner of the toast base or error appearance, `!important` in
those rules and duplicated font tokens. It does not lint the other rules.

When an owner changes, compare computed appearance and bounds in Chromium and
WebKit for Host and Remote, the three themes, phone and desktop widths and
Chinese, English and Japanese. Regenerate the Chromium 83 output with
`npm run prepare:webview83`. UIKit appearance and physical targets need a
device.
