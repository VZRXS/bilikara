# Android adaptive Host layout

Android uses the shared Host page, workspaces and media elements. There is one APK and no
separate tablet page, second player or separate application state.
[Shared Host UI](shared-host-ui.md) describes the layouts and what they have in common,
[AGENTS.md §5](../AGENTS.md#5-ui-rules) the visual rules. This page covers only what is
specific to Android.

## Direction and window

- The Host requests portrait if the window could not fit two columns even in landscape
  (`set-layout-direction` in `HostWindowControls.kt`). Fullscreen playback requests
  landscape for its duration and restores the direction on exit, including Android Back.
- The Host Activity opts out of the API 36 large-screen orientation overrides. Some
  multi-window modes or vendor systems can still ignore the request.
- `HostWindowPreferences` still reads and writes the layout and direction values of
  earlier versions through the origin-, main-frame- and path-scoped window bridge. The
  layout ignores them, and resizing and rotation never write them.
- Resizing and rotation do not reset playback, queue, session, login or audience output,
  and do not rebuild the audience WebView. The last active workspace maps back to its
  phone page.
- The soft keyboard overlays the window (`adjustNothing`). System bars make the WebView
  smaller than the display, so record both when measuring.

## Phone pages

The layout targets 360 CSS px and must not overflow at 320 px. Long-press selection and
source editing keep their own gestures; see [source management](source-management.md).

While a Bilibili login QR is waiting, tapping the QR or the signed-out badge requests a new
code; expiry also refreshes it while the account section is open. Each request replaces the
previous login generation and removes its link. The link opens the same page in the system
browser and accepts only the login service's two HTTPS Bilibili origins
(`HostLoginLink.kt`). It disappears when that login ends. An open browser page does not mean
that the account was confirmed; scanning stays available.

## External screen

Audience output runs in its own Presentation window with the shared fullscreen renderer. It
has no corner buttons: opening the Host's phone access menu shows its QR panel in the
audience's top-right corner, and closing the menu closes it. The ordered presentation
messages own this visibility, so a stale generation or sequence cannot reopen a dismissed
panel.

**Identify** shows the shared numbered page in a small window on each display. It takes no
input, does not dim the Host and closes about three seconds after it appears.

## Player touch controls

With the WebView playback engine, a single tap on the video reveals the native controls
without toggling playback, and a double tap plays or pauses. Scrubbing a playing song resumes
it afterwards; scrubbing a paused song leaves it paused. Leaving the App pauses the song, and
coming back resumes it if it was playing. The Android native engine has no WebView controls;
the Host's own transport row is shown instead.

## Acceptance

1. Enable system auto-rotation and turn a phone on ordinary Host pages: the window stays
   portrait. Resize a tablet or split window across the two-column boundary in both
   directions. Open a text keyboard: the layout must not oscillate.
2. During playback, enter a search draft, resize several times and rotate. Playback must
   continue with the same media nodes and input contents.
3. From portrait, enter player fullscreen and leave it by its control and by Android Back.
   System rotation must work again afterwards.
4. Tap the video to reveal the controls, drag its seekbar, then double-tap to pause and
   resume. Repeat while paused and in fullscreen.
5. At 360 and 320 CSS px, check Sources at 640, 800 and 1000 CSS px height in Chinese,
   English and Japanese: long-press a card, scroll, change pages, exit selection. Compare the
   native screen capture with the DOM after the layout settles.
6. With an independent display, leave audience playback running and switch Host layouts. An
   emulator display is not an HDMI or mirroring route.

`npm run test:frontend` runs the `android_*.cjs` layout, navigation, gesture and visibility
checks; `android_phone_ui_browser.test.mjs` uses the real Host in a browser. The
`tests/live_android_*` scripts are run by hand: most need the native Host fixture, a video, an
audio file and Chrome as arguments. Those that control a device
(`live_android_layout_device.cjs`, `live_android_presentation.cjs`,
`live_android_remote_exports.cjs`) use only a disposable emulator with a fixed serial. None
of them qualifies a vendor system or a physical display.
