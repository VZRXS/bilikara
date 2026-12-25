# Android adaptive Host layout

Android uses the same `static/index.html`, `app.js`, workspace components and
media elements as the desktop. There is one APK and no separate tablet page,
second player or separate application state. [Shared Host UI](shared-host-ui.md)
describes the common structure and the [design audit](v0.9-ui-design-audit.md)
the visual rules; this page covers what is specific to Android.

## Choosing the layout

A window gets the desktop arrangement only if it is at least 700 CSS px wide and the
shared two-column rule fits: enough CSS width for stage, workspace and gap, and enough CSS height after the
desktop toolbar and rail. The minimums scale with the root font size
(`hostTwoColumnsFit` in `static/app.js`). Every other window, including short
landscape and narrow split windows, uses the phone layout with its five-page
dock: Playback, Queue, Request, Session Users and My. Desktop and iPad keep their
compact fallback instead.

There is no layout or screen-direction setting. The Host requests portrait if the
window could not fit two columns even in landscape (`set-layout-direction` in
`HostWindowControls.kt`); a tablet that can fit them follows system rotation.
Fullscreen playback temporarily requests landscape and restores the current
direction on exit, including Android Back. The Host Activity opts out of the
API 36 large-screen orientation overrides; some multi-window modes or vendor
systems can still ignore the request.

`HostWindowPreferences` still reads and writes the layout and direction values of
earlier versions through the origin-, main-frame- and path-scoped window bridge.
The layout ignores them, and normal resizing and rotation never write them.

Changing the layout moves the existing controls and keeps their nodes, listeners,
drafts and selections. Resizing and rotation do not reset playback, queue,
session, login or audience output, and do not rebuild the audience WebView. The
last active workspace maps back to its phone page.

The soft keyboard overlays the window (`adjustNothing`) and the dock stays where
it is; only content and transient messages avoid the keyboard. System bars make
the WebView smaller than the display, so record both when measuring.

## Phone pages

My shows the runtime controls and Bilibili login first and one Settings entry
last. Casting and the external screen are in the **Cast devices** (投屏设备) menu of
the top bar, as in every layout.

Playback keeps the title, the 16:9 picture and the track strip in place and scrolls
only the controls. In a low window the picture gets narrower and stays centred. In a
split window or a short landscape window, where it would become narrower than two
fifths of the page, the page scrolls as a whole and the picture fits between title
and dock.

Sources place their pager below the internally scrolling list and fit complete
rows to the available width and height. Resizing keeps the visible item in range
and retains selections. Search, discovery and source details use Remote's result
pager: swipe horizontally or use the page number and arrows. Swiping a source card
changes pages; long-press selection and source editing keep their own gestures.
See [source management](source-management.md). The layout targets 360 CSS px and
must not overflow at 320 px.

While a Bilibili login QR is waiting, tapping the QR or the signed-out badge
requests a new code; expiry also refreshes it while the account section is open.
Each request replaces the previous login generation and removes its link. The link
opens the same page in the system browser and accepts only the login service's two
HTTPS Bilibili origins (`HostLoginLink.kt`). It disappears when that login ends. An
open browser page does not mean that the account was confirmed; scanning stays
available.

## External screen

Audience output runs in its own Presentation window with the shared fullscreen
renderer. It has no corner buttons: opening the Host's phone access menu shows its
QR panel in the audience's top-right corner, and closing the menu closes it. The
ordered presentation messages own this visibility, so a stale generation or
sequence cannot reopen a dismissed panel.

**Identify** shows the shared numbered page in a small window on each display. It
takes no input, does not dim the Host and closes about three seconds after it
appears. The button stays busy until those windows are gone.

## Player touch controls

With the WebView playback engine, a single tap on the video reveals the native
controls without toggling playback. A double tap plays or pauses; the fullscreen
button enters and leaves fullscreen. Native play buttons and the seekbar keep
their normal actions. Scrubbing a playing song resumes it afterwards; scrubbing a
paused song leaves it paused. Leaving the App pauses the song, and coming back
resumes it if it was playing. The Android native engine has no WebView controls;
the Host's own transport row is shown instead.

## Acceptance

1. Enable system auto-rotation and turn a phone on ordinary Host pages: the window
   stays portrait. Resize a tablet or split window across the two-column boundary
   in both directions. Open a text keyboard: the layout must not oscillate.
2. During playback, enter a search draft, resize several times and rotate.
   Playback must continue with the same media nodes and input contents.
3. From portrait, enter player fullscreen and leave it by its control and by
   Android Back. System rotation must work again afterwards.
4. Tap the video to reveal the controls, drag its seekbar, then double-tap to
   pause and resume. Repeat while paused and in fullscreen.
5. At 360 and 320 CSS px, check Sources at 640, 800 and 1000 CSS px height in
   Chinese, English and Japanese: long-press a card, scroll, change pages, exit
   selection. Compare the native screen capture with the DOM after the layout settles.
6. With an independent display, leave audience playback running and switch Host
   layouts. An emulator display is not an HDMI or mirroring route.

`tests/android_layout.cjs`, `android_portrait_navigation.cjs`,
`android_player_gestures.cjs` and `android_playback_visibility.cjs` run in
`npm run test:frontend`; `android_phone_ui_browser.test.mjs` uses the real Host in
a browser. The `tests/live_android_*` scripts are run by hand: most need the native
Host fixture, a video, an audio file and Chrome as arguments. Those that control a
device (`live_android_layout_device.cjs`, `live_android_presentation.cjs`,
`live_android_remote_exports.cjs`) use only a disposable emulator with a fixed
serial. None of them qualifies a vendor system or a physical display.
