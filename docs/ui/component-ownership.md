# Shared component ownership

Shared owners preserve the approved appearance, stylesheet order, DOM and
runtime actions. Keep client-specific stacking and layout variants explicit.

| Contract | Owner | Explicit variants |
| --- | --- | --- |
| Toast base and error appearance | `static/ui-surfaces.css` | Host/Remote sheets select their existing stacking-layer tokens only. |
| Toast viewport width | `static/ui-surfaces.css` | Existing 75vw cap and natural short-message width. |
| Toast phone/dock clearance | `static/host-layout.css` | Existing responsive layout override; no component material override. |
| Global `--font-sans` / `--font-display` | `static/ui-surfaces.css` | Existing effective system stack; shadowed client declarations removed. |
| Portrait My/Settings and Queue/History scrollports | `static/host-layout.css` | Full-width owners with internal 14px side/trailing insets end at or above the dock top; only background remains behind it. Queue's whole-list fallback uses the same boundary. A hidden/absent current song leaves a single pending track with no inter-track gap; a visible current retains its natural-height row. The Playback stage background continues behind the dock. Its scrollable inline control tray ends above the dock. `static/host-layout.js` retains page clipping, resident controls, visibility/inert state and My's scroll offset. |
| Phone My/Settings groups | `static/host-layout.css` | Settings sections own the surface around heading and controls: 14px padding/corners and 12px between groups. Desktop keeps its separate heading/card treatment. Collapsed account status uses a 44px minimum with unchanged fonts and room to wrap; expanded QR content keeps 14px padding. The existing legacy relation adapter tracks QR collapse for Chromium 83. |
| Short landscape Request scrolling | `static/host-layout.css`, `static/result-pagination.js`, `static/source-removal.js` | Mobile Host compact/overlay is eligibility only. Whole-panel scrolling is admitted only when a temporary bounded, uninset measurement cannot fit one complete row after full footer reservation. Adequate-height overlays retain their internal owner and Pager bottom anchor, including hidden tools; the same mode-independent baseline governs entry and exit and restores styles/offsets before paint. Internal result/source wrappers expand; capacity stays at the real-column minimum rows instead of feeding natural content height back into fit. Source drags use that same owner. Portrait, two-column and desktop owners stay bounded. |
| Request grid gaps | `static/ui-surfaces.css` | SongGrid defaults to 8px and CompactGrid to 10px; native Android/iOS (including tablets), portrait Host and Remote retain them. Scoped desktop Host values preserve song 10px, category 16px/12px and 220px tag 12px gaps; 104px compact entries remain 10px. Desktop excludes portrait/Remote and Android/iOS platform markers; unmarked Web Hosts count as desktop. Client sheets consume the tokens, including measured two-card admission; only this shared owner defines their scoped values. |
| Request song-grid columns | `static/styles.css` | A measured two-column Host workspace admits two cards down to 178px each only when its actual grid width and gap allow it. Wider grid tracks retain the 200px default; phone columns keep their existing policy. No device identity or viewport breakpoint admits the exception. |
| Song-card row geometry | `static/ui-surfaces.css` | Equal-width cover cards retain nonshrinking 16:9 media, the existing two-line title and a fixed 16px metadata row even without an owner. Title overflow and scrolling behavior remain unchanged. |
| Request page capacity | `static/result-pagination.js` | Native panel pages initialize from the same complete-row fit used for later layout, with an unpainted real-card probe and no guessed first page. Hidden/inert/inactive panels wait; visible zero/short-height panels still display a page using measured columns and minimum rows (at least one). Empty loading and refresh retain fitted capacity. Keys include actual card/available heights and grid/owner policy; the existing coalesced size/font lifecycle remeasures, and hiding releases the card observer and clears fit geometry before re-entry. Remote keeps shared document-flow budgets of 6 songs or 12 compact/category entries, avoiding dependence on the document height that the page itself expands. |
| Request result viewport scroll inset | `static/result-pagination.js`, `static/styles.css` | The existing coalesced ResizeObserver measures bounded vertical overflow at the uninset content width; overflowing viewports add 4px at the right. Narrower aspect-ratio cards may reduce final overflow, but cannot reverse that decision. Measurement restores padding before capacity fitting and paint. Remote document flow, page capacity and the shared pager/hit geometry retain their existing contract. |
| Remote Queue/History scrolling | `static/remote.css`, `static/remote-queue.js` | The document is the sole scroll owner; lists have no height cap or scrollbar inset. Existing document padding clears the playback dock. Queue dragging scrolls the document at the visible list edges above the dock; badges, menus and reorder commits keep their existing ownership. |
| Requester appearance and metadata | `static/media-list.js`, `static/ui-surfaces.css` | Host and Remote share name rendering, preference keys and theme pairs. The compact playback dock keeps its own typography and marquee bounds. Viewer preferences never mutate the queue or request-time history. |
| Queue and history contextual actions | `static/ui-surfaces.css`, `static/media-list.js` | Shared action styling, roster trash glyph and row-relative geometry. Keep the Host panel inside its scrollport and the Remote panel above its playback dock. Each client keeps its existing action handlers and permissions. |
| Supplementary audio part controls | `static/part-selector.js`, `static/ui-surfaces.css` | Each part owns its admission, busy description and progress paint based on the current-item and supplement snapshots. The cursor follows the accepted operation on both clients. |
| Theme palettes and semantic surfaces | Client token sheets, `static/ui-surfaces.css` | Common contrast-paired primary actions and danger colors. Neutral fill and outlines are chosen by context. |
| Host Settings and device groups | `static/index.html`, `static/styles.css`, `static/host-layout.css` | The shared workspace mounts each input once. Desktop headings sit outside and phone titles share the card surface. |
| Casting room and transport controls | `static/purek-room.js`, `static/media-output.js` | Room admission, actual output and local pipeline feedback have distinct controls in the same Settings group. AppState remains authoritative. |
| Scan heading and connection details | `static/remote-access.css` | In the local preview and the expanded Host menu the same heading retains its type and color. |
| Host wordmark and public repository link | `static/index.html`, `static/styles.css` | Existing system display face and main text color. The compact link keeps its name when the visible repo label collapses. |
| Settings direct forms and account status | `static/styles.css`, `static/host-layout.css`, `static/user-sync.css` | Desktop card padding and phone group insets share the established scale. The contributor form wraps at its content width. Account sync owns its prerequisite, live status and privacy text. |

`tests/ui_toast_ownership.test.mjs`, included in `test:auxiliary`, parses actual
CSS with the existing Lightning CSS dependency. It rejects duplicate toast base
or error owners, component `!important`, and duplicated global font tokens.
This is a scoped AST gate, not a claim that every design guideline is linted.

When changing owners, compare computed appearance and bounds before/after in
Chromium and WebKit, Host/Remote, Light/Dark/Blue, phone/desktop widths and
ordinary/error messages. Run-specific JSON and screenshots remain outside git.
The existing real-Host toast interaction tests also cover ZH/EN/JA, natural
width, wrapping and viewport reachability. Regenerate Chromium-83 output
through the existing `prepare:webview83` pipeline.

Native UIKit appearance and physical target measurements require separate
device acceptance.
