# Ember Loam 01g in the M0a desktop

The [frozen design](../mockups/rust-app/01g-ember-loam.html) defines the target.
The [M0a runbook](README.md) covers qualification. These captures use GPUI's
headless wgpu renderer and Cosmic Text at scale 1. Each comparison places
the amended 01g browser capture on the left and GPUI on the right, at native
resolution. The initial pointer is over Theo's follow-up. The two other
captures put it over the title-bar switcher.

| State | GPUI at 1440 × 900 | Side by side at 2880 × 900 |
| --- | --- | --- |
| Initial | [Chat and roadmap](../mockups/rust-app/shots/gpui-01g-initial.png) | [Compare initial](../mockups/rust-app/shots/gpui-01g-initial-comparison.png) |
| Server switcher | [Open menu](../mockups/rust-app/shots/gpui-01g-switcher.png) | [Compare switcher](../mockups/rust-app/shots/gpui-01g-switcher-comparison.png) |
| Show server list | [Server column](../mockups/rust-app/shots/gpui-01g-server-list.png) | [Compare server list](../mockups/rust-app/shots/gpui-01g-server-list-comparison.png) |

Live Design has one more state, from a scripted connection:
[the message menu](../mockups/rust-app/shots/gpui-m0b-message-menu.png),
beside the [01g menu](../mockups/rust-app/shots/01g-message-menu.png). The
01g shot is a keyboard open with its ring. The GPUI capture opens without
keyboard input, so it has none.

## Owner-approved amendments of 17 December 2026

- The 32 px close slot contains a 28 × 28 px target with a 4 px inset.
  The × stays 12 px. Liv Chen’s visible and accessible status is Away.
  Both directories put presence only in the accessible name. Mira, Theo
  and Nina are Online. Theo’s accessible name lists Online before the
  unread count. Eli Rowan’s account button also uses Online.
  The `AWAY` token retains the amber crescent’s `#f5c565` fill.
- Enabled history buttons use muted ink. Disabled history buttons, empty
  Send and unavailable formatting buttons use `CONTROL` (`#878791`).
- The browser starts in Editing. Append `?readonly` to the 01g URL to see
  the shell’s Read only state. Undo, Redo and the other six formatting
  buttons expose disabled state and no activation. The group and each button
  explain “Read only. Editing isn't available for this document.”
  Insert link makes no announcement. Mod+K opens Jump from the paper
  and toolbar even with selected text. Both tasks are disabled and skip Tab.
- Formatting has one Tab stop per view. Left and Right wrap through the
  controls, including disabled buttons. Home and End reach the edges.
  In Read only, Tab returns to the last visited button, starting at Undo.
  GPUI supports read-only documents. Only 01g offers Editing.
  A future Rust Editing mode must implement and test re-entry that skips
  disabled Redo and restores the last enabled item. Message actions and the
  composer retain separate stops because neither has a toolbar role in 01g.

## Visible differences

- **Text and artwork.** Glyph hinting, character widths, weight and baseline
  differ across the frame. Utility icons differ in stroke, scale and inset.
  The logo is taller. Rasterized avatars, emoji, the valley and diagonal
  paper edges have more visible pixel steps. The PDF thumbnail shows a
  different crop of the valley.
- **Chrome and rail.** The server name, chevron, shortcut and window controls
  shift by a few pixels. The switcher has a squarer hover background. The
  rail notches, badge offsets, meeting time, waveform and call control
  spacing differ slightly. Presence dots sit farther inside the portraits.
  In the optional server column the badges sit slightly differently.
- **Switcher.** 01g opens with a ring on the selected row. The GPUI capture
  opens without keyboard input, so it has none. The check, badge,
  separators, join row and footer sit at slightly different offsets. The
  panel extends about eight pixels lower, mostly because the Jump row is
  44 px against 01g's 36 px. The shadow and corner antialiasing differ.
- **Palette and account.** The palette is 600 px wide, starts 72 px down
  and centres beside the rail. Its 48 px query field, group headings,
  36 px options and ruled footer use the reference insets. The shell omits
  the inline Search hint, option icons, portraits, badges, meta text and
  keycap styling, so the footer reads as one line. The 288 px account panel
  includes Eli's portrait, name and status action at the reference inset.
  Other rows omit status dots, device names, some icons, separators and the
  Settings shortcut, so the panel is shorter. The server-list preference
  displays On or Off in place of a graphical switch.
- **Strips and directory.** Fixed tab widths shift some boundaries and the
  truncation point of the long Notes title. Theo's tab and DM portraits,
  online dots, directory disclosure arrows, plus buttons and counts have
  different insets. The divider's one-pixel stroke sits to the left of the
  browser stroke. The channel title, members and call timer have different
  gaps. Audio and typing indicators are static.
- **Timeline.** The date, avatars, row baselines, replies, New rule and
  reaction chips differ by several pixels. The PDF slip has a different
  corner radius and download inset. The mention has square highlighting.
  One seeded row represents
  both of Theo's lines, so hover shades both. The action strip sits slightly
  higher and the connector has a slightly different bend, endpoint rings
  and divider crossing. The empty focused composer shows a caret, with
  different placeholder inset and ring thickness.
- **Roadmap.** The header portraits, Share button and comments move left.
  Formatting controls have slightly different gaps. The
  read-only fixture shows a lock and Read only in place of Editing. It omits
  Nina's live cursor, name tag and date highlight. The cover height, fold,
  byline, paragraph wrap, highlighted phrase and selection edges differ.
  Table columns, owner avatars, checkbox corners, task spacing and footer
  controls shift slightly. The server-list capture has a slightly different
  vertical offset below the cover.

## Interaction coverage

The [focus sequence](crates/ui-gpui/fixtures/focus.txt),
[control manifest](crates/ui-gpui/fixtures/controls.txt) and
[reader protocol](crates/ui-gpui/fixtures/reader.md) describe the scripted
states. The [shell tests](crates/ui-gpui/src/tests/ember.rs) supplement the
[611-step replay](crates/ui-gpui/fixtures/trace.txt) and 20 marked-text cases.
The replay runs 100 focus and divider cycles, then eight toolbar and pane
steps followed by tab selection, reorder and close.
All state here is synthetic. A reader pass, a physical IME pass and the
300-second presentation gate require the reference machines.

| Rule | Implemented in the shell | Remaining work and reason |
| --- | --- | --- |
| I-1 | Focus-in and pointer capture select the pane, rail tile, strip and label. The splitter is independent. | Native announcements need reader testing. The paper selection is a visual sample. |
| I-2 | Jump shortcuts and focus return from a field, tab or menu. | Selection ownership and link routing require an editable document. |
| I-3 | The palette’s Insert link result returns focus. The read-only toolbar disables the action. | Link editing and validation require rich text. The composer is a single-line input. |
| I-4 | Server, account, composer and tab menus with checked states, wrapping arrows, Home, End, type-ahead, Escape, a second click on the button and window deactivation. | Status, devices, settings, sign-out and joining servers are fixture entries. Real OS transitions and pointer dismissal still need platform tests. |
| I-5 | One Add to message menu, with focus return. | Upload, Drive sharing and recording require media and transport. |
| I-6 | Jump and New tab, groups, filtering, modal keyboard routing, mode switches, search transition, tab reuse and creation, history and committed text drafts. | Asynchronous loading, read tracking, search results, rich drafts and durable state need product data and storage. The shell does in-place navigation within Chat. |
| I-7 | Tab cycling, platform alternatives, visible numbers and final logical tab. | Layout-specific scancodes and remapping need the native shortcut registry. |
| I-8 | Feature selection follows focus and looks through folded tabs. Modified and middle clicks can create views. | The server has fixture destinations and no durable last-used feature history. |
| I-9 | Chat owns its directory, filter, visibility preference, overlay and 520 px conversation boundary. | Filter and disclosure state are local to each tab. Restart persistence and the full narrow overlay focus matrix remain open. |
| I-10 | Three actions per seeded row, hover and focus reveal, virtual scrolling. In live Design, More actions and Alt+click offer [Mark unread](../mockups/rust-app/DESIGN-AUDIT.md#mark-unread-on-a-message-23-december-2026). Seeded fixture conversations have no read state, so their More actions button still does nothing. | Dynamic lane placement at clipped edges needs variable media and font tests. React and Reply have no transport. Read state is in memory only. A window manager that takes Alt+click leaves the menu as the route. |
| I-11 | Reserved close slots, All tabs, folded active tab reveal and logical cycling. | Rebound accessible shortcuts require a registry. Focus after closing beside folded tabs needs more edge cases. |
| I-12 | GPU path between painted adjacent endpoints, clipping and hover or focus rings. | Only the seeded Chat-to-Drive direction is wired. The connector hides during drag and any popup. Reversed or missing views and partial occlusion need a general anchor resolver. |
| I-13 | Input height and padding clicks focus the composer. | Physical selection and IME geometry remain part of native qualification. |
| I-14 | Up to four horizontal workspace leaves, split and move, pane memory, adjustable dividers, closing and an empty final pane. | Merged narrow strips, hidden-pane menus, independent windows, restoration after restart and native tray lifetime need further workspace and OS work. |
| I-15 | Marked text takes priority, Windows Ctrl+Alt is excluded, local call toggles announce changes, palettes gate workspace commands. | The complete binding registry, system menu routing, zoom, reserved keys, layouts and rebinding require platform integration. F6 remains available for the cross-platform replay. |
| I-16 | Title-bar search and the directory filter are available. | Pane-local Find, match counts and stepping depend on searchable feature models and are deferred. |

## Open Rust test items

Numbers follow the amended HTML. Decisions about the tray, palette commands
and feature Find remain in force.

| Item | Status and reason |
| --- | --- |
| 1–2 | macOS Services, native menus, Dock and key equivalents require an Apple desktop and a rich editor. |
| 3 | The in-call tray decision is deferred. The synthetic call has no background process, native tray, leave confirmation or remote participants. The last window exits. |
| 4–6 | Search alternatives, modifier checks and menu deactivation are wired. Pinyin interception, OS-reserved chords, cross-window dragging and real read transitions require native input and a read model. |
| 7 | Tree and action checks run locally. VoiceOver, NVDA, Narrator and Orca speech, including live status, require actual readers. Find counts await Find. |
| 8–10 | Layout switching, zoom, physical digits and numpad exclusion require native key identity and a command registry. |
| 11 | GPUI tests exercise 20 compositions and shortcut suppression in the composer and palette. Native candidate selection and Find preedit remain open. |
| 12 | Rebinding, conflict reporting and persistence require Settings and the registry. |
| 13 | Next tab and Previous tab appear on matching Jump queries only. Tests cover the focused tab, wrap, folded reveal and an empty pane. Labels use platform defaults until remapping exists. |
| 14 | Tests cover repeated letters, menu shortcuts and switching modes. Return after asynchronous removal of an opener needs real loading. |
| 15–17 | Content swaps synchronously. Committed text is shared by server and conversation in memory. Document views have separate scroll handles. Late loads, durable attachments, pending comments, live edits and independent selections need storage and editors. Duplicate Chat views share messages and keep separate timelines, focus targets and menu openers. |
| 18 | Server sessions retain their workspaces, ratios, history and focus memory in process. Restart and native focus restoration remain unqualified. |
| 19 | Tests cover close, reorder, strip origin and menu traversal. Closing beside a folded neighbour and platform focus after All tabs need additional coverage. |
| 20 | Tests cover 519, 520 and 521 px of remaining conversation width. The preference is in memory. Restart and the complete origin matrix need durable settings. |
| 21 | The initial split uses 808/1376, or 760/1320 with the column, matching both frozen frames. User resizing stores a ratio per server. Tests cover limits, 16 px steps, clamping and accessible percentage bounds. Other display widths and restart remain open. |
| 22 | Narrow layouts fold tabs, hide the directory and show only the focused leaf below 320 px per leaf. The merged strip, other-pane list and full width matrix are deferred beyond the 1440 px fixture. |
| 23–24 | The screenshots exercise the GPU connector and action strip. Dynamic media, reversed endpoints, font fallback and the full clipping matrix still need renderer tests. |
| 25–26 | Conversation and document Find and the decided Board, GitHub, Calendar and Meetings filtering rules require real searchable content. The shell has previews for those features. |
| 27 | Outside-call tray detection, host changes, notifications and the quit setting require Windows Explorer and Linux StatusNotifier integration. No native tray is registered by this shell. |
