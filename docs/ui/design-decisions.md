# UI design decisions and exceptions

bilikara's interface is warm and quiet: a clear type hierarchy, themed surfaces,
rounded controls and one obvious next action.

[AGENTS.md §5](../../AGENTS.md#5-ui-rules) holds the binding rules. This document
gives the reasons: how a role is chosen, why some decisions differ from the platform
guides, and what is still open. [Component ownership](component-ownership.md) names
the files, [shared Host UI](../shared-host-ui.md) says how the surfaces are mounted.

## References

For open questions of style, use Apple first, then Microsoft Fluent and Windows, then
Google Material and Android. Product decisions, real capabilities, accessibility and
safety come before all of them. A style preference is not a prohibition on every
platform, and no guideline proves that a device behaves.

- Apple: [accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility),
  [buttons](https://developer.apple.com/design/human-interface-guidelines/buttons) (hit
  regions apart from visible shapes, 44pt),
  [settings](https://developer.apple.com/design/human-interface-guidelines/settings),
  [branding](https://developer.apple.com/design/human-interface-guidelines/branding),
  [typography](https://developer.apple.com/design/human-interface-guidelines/typography),
  [text fields](https://developer.apple.com/design/human-interface-guidelines/text-fields),
  [lists](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables),
  [tab bars](https://developer.apple.com/design/human-interface-guidelines/tab-bars),
  [materials](https://developer.apple.com/design/human-interface-guidelines/materials),
  [layout](https://developer.apple.com/design/human-interface-guidelines/layout) and
  [Liquid Glass](https://developer.apple.com/documentation/technologyoverviews/adopting-liquid-glass),
  which does not ask for the branded CSS materials to go.
- Microsoft: Fluent 2 [tokens](https://fluent2.microsoft.design/design-tokens),
  [layout](https://fluent2.microsoft.design/layout),
  [button](https://fluent2.microsoft.design/components/web/react/core/button/usage) and
  [field](https://fluent2.microsoft.design/components/web/react/core/field/usage/), and
  [Windows touch](https://learn.microsoft.com/en-us/windows/apps/develop/input/touch-interactions)
  (40epx and 44epx targets, keyboard occlusion).
- Google: Material [buttons](https://developer.android.com/develop/ui/compose/components/button) and
  [transient feedback](https://developer.android.com/develop/ui/compose/components/snackbar), Android
  [touch targets](https://support.google.com/accessibility/android/answer/7101858?hl=en) (48dp
  recommended; a larger target must not overlap its neighbor) and
  [accessibility](https://developer.android.com/guide/topics/ui/accessibility/views/apps-views).
- Web: [CSS UI cursor](https://www.w3.org/TR/css-ui-4/#cursor) (unavailable for actions that
  cannot be accepted, progress for accepted work) and [WCAG 2.2](https://www.w3.org/TR/WCAG22/) AA.

## Action roles and appearance

Priority, surface and shape are chosen independently. Buttons are commands and links
navigate. Selected, expanded, pressed, disabled, loading and focused are states:
their paint never changes the bounds or the alignment of the label.

| Role | Use it when | Examples |
| --- | --- | --- |
| Primary | One action completes or advances the current group. | Save key with a draft in the field, an eligible update, create or rebuild a room, Play now in the queue, Request in history. |
| Neutral filled | A secondary action needs a visible surface. | Copy link, Refresh, both export formats, diagnostics, a routine update check. |
| Outlined | A field action or a dense row needs a clearer edge. | Volume and delay steps and their reset. |
| Accent tint | A selection or a mark needs less weight than a filled accent. | The selected rail target, the row found by the settings search. |
| Plain | Help or a low-emphasis action can rely on its label or icon. | Info buttons, the GitHub link. |
| Destructive | The press loses data or settings, ends a cast connection or closes the public room. | Clear or remove songs, clear the backup, delete local data or cloud records, reset player, Disconnect, Close room. |

- A confirmation has the role of the action that opened it, so a red entry never leads
  to an accent-colored OK. Stopping or cancelling one's own running task is neutral, and
  so is anything that can simply be entered or chosen again, such as the contributor key.
- Close room disconnects every public Remote, so it is destructive; Create and Rebuild
  beside it stay primary.
- Clear backup asks first, because the current song and the request list go with the
  backup. The countdown of its banner waits while the question is open.
- Reset player is a warning action although nothing is deleted: it reloads the song and
  restores the defaults, including 100% volume and unmuting. Its confirmation says so and
  says that queue, history and cache stay.
- Two buttons side by side do not by themselves need an outline or a second emphasis.
  Accent on diagnostics, updates and retries alike would hide which one advances the task.
- CSV and image export are two formats of the same thing and carry equal weight.
- A text button is a square or a pill according to its place, not its importance. The
  larger touch target of a pill is invisible, because a visible one would outweigh the
  content of the row. Links inside prose are exempt from the target rule.

**Contrast exception.** The Light theme keeps its original orange `#d05a3f` with white
text on primary actions. That is about 4.03:1, below the 4.5:1 of WCAG AA. It is an
approved product decision and a known limitation, not a pass. Do not deepen the button,
change the brand accent or enlarge labels to hide it. Dark uses its deep accent `#b24733`
with white on solid controls (about 5.5:1) and keeps `#e06c53` as the brand accent; Blue
uses dark ink on cyan. All other text and controls keep their contrast requirement.

`--accent-deep` is a fill, and unreadable as text on dark surfaces; accent-colored text
uses `--accent-text`. Measure text against rendered pixels: gradients and translucent
layers make computed backgrounds unreliable.

## Brand, settings and text

The Host wordmark is lowercase **bilikara** in the system display face and the main text
color. The repository icon and label follow it in muted text, moved down slightly as one
group, because equal baselines look too high beside the larger wordmark. Android and iOS
show the wordmark only. Developer verification has its own named button and appears only
where the Host's access rules allow it.

Settings uses a 16px gap between desktop sections, 14px in the narrow desktop sheet and
12px between phone groups. Desktop headings stand above their cards; a phone group
contains its heading, so that the narrow page has one surface per group.

- Routine states such as "No key set" and "Sync is off" are muted text at the right of
  the section heading, wrapping when they are long. A prerequisite the user must act on,
  such as signing in, is bold and accent-colored. A failure uses the error wording and
  the danger color. No footer is reserved for a normal state.
- No key value ever appears in status or help text.
- Save becomes available with a nonblank draft, Clear when a key is stored. The field
  keeps its native password input, label and live status.
- Privacy explanations and destructive confirmations stay visible instead of moving into
  a help bubble.
- Requester color and display style form one named block, without another card or divider:
  they describe one thing.

## Host Settings and tools

Casting and the external screen both answer "where does the picture go", so they share
one menu in the top bar, in every layout. Settings holds what is rarely changed. The
player page speaks up only when the output needs attention, because the menu's icon
already shows the normal state.

Runtime settings and phone My hold what people change during a session. Quality and
Hi-Res apply to new downloads and the delay reset at the next song. The default track and
the shortcut to Settings share a row while both fit, and wrap before their touch targets
shrink. Report actions wrap beside the diagnostics heading; the network switch and the
performance recording have rows of their own. Freezing the stage is a reversible comparison
setting beside the manual recording control. Leaving Settings keeps a running recording.

Casting feedback:

- "Not connected" is said once, in the state line. This is no reason to hide waiting,
  recovery, test progress or errors.
- Something that just finished, or a fixed rule behind a choice, is a toast at that
  moment instead of a standing line. A lasting failure stays beside its action with a way
  to recover. A finished search is announced once.
- The check of this machine keeps its running state and its failure beside its button. A
  missing cached song is a neutral prerequisite, not an error. An old result disappears
  when the song or receiver changes; the report keeps it.
- A local preview is not a receiver. The Casting switch shows off and unavailable
  meanwhile, and the interruption and retry labels say that it is a local preview.
- A Remote that scans a code helps the Host; the receiver stays the destination.

The guide-vocal permission on the Host and each Remote's own switch are separate.

A Remote's question about a duplicate request starts on Cancel. A Remote scanner offers
one capture button, import from the gallery and manual entry, and says when live capture
is unavailable.

## In-app Remote on iOS

The [iOS Host guide](../ios-host.md#in-app-remote-and-the-local-host-suspension-contract)
owns the contract. The interface follows from it:

- The Playback toolbar action, its scanner and its confirmation are the ones Android
  uses. The confirmation says that local playback pauses, that casting must be
  disconnected first and that the public room closes. A step that fails stays in the Host
  with its reason; it never looks like success.
- Return to Host and Reload are native controls outside the peer page, inside the safe
  area, with at least 44pt targets and the existing text action style, without a new
  capsule or shadow. Loading and failure stand beside them. An expired invitation
  disables Reload, never Return.
- Cancel stays available while playback shuts down. A return that is not yet confirmed
  keeps the Host paused, and the same toolbar action retries the recovery instead of
  starting another session.

## Media lists and contextual actions

The current row has a neutral surface and a thin accent outline; its play state and its
own Skip say why it is active. An accent-colored title or a raised card would add noise,
and the list would clip its shadow. Its title has the scale and the color of the waiting
songs, and Rate uses the neutral control fill.

A cover keeps its place before it loads. Row spacing belongs to the row's padding,
metadata spacing to its inner gap. History has no covers or numbers: there, time and
count matter.

A requester's color [follows the session member](../shared-host-ui.md#desktop-refinements-and-appearance).
There are eight tones, so two people can share one: the name is always visible, and
status colors stay reserved for status. A tag hides the word "requester" visually and
keeps it for assistive technology; an empty name shows nothing. Another tab of the same
origin follows a change of color or style without rebuilding rows.

The row menu is a horizontal group beside its ellipsis, because its few actions fit one
line; it wraps when a translation needs more room and never changes the row's height.
Each menu has one primary action. Up, Down and priority request are neutral, and Remove
uses the shared trash glyph in the danger color.

A supplementary part keeps its label in place while its availability changes. An action
that cannot be accepted is disabled with a reason and the unavailable cursor. A submitted,
queued or downloading part is busy and explains its own state; the other parts use the
unavailable look until it settles.

## Statistics of the account

`static/play-stats.js` owns the two scopes of the Host's statistics, This account and This device. They
overlap and are never added together.

- **Which one opens.** The account when it can be read, or else this device with the reason. This account
  stays selectable then and shows only that reason, without a request and never a zero. Signed out, the
  sheet is the plain device report, and only the help behind its title says how to see an account. An
  expired sign-in is not signed out: the choice stays, with its reason.
- **Taking its place later.** An account that could not be read when the sheet opened takes its place by
  itself once it can be, with a word to screen readers: once per opening, and never after the reader has
  chosen a scope or range or has slid or scrolled the cards.
- **What the note says.** Only plays after signing in are included, when the account last synced, what is
  still to be sent, the limit of 10,000 plays and unfinished deletions. Sessions cannot be counted for an
  account. On a phone the note is the help behind the title, and the sheet keeps one short line only while
  records are restored or deleted, the identity is in conflict or sync fails. There the scope takes one
  row, the period and the singer pill another, so that the five cards need no scrolling at 360×740.
- **Which reply counts.** Only one whose two revisions equal the snapshot's. A changed `access_revision`
  removes cards, names and the filter at once; a changed `account_revision` reads again, and does the same
  first while records are being deleted. Other changes keep the cards, the place and focus until the new
  ones are read; a read of more than a second says so. A deletion sent by this page hides the account
  before any snapshot tells of it. A refused read clears the cards, fetches the snapshot once and is never
  repeated with an outdated mark.
- **Names.** A song without a known name shows its BV id. The sheet asks `/api/stats/song-display` for the
  names on its cards, one question at a time, never two within a second and no sooner than the Host says,
  and repeats only what is still pending. Names, uploader and cover change in place. A refused list is not
  sent again: the records are read once more, only another ranking is asked about, and a second refusal
  ends it. A cover that does not load gives way to the drawn one.

## Exceptions and open questions

| ID | Decision | Open |
| --- | --- | --- |
| UI-E01 | The 44px/16px baseline, 14px group corners, 16px card corners, 18px floating panels and pills by role stay. There is no general change to 48px or to capsules. | Effective targets need measurements on each platform, including spacing and overlap, before any change. |
| UI-E02 | The branded CSS blur, translucency, shadows and the three themes stay. They are bilikara's own effects. | Readability or performance changes need evidence and comparison pictures. |
| UI-E03 | Only the native iOS tab bar is system Liquid Glass. The Web dock is a fallback, never a second imitation. | Selection, modal blocking, edge Back and accessibility on supported and older devices. |
| UI-E04 | Primary sections change only by their tabs, so a drag in a list cannot leave the page. | Physical gestures and accessibility on devices. |
| UI-E05 | Information density, text labels, mounted media, drafts, list state and busy guards stay. A small shape is no permission for a small target. | Touch, mouse, keyboard and assistive input, each apart from the window width. |
| UI-E06 | Quality and downloader on iOS are the original HTML selects with the system picker, whose material belongs to the system. | Opening, choosing, cancelling, VoiceOver and text scaling on a device. |

A build floor or a screenshot is no claim of device support.

## Checking visual changes

- Measure targets as rectangles, including extensions and neighbors. CSS pixels are not a
  physical measurement.
- Look at Chinese, English and Japanese, 200% text, keyboard and focus changes, widths of
  320, 375, 393 and 430px, short heights, tablets, desktop and all three themes.
- Contrast is 4.5:1 for ordinary text and 3:1 for large text and essential shapes.
- Check visible focus, names and order for screen readers, reduced motion, high contrast
  and reduced transparency. Emulating a media query in a browser is software evidence;
  UIKit, Android and Windows need their own checks.
- State which shared components and tokens a change reuses, which platform exception it
  makes and what is left for devices. Similar small pictures are not a design review.
