# UI design decisions and exceptions

bilikara's interface is warm and quiet: a clear type hierarchy, themed surfaces,
rounded controls, and one obvious next action.

[AGENTS.md §5](../../AGENTS.md#5-ui-rules) holds the binding rules: sizes, control
roles, layout and gestures. This document adds what those rules do not say: how a
role is chosen, why some decisions differ from the platform guides, and what is
still open. [Component ownership](component-ownership.md) names the files and
[shared Host UI](../shared-host-ui.md) describes how the surfaces are mounted.

## References

For open questions of style, use the Apple guidelines first, then Microsoft
Fluent and Windows, then Google Material and Android. Product decisions, real
capabilities, accessibility and safety come before all of them. A style
preference is not a cross-platform prohibition, and neither a guideline nor a
source review proves that a device behaves.

| Source | Used for |
| --- | --- |
| Apple [accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility) and [buttons](https://developer.apple.com/design/human-interface-guidelines/buttons) | Hit regions apart from visible shapes; the 44pt iOS target. |
| Apple [settings](https://developer.apple.com/design/human-interface-guidelines/settings) | Rare preferences in Settings, frequent controls beside their task. |
| Apple [branding](https://developer.apple.com/design/human-interface-guidelines/branding), [typography](https://developer.apple.com/design/human-interface-guidelines/typography) and [text fields](https://developer.apple.com/design/human-interface-guidelines/text-fields) | A wordmark that stays behind the task, legible levels, labels tied to fields. |
| Apple [lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables) | Rows grouped by task, with row actions that are easy to find. |
| Apple [tab bars](https://developer.apple.com/design/human-interface-guidelines/tab-bars), [materials](https://developer.apple.com/design/human-interface-guidelines/materials), [layout](https://developer.apple.com/design/human-interface-guidelines/layout) and [Liquid Glass](https://developer.apple.com/documentation/technologyoverviews/adopting-liquid-glass) | Section identity, native presentation and system adaptation. They do not ask for the branded CSS materials to go. |
| Fluent 2 [tokens](https://fluent2.microsoft.design/design-tokens), [layout](https://fluent2.microsoft.design/layout), [button](https://fluent2.microsoft.design/components/web/react/core/button/usage) and [field](https://fluent2.microsoft.design/components/web/react/core/field/usage/) | Semantic tokens, grouping by proximity, links for navigation, help and validation beside their field. |
| Material [buttons](https://developer.android.com/develop/ui/compose/components/button) and [transient feedback](https://developer.android.com/develop/ui/compose/components/snackbar) | Emphasis by action; short feedback for finished actions, lasting state beside its control. |
| [Windows touch](https://learn.microsoft.com/en-us/windows/apps/develop/input/touch-interactions) | 40epx and 44epx targets, keyboard occlusion. |
| Android [touch targets](https://support.google.com/accessibility/android/answer/7101858?hl=en) and [accessibility](https://developer.android.com/guide/topics/ui/accessibility/views/apps-views) | The recommended 48dp target; a larger target must not overlap its neighbor. |
| [CSS UI cursor](https://www.w3.org/TR/css-ui-4/#cursor) | The unavailable cursor for actions that cannot be accepted, progress for accepted work. |
| [WCAG 2.2](https://www.w3.org/TR/WCAG22/) | AA contrast, text resizing, focus and access without gestures. |

## Action roles and appearance

Priority, surface and shape are chosen independently. Buttons are commands and
links navigate. Selected, expanded, pressed, disabled, loading and focused are
states: their paint never changes the bounds or the alignment of the label.

| Role | Use it when | Examples |
| --- | --- | --- |
| Primary | One action completes or advances the current group. | Save key with a draft in the field, an eligible update, create or rebuild a room, Play now in the queue, Request in history. |
| Neutral filled | A secondary action needs a visible surface. | Copy link, Refresh, both export formats, diagnostics, a routine update check. |
| Outlined | A field action or a dense row needs a clearer edge. | Volume and delay steps and their reset, stacked export selects. |
| Accent tint | A selection or a mark needs less weight than a filled accent. | The selected rail target, the row found by the settings search. |
| Plain | Help or a low-emphasis action can rely on its label or icon. | Info buttons, the GitHub link. |
| Destructive | The press loses data or settings, ends a cast connection or closes the public room. | Clear or remove songs, clear the backup, delete local data or cloud records, reset player, Disconnect, Close room. |

- A confirmation has the role of the action that opened it, so a red entry never
  leads to an accent-colored OK. Stopping or cancelling one's own running task is
  neutral, and so is anything that can simply be entered or chosen again.
- Close room disconnects every public Remote, so it is destructive while Create and
  Rebuild beside it stay primary. Its size does not change.
- Clear backup asks first, because the current song and the request list go with
  the backup. The countdown of its banner waits while the question is open.
- Two buttons side by side do not by themselves need an outline or a second
  emphasis. Accent on diagnostics, updates and retries alike would hide which of
  them advances the task.
- Clearing the contributor key is a neutral action, because the key can be
  entered again. Reset player is a warning action although nothing is deleted: it
  reloads the song and restores the defaults, including 100% volume and unmuting.
  Its confirmation says so and says that queue, history and cache stay.
- CSV and image export are two formats of the same thing, so they carry equal
  weight.
- A text button is a square or a pill according to its place, not its importance.
  The pill keeps rows compact; its larger touch target is invisible, because a
  visible one would outweigh the content of the row. Links inside prose are exempt
  from the target rule.

**Contrast exception.** The Light theme keeps its original orange `#d05a3f` with
white text on primary actions. That is about 4.03:1, below the 4.5:1 that WCAG AA
asks for ordinary text. It is an approved product decision and a known limitation,
not a pass. Do not deepen the button, change the brand accent or enlarge labels to
hide it. Dark uses its deep accent `#b24733` with white on solid controls (about
5.5:1) and keeps `#e06c53` as the brand accent; Blue uses dark ink on cyan.
All other text and controls keep their contrast requirement.

`--accent-deep` is a fill, and unreadable as text on dark surfaces; accent-colored
text uses `--accent-text`. Measure text against rendered pixels: gradients and
translucent layers make computed backgrounds unreliable.

## Brand, settings and text

The Host wordmark is lowercase **bilikara** in the system display face and the
main text color. The repository icon and label follow it in muted text, moved down
slightly as one group, because equal baselines look too high beside the larger
wordmark; judge it by the visible glyphs, with the full label and with the icon
alone. The icon keeps the link's name when the label collapses. Android and iOS
show the wordmark only. Developer verification has its own named button and
appears only where the Host's access rules allow it.

Settings uses a 16px gap between desktop sections, 14px in the narrow desktop
sheet and 12px between phone groups. Desktop headings stand above their cards; a
phone group contains its heading, so that the narrow page has one surface per
group. Hidden content takes no track.

- Routine states such as "No key set" and "Sync is off" are muted text at the right
  of the section heading, wrapping when they are long. A prerequisite the user must
  act on, such as signing in, is bold and accent-colored. A failure uses the error
  wording and the danger color.
- There is no footer reserved for a normal state, and no key value ever appears in
  status or help text.
- Save becomes available with a nonblank draft, Clear when a key is stored. The
  field keeps its native password input, label and live status.
- Privacy explanations and destructive confirmations stay visible instead of moving
  into a help bubble.
- Requester color and display style form one named block of two rows on both
  clients, without another card or divider: they describe one thing.

## Host Settings and tools

Casting and the external screen both answer "where does the picture go", so they
share one menu in the top bar, at one place in every layout. Settings holds what is
rarely changed. There is no separate tools page and no second controller for either
place. The player page speaks up only when the output needs attention, because the
menu's icon already shows the normal state.

Runtime settings and phone My hold what people change during a session. The engine,
the downloader and the automatic delay reset are in Settings, with a shortcut from
the runtime settings. Quality and Hi-Res apply to new downloads and the delay reset
at the next song; moving a field must not add a second controller for it. The
default track and the shortcut share a row while both fit, and wrap before their
touch targets shrink.

Maintenance stays one card with local headings. Report actions wrap beside the
diagnostics heading; the network switch and the performance recording have their own
rows, and a control the platform does not offer leaves no empty row. Freezing the
stage is a reversible comparison setting beside the manual recording control.
Leaving Settings keeps a running recording.

Casting feedback:

- The state line says one thing: what the output does, or else the connection.
  "Not connected" is not repeated elsewhere. This is no reason to hide waiting,
  recovery, test progress or errors.
- Something that just finished, or a fixed rule behind a choice, is a toast at that
  moment instead of a standing line. A lasting failure stays beside its action with
  a way to recover. A finished search is announced once.
- The check of this machine keeps its running state and its failure beside its
  button. A missing cached song is a neutral prerequisite, not an error. An old
  result disappears when the song or receiver changes; the report keeps it.
- A local preview is not a receiver. The Casting switch shows off and unavailable
  meanwhile, and the interruption and retry labels say that it is a local preview.
- A Remote that scans a code helps the Host; the receiver stays the destination.
  Only the active assistance session offers cancellation or approval.

The guide-vocal permission is a switch without an On/Off caption. Saving and errors
keep their own message. The permission and each Remote's own switch are separate.
In the Remote drawer the short alignment state stands beside the delay
compensation, while longer notices keep their own line.

In the phone-access menu, Copy link and Refresh stand together. The hint for the
mobile app is plain text in its own row below; only its help button is active.
Previews and read-only cards leave both out.

A Remote's question about a duplicate request is a dialog that starts on Cancel;
only Confirm repeats the original selection. A Remote scanner offers one capture
button, import from the gallery and manual entry, and says when live capture is
unavailable.

## In-app Remote on iOS

The [iOS Host guide](../ios-host.md#in-app-remote-and-the-local-host-suspension-contract)
owns the contract. The interface follows from it:

- The Playback toolbar action, its scanner and its confirmation are the ones
  Android uses. The confirmation says that local playback pauses, that casting must
  be disconnected first and that the public room closes. A step that fails stays in
  the Host with its reason; it never looks like success.
- Return to Host and Reload are native controls outside the peer page, inside the
  safe area, with at least 44pt targets and system appearance. They use the
  existing text action style, without a new capsule or shadow. Loading and failure
  stand beside them. An expired invitation disables Reload, never Return.
- Cancel stays available while playback shuts down. A return that is not yet
  confirmed keeps the Host paused, and the same toolbar action retries the recovery
  instead of starting another session.

## Media lists and contextual actions

Current and waiting songs share one title scale and the main text color. The
current row has a neutral surface and a thin accent outline; its play state and its
own Skip say why it is active. An accent-colored title or a raised card would add
noise, and the list would clip its shadow. Rate uses the neutral control fill on
that surface.

Number, cover and text keep one alignment between current and waiting rows, and a
cover keeps its place before it loads. Row spacing belongs to the row's padding,
metadata spacing to its inner gap. History shares titles and requester names but has
no covers or numbers: there, time and count matter.

A requester's color [follows the session member](../shared-host-ui.md#desktop-refinements-and-appearance).
There are eight tones, so two people can share one: the name is always visible, and
status colors stay reserved for status. A tag hides the word "requester" visually and keeps it for assistive
technology; an empty name shows nothing. Color and style are choices of this
browser: another tab of the same origin follows them without rebuilding rows, and
another browser or the public Remote has its own.

The row menu is a horizontal group beside its ellipsis, because its few actions fit
one line; it wraps when a translation needs more room and never changes the row's
height. Each menu has one primary action. Up, Down and priority request are neutral,
and Remove uses the shared trash glyph in the danger color.

A supplementary part keeps its label in place while its availability changes. An
action that cannot be accepted is disabled with a reason and the unavailable cursor.
A submitted, queued or downloading part is busy, with progress and an explanation of
its own state; the other parts use the unavailable look until it settles.

## Exceptions and open questions

| ID | Decision | Open |
| --- | --- | --- |
| UI-E01 | The 44px/16px baseline, 14px group corners, 16px card corners, 18px floating panels and pills by role stay. There is no general change to 48px or to capsules. | Effective targets need measurements on each platform, including spacing and overlap, before any change. |
| UI-E02 | The branded CSS blur, translucency, shadows and the three themes stay. They are bilikara's own effects. | Readability or performance changes need evidence and comparison pictures. |
| UI-E03 | Only the native iOS tab bar is system Liquid Glass. The Web dock is a fallback, never a second imitation. | Selection, modal blocking, edge Back and accessibility on supported and older devices. |
| UI-E04 | Primary sections change only by their tabs. Swipes inside a section never cross that border, so a drag in a list cannot leave the page. | Physical gestures and accessibility on devices. |
| UI-E05 | Information density, text labels, mounted media, drafts, list state and busy guards stay. A small shape is no permission for a small target. | Touch, mouse, keyboard and assistive input, each apart from the window width. |
| UI-E06 | Quality and downloader on iOS are the original HTML selects with the system picker, whose material belongs to the system. | Opening, choosing, cancelling, VoiceOver and text scaling on a device. |

The iOS deployment floor and the compatibility adapters are described in the
[iOS Host guide](../ios-host.md). A build floor or a screenshot is no claim of device
support.

## Checking visual changes

- Measure targets as rectangles, including extensions and neighbors: 44pt on iOS,
  48dp recommended on Android, the Windows values above. CSS pixels are not a
  physical measurement.
- Look at Chinese, English and Japanese, 200% text, keyboard and focus changes,
  widths of 320, 375, 393 and 430px, short heights, tablets, desktop and all three
  themes. Important content must stay readable and reachable.
- Contrast is generally 4.5:1 for ordinary text and 3:1 for large text and essential
  shapes.
- Check visible focus, names and order for screen readers, reduced motion, high
  contrast and reduced transparency. Emulating a media query in a browser is
  software evidence; UIKit, Android and Windows need their own checks.
- State which shared components and tokens a change reuses, which platform
  exception it makes and what is left for devices. Small reference pictures need
  a person's eye; similarity alone is not a design review. Evidence of single runs,
  notes and plans stay outside the repository.
