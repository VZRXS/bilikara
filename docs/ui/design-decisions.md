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
| Neutral filled | An action of the page, the form or the dialog, or of one row, that is not the primary one. | Copy link, Refresh, both export formats, diagnostics, a routine update check. |
| Outlined | The press changes the value beside it: the button is a key of that number field and shares its edge. | Steps of volume, delay and pitch, their reset, the lock, mute. |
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
- Outline, square and pill answer different questions, so they are not alternatives of
  taste: an outline says "this changes the number here", a pill "this belongs to the text
  of this row", a filled square "this carries out something". A button that seems to fit
  two of them stands in the wrong place; move it before you invent a style.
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
one menu in the top bar, in every layout. Which screen it is, is a detail of the second
one: the list folds away behind a chevron at the end of its row, or it would look like a
third way beside the two. Settings holds what is rarely changed. The
player page says nothing about the output: the menu's icon shows the state and the menu
explains it. A failure or a receiver that went away is one toast, because nobody has the
menu open while singing.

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

## Local videos

With [version 1](../local-video-api.md) the local search tab shows devices first. Each device opens
its own list. Only the owner sees Manage. A query at the top searches all visible sources. Compact
cards keep two title lines and show the source and duration or size. Unsupported videos stay visible.
Details show only known facts and use the same two request actions as a link.

Quick Request keeps the link draft while a file is selected. The requester confirms a transfer over
1 GB, including a song on somebody else's device. The sender can cancel from the Request page.
The ordinary queue shows progress, a localized failure and a retry when it can help. Rate follows
the same rule as for YouTube, so the previous song can still be rated.

## Statistics of the account

- While scoped statistics (`capabilities.stats_v2`) are off, a Host whose snapshot carries
  `capabilities.account_history` offers This account beside This device in the statistics sheet; a Remote
  never does and keeps the device report. `static/play-stats.js` owns both. The sheet opens on the account
  when it can be read, or else on this device with the reason; This account stays selectable and then shows
  only that reason, without a request and never a zero. Signed out, the sheet is the plain device report and
  only the help behind its title says how to see an account; an expired sign-in is not signed out and keeps
  the choice with its reason.
- An account that could not be read when the sheet opened takes its place by itself once it can be, with a
  word to screen readers: once per opening, and never after the reader has chosen a scope or range or slid or
  scrolled the cards. An account that scoped statistics had to leave because its records are being deleted
  returns in the same way, once every deletion has ended and only to the same Host and sign-in; signing out, a
  conflict or another account ends that wait.
- Its note says that only plays recorded after signing in are included, when it last synced and what is still
  to be sent, never that the records are in the cloud, and names the 10,000-play limit and unfinished
  deletions. The two scopes overlap and are never added together.
- A reply is shown only while both of its revisions equal the snapshot's; a changed `access_revision` removes
  cards, names and the filter at once, a changed `account_revision` reads again and does the same first while
  records are being deleted. Other changes keep the cards and their place while the successors are read; a
  read that takes more than a second says so in the note, and after five replies in a row for other records
  the cards give way to a word and a retry. The sheet keeps reading by itself behind that word, at growing
  intervals of at most eight seconds, until a reply fits or the sheet closes. A deletion or clearing sent by
  this page hides the account at once, before any snapshot tells of it. `access_changed` clears, fetches the
  Host's snapshot once and reads again only with a new mark. Sessions cannot be counted and say so.
- A song without a name shows its BV id at once; the Host's own sheet then asks `/api/stats/song-display` for
  the names on its cards, one question at a time, never two within a second and no sooner than the Host says,
  and repeats only what the Host still calls pending, each song at its own time, which reading the summary
  again does not shorten. Names, uploader and cover change in place: the cards, focus and scroll position
  stay. A refused list (400) is never sent again: the summary is read once more per opening, only another
  ranking is asked about, and a second refusal ends the questions. A reply for another account, filter, mark
  or a closed sheet is dropped, and a cover that does not load gives way to the drawn one.
- `unsupported` is an upgraded library at a sync address that is not on the Host's list. It is no failure and
  not the state before a service opens: a library that is not upgraded syncs as before. The words say that the
  songs are still recorded here and upload once the statistics can be used, in Settings and in the sheet, and
  in one short line on a phone. They blame no server and promise no date.
- A press or Escape in a dialog above the inline statistics sheet belongs to that dialog alone and leaves the
  sheet open.
- The device scope stays the device report, with its own requests and timing.

### Scoped statistics

- Scoped statistics (this session, or the shared account with a period and a profile) appear only while the
  snapshot carries `capabilities.stats_v2`; otherwise the statistics sheet and its requests stay the device
  report. `static/play-stats.js` owns this for Host, LAN and public Remote. The Host offers its account, this
  session and this device, and opens on its account or, without a readable one, on this device with the
  reason; an account that cannot be read stays selectable and shows that reason in its place, and a Host
  without a sign-in offers this session and this device alone, with the same help. The top-five board belongs
  to scoped statistics alone; the device scope keeps the device report's request, cards and refresh timing. A
  Remote offers this session and a shared account, never the device, and opens on this session.
- Whatever the statistics, the controls, notes and help keep one layout. On a phone the scope takes one row,
  the period and the singer pill another; what the scopes hold and the facts of the account are the help
  behind the title, and the sheet itself keeps only short lines for what is wrong now. The desktop writes all
  of it under the controls. A first Escape closes that help, the second one the sheet.
- Loading, changed records, disconnection, missing permission and unavailability each have a named state
  chosen only from the Host's own error codes. A metric that could not be computed says so and never shows
  zero. Old account records are counted and marked on the Host only: with them the total is cumulative, not
  synced; a capped or partly hidden set never reads as none.
- Revocation, an account switch or a lost connection removes account cards, profile names and the filter
  before the next read, also from a sheet that is still closing; a late reply never returns them.
- Only the Host names why its account is unavailable: sync turned off or an identity in conflict first, then
  `user_sync.stats_v2_status`. The grant in the capability goes before any of these words. `deleting` does not
  tell one person's records from the whole account, so the words fit both; `blocked` points to Restore from
  cloud, which checks again.
- `stats_v2_paused_until` ahead of now means that the day's writes are used up: one plain line in Settings,
  the records dialog and beside the account, never a failure, with that time on this device's clock; it leaves
  by itself then. While a deletion hides the account, the line says instead that the deletion was taken, by
  when it goes on and that the account returns after it; in the statistics it is the reason itself, said once.
  `stats_v2_storage_full`, a service without room for new songs, takes the same line and comes first, except
  before a deletion that waits; it asks nobody to delete, and names and deletions go on. None of them redraws
  a workspace.
- After a refused outdated read (409) the Host's sheet drops the cards, fetches its snapshot and reads with
  the new mark. Marks that the snapshot confirms unchanged are read again a few times, ever later, because the
  Host also refuses for changes no mark shows; without a snapshot nothing is sent again. A Remote waits for
  the pushed snapshot and reads again at the same growing intervals.
- `session_revision` and `account_revision` are opaque marks of the shown data, compared for equality only: an
  open sheet reads again when its own mark changes, close changes share one read, and a closed sheet never
  reads. Once a Host has sent them, an account without both valid marks is not readable and clears at once;
  another `state_epoch` clears it too. An account reply older than the current mark is discarded and read
  again at growing intervals.
- After a disconnection a Remote's account returns only with a snapshot of the new connection, never with the
  state the public transport repeats; the queue and playback keep showing that state. A sheet opened while
  disconnected says so and reads once on return.
- Both clients leave `stats_v2` out of their render comparison, so it never redraws a workspace. A song
  without a title shows its BV id.
- The Rust Host owns `POST /api/stats/song-display` for visible account rankings and its disposable public
  metadata cache `cache/.stats-song-display.json`. Only Host pages request missing titles, and update cards in
  place.
- No star or moon of a poster lies on its text: a star stands in the corner of the padding, the night sky in
  the cell of the clock, and what has no such place is hidden.

### Account records

- With `capabilities.stats_v2` the account records dialog (`static/user-sync.js`) lists every singer once:
  those of the merged account through `stats_rename` and `stats_erase`, and whoever is only in the older
  records through the v1 actions. A deletion there is one thing for the reader: its older half has no words of
  its own.
- Several deletions wait for each other: the list keeps everybody, marks who is being deleted or waits, and
  lets others be deleted while renaming pauses; only clearing replaces the list with a word. An open question
  stays when the list changes and sends the handle of its own list. Namesakes who share older songs show only
  their own number, and what they share in a line of its own and in the question.
- What became of deletions is told once, after the last one and from a readable list of the same Host run and
  account: who is still in it, by `profiles[].ref` and never by name, was not deleted, and everyone of them is
  named; who is gone was deleted only if the Host had taken that deletion on, by its answer or a mark in the
  list, because a new singer can also become one with a namesake. The Host gives the reason of one refusal
  alone; none is made up for the others. Without that list or mark the page only says that it cannot tell.
- A lost answer is looked up, not called a failure. A refusal names whose deletion it was, and an unknown
  number of songs is left out, never zero. Never promise that a deletion succeeds; say that new performances
  are recorded again.
- Settings then also carries the switch that lets Remotes read the account, which only shows what the Host
  says and is off after a restart, another sign-in or a deletion; a note that sync records every singer; and a
  refused deletion until the Host takes it back. Without the capability the dialog and Settings are unchanged.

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
