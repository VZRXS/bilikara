# Shared component ownership

Which file owns a shared piece of the interface, and the variants that are
allowed. Sizes, colors and behavior are in
[AGENTS.md §5](../../AGENTS.md#5-ui-rules); the reasons are in the
[design decisions](design-decisions.md). Change a shared piece at its
owner. Client sheets add only the variants listed here.

## Tokens, text and controls

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Text styles, `--font-sans`, `--font-display` | `static/ui-surfaces.css` | One system stack for Host, Remote and audience; clients never declare the font tokens. Rules name a text style (`--text-help`, `--text-help-line`) instead of its numbers. |
| Theme palettes | `static/accent-palette.css`, client token sheets, `static/ui-surfaces.css` | One foreground/background pair per theme for primary actions and solid language selection. The Light pair has a [recorded contrast limit](design-decisions.md#action-roles-and-appearance). |
| Pill actions | `static/ui-surfaces.css` | One rule sizes every pill. Client sheets add color and place only; long names beside the phone QR code may take a second line. `tests/button_shapes_browser.test.mjs` checks both clients. |
| Top-bar triggers | `static/styles.css` | The chip around a trigger is its surface; one without a chip takes `.top-control-button`, which owns size, corners and feedback. `static/network-diagnostics.css` and `static/host-layout.css` add only padding, text and icon size. |
| Compact touch targets | `static/ui-surfaces.css` | One coarse-pointer layer extends compact controls to 44px. The control needs a positioned box; never add a second extension or enlarge the shape. |
| Field and action focus | `static/ui-surfaces.css`, field shells | Each wrapped field delegates to its shell, which draws the line once. |
| Setting switches | `static/ui-surfaces.css`, `static/native-switch.js` | The external-screen switch, a button, shares track and thumb. On iOS 17.4 and later the script marks the page and the system switch takes the place of the drawn one; layout must not assume the drawn width. |
| Help buttons and bubbles | `static/ui-surfaces.css`, `static/help-text.js`, `static/styles.css`, `static/remote.css`, `static/app.js` | `--info-gap` and the targets are shared; each client positions its own bubble from the icon. Host adds hover for a fine pointer. `tests/info_buttons_browser.test.mjs` checks every client. |
| Room above and below rows | The sheet of each card | A row that is 44px high for touch brings its own room, so its card gives up as much padding. `tests/card_room_browser.test.mjs` measures the cards of both clients; add a new card or a new hidden state there. |
| Dialog headers and close icons | `static/ui-surfaces.css` | Header actions, rating, gacha scope tabs and close icons share one title axis and `--panel-header-content-gap`. |
| Width of dialogs on phones | `static/host-layout.css`, `--remote-modal-inset-*` in `static/remote.css` | 14px from both sides of the screen. `static/ui-surfaces.css` lifts the limit that browsers set for a modal `dialog`. `tests/card_room_browser.test.mjs` measures both clients. |
| Toast | `static/ui-surfaces.css` | Up to 75% of the viewport and 16px from each edge; short messages stay compact. Client sheets set only the stacking layer; `static/host-layout.css` lifts it above the phone dock and keyboard. |

## Request

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Request tabs, rating and gacha scope tabs | `static/request-tabs.css` | Client rating drafts, eligibility and submission guards stay with the client dialogs. |
| Grid gaps | `static/ui-surfaces.css` | Song and compact gaps with scoped desktop values. Client sheets only read the tokens. |
| Song-grid columns | `static/styles.css` | The measured two-column admission alone allows the narrower minimum. |
| Song-card rows | `static/ui-surfaces.css` | Equal cover, title and metadata rows, also without an owner name. |
| Page capacity, pager and scroll inset | `static/result-pagination.js`, `static/styles.css` | Native panels fit measured rows; Remote uses fixed document budgets. The 4px scroll inset is decided at the uninset width and cannot feed back into the decision. The pager's parts look the same on the phone Host and the Remote, and its counts end where the cards end. The Remote's panel has its own inset, so its two outer arrows go below 390px, the Host's below 375px. `tests/source_pagination_browser.test.mjs` compares them. |
| Gesture ownership | `static/result-pagination.js`, `static/subtab-swipe.js` | The pager owns its whole viewport; the resolver handles the rest of the active leaf. Host and Remote adapters commit the route. |
| Short landscape scrolling | `static/host-layout.css`, `static/result-pagination.js`, `static/source-removal.js` | See [whole-panel scrolling](../shared-host-ui.md#short-landscape-request). |
| Category strip position | `static/catalog-categories.js` (`revealStrip`) | Entering or switching a category scrolls the strip once; other renders restore the reader's own position, and reader input ends a reveal where it stopped. |
| Pool weights and source counts | `static/catalog-categories.js` (`syncPoolBalance`), `static/ui-surfaces.css` | The UID share stands at the slider's start and the favorites share at its end. Up to 480px the caption takes its own row; below 360px only the numbers show and the word stays for assistive technology. |

## Queue, history and requesters

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Requester identity and appearance | `static/media-list.js`, `static/ui-surfaces.css` | One tone resolver for Host, local and public Remote. Color supplements the name and is never an authorization or identity key. |
| Row actions | `static/media-list.js`, `static/ui-surfaces.css` | Geometry follows the trigger, stays inside the visible list and above the dock, and never replaces row or action nodes. Host animates in `app.js`; Remote enters through CSS and closes at once. Arrow keys, Home and End skip disabled actions; Escape closes the row menu before its workspace. |
| Current and pending rows | `static/styles.css`, `static/host-layout.css`, `static/host-desktop.css` | Covers and dividers on desktop, compact rows on phones. Stage and playback-sheet headings have their own roles. |
| Remote Queue/History scrolling | `static/remote.css`, `static/remote-queue.js` | The document is the only scroll owner; lists have no height cap. |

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
| Settings finder | `static/settings-find.js`, `static/index.html`, `static/styles.css`, `static/host-layout.css` | Locates the original row and never copies a setting. Focus goes to the label's own control, to the row's first control when the label has none, or to the group heading. |
| Wordmark and repository link | `static/index.html`, `static/styles.css` | The link keeps its accessible name when the label collapses. |

## Playback and stage

| Piece | Owner | Variants and limits |
| --- | --- | --- |
| Volume editor | `static/volume-control.js`, `static/volume-control.css` | Shares step, reset and number shells with delay and owns the slider/buttons choice of the inline row. |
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
