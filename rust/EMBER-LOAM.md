# Ember Loam 01g in the M0a desktop

The current preview simplifies the title bar to one server name and menu,
with other servers’ unread badges inside that menu and the optional rail.
The work screens, offline message actions and search controls have also
changed. The comparison images below document the earlier baseline.
Run the current build for qualification.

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
- Enabled history buttons use muted ink. Disabled history buttons and empty
  Send use `CONTROL` (`#878791`).
- The roadmap is read-only. Its toolbar has one Tab stop per view. Left
  and Right switch between Find in document and Copy document text. Home
  and End reach the edges. Tab returns to the last visited tool. The two
  tasks are disabled and skip Tab. Mod+K opens Jump from the paper or
  toolbar. The desktop focus replay exercises the two document tools.
- Board, Notes, Calendar and Meetings share their session data across
  windows on the same server. Filters and scroll positions belong to a tab.

## Light theme

01g has no light frame, so the light palette is derived from it and still needs
a design audit. Neutrals are warm, Ember is darker (`#b0400f`) and green is
darker (`#1c7a5c`). Paper, ink and the other document colors are the same in both
themes. The dark values are 01g's, and dark stays the default.

- **Choosing.** The account menu has Dark theme, Light theme and Match system
  theme as radio items. Jump (Ctrl+K, or Cmd+K on Mac) lists the same three once
  you type part of a name, and marks the current one. The change is announced.
- **Match system theme** follows the operating system while the window is open.
  On Linux that needs a desktop portal that reports a color scheme.
- **Storage.** The desktop preview stores `theme` and `window` in
  `dev.spwnd.aulora/2` under the system config directory.
  The [window layout](README.md#native-client-previews) uses sample route
  and message IDs. Drafts, search terms and message text stay in memory.
  `settings` has the text size, reduced motion, closing behaviour and changed
  shortcuts. `instance` lets a second start hand its link to the running app, and
  `crash` holds a redacted report until the next start.
  On Linux that is `$XDG_CONFIG_HOME` or `~/.config`, on macOS
  `~/Library/Application Support`, and on Windows `%APPDATA%`. Missing or
  invalid theme choices fall back to dark. Launch arguments and environment
  variables starting with `M0B_` or `AULORA_` isolate diagnostic runs
  from both files.
- **Text size.** Settings and Mod+= / Mod+− / Mod+0 draw everything from 80% to
  250%, times the size the system asks for. The workspace folds as a narrower
  window does.
- **In code.** `aulora-tokens` has one typed `Palette` per scheme and no color
  constants. The shell passes its palette to every helper that draws. The token
  tests check contrast for both: 4.5 for text, 3 for focus, borders and status.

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
  shadow and corner antialiasing differ.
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
  online dots, directory disclosure arrows and counts have different insets.
  The native [chat cleanup](../mockups/rust-app/DESIGN-AUDIT.md#native-chat-cleanup-25-december-2026)
  removes duplicate controls. Audio and typing indicators are static.
- **Timeline.** The date, avatars, row baselines, replies, New rule and
  reaction chips differ by several pixels. The PDF slip has a different
  corner radius and opens the sample guide. The mention has square highlighting.
  One seeded row represents
  both of Theo's lines, so hover shades both. The action strip sits slightly
  higher and the connector has a slightly different bend, endpoint rings
  and divider crossing. The empty focused composer shows a caret, with
  different placeholder inset and ring thickness.
- **Roadmap.** A single row holds the read-only status and the two document
  tools. The native preview omits the editing strip, save status, zoom controls,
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
| I-3 | Jump omits link insertion for the read-only roadmap. | Link editing and validation require rich text. The composer is a single-line input. |
| I-4 | Server, account, composer and tab menus with checked states, wrapping arrows, Home, End, type-ahead, Escape, a second click on the button and window deactivation. | Status, devices, settings, sign-out and joining servers are fixture entries. Real OS transitions and pointer dismissal still need platform tests. |
| I-5 | One Add to message menu, with focus return. | Upload, Drive sharing and recording require media and transport. |
| I-6 | Jump and New tab, groups, filtering, modal keyboard routing, mode switches, search transition, tab reuse and creation, history and committed text drafts. | Asynchronous loading, read tracking, live search results, rich drafts and durable state need product data and storage. The shell does in-place navigation within Chat. |
| I-7 | Tab cycling, platform alternatives, visible numbers and final logical tab, from the command registry. | Layout-specific scancodes need GPUI support. |
| I-8 | Feature selection follows focus and looks through folded tabs. Modified and middle clicks can create views. | The server has fixture destinations and no durable last-used feature history. |
| I-9 | Chat owns its directory, filter, visibility preference, overlay and 520 px conversation boundary. | Directory visibility persists per tab. Filters and disclosure state reset on launch. The full narrow overlay focus matrix remains open. |
| I-10 | Reply and Copy on hover or focus in every offline conversation. Local sends also offer Edit. Virtual scrolling. In live Design, More actions and Alt+click offer [Mark unread](../mockups/rust-app/DESIGN-AUDIT.md#mark-unread-on-a-message-23-december-2026). | Dynamic lane placement at clipped edges needs variable media and font tests. React, Reply and Edit have no transport. Read state is in memory only. A window manager that takes Alt+click leaves the menu as the route. |
| I-11 | Reserved close slots, All tabs with hidden panes, folded active tab reveal, logical cycling and reopening closed tabs. | Rebound accessible shortcuts require a registry. |
| I-12 | GPU path between painted adjacent endpoints, clipping and hover or focus rings. | Only the seeded Chat-to-Drive direction is wired. The connector hides during drag and any popup. Reversed or missing views and partial occlusion need a general anchor resolver. |
| I-13 | Input height and padding clicks focus the composer. | Physical selection and IME geometry remain part of native qualification. |
| I-14 | Up to four horizontal workspace leaves, split and move, pane memory, adjustable dividers, closing and an empty final pane. | Jump and Mod+Shift+N detach tabs. Quit restores up to eight windows on available displays. Drag between offline windows on one server, drop a tab outside every window to detach it, or use Jump. Tab menus and Jump split and join panes. Closing the last window keeps Aulora in the tray where there is one, and ends it otherwise. It asks first when a call, unfinished work or an unsent message would be lost. Physical display and tray checks remain open. |
| I-15 | Marked text takes priority, Windows Ctrl+Alt is excluded, local call toggles announce changes, palettes gate workspace commands. | [One registry](crates/workspace/src/commands.rs) holds every binding, with reserved chords, conflicts and rebinding. The macOS menu bar uses it, and Settings changes it. Layouts other than US need scancodes for the shifted digits. Fields have undo, redo and editing by word. F6 remains available for the cross-platform replay. |
| I-16 | Title-bar search, directory filtering and tab-local Find with counts and stepping in offline conversations and the roadmap. | Search covers offline board cards, notes, sample reviews and schedule entries. Live search remains open. |

## Open Rust test items

Numbers follow the amended HTML. Decisions about the tray, palette commands
and feature Find remain in force.

| Item | Status and reason |
| --- | --- |
| 1–2 | The menu bar, Services submenu, Dock menu and key equivalents are built and their contents tested. Behaviour needs a Mac. Insert Link needs a rich editor. |
| 3 | Built: the tray menu, its order and check marks, closing to the tray, and the question before a call ends. Tests cover the rules, the menu and the StatusNotifierItem against a watcher on a private bus. Real trays need checks. The call is still synthetic. |
| 4–6 | Search alternatives, modifier checks and menu deactivation are wired. Pinyin interception, OS-reserved chords, cross-window dragging and real read transitions require native input and a read model. |
| 7 | Tree and action checks run locally. VoiceOver, NVDA, Narrator and Orca speech, including live status, require actual readers. Include Find count announcements. |
| 8–10 | Layout switching, zoom, physical digits and numpad exclusion require native key identity and a command registry. |
| 11 | GPUI tests exercise 20 compositions and shortcut suppression in the composer and palette. Native candidate selection and Find preedit remain open. |
| 12 | Tests cover rebinding, refused chords, conflicts and persistence in the registry, and changing one in Settings with the keyboard alone. Keys of editors aren't in the registry. |
| 13 | Next tab and Previous tab appear on matching Jump queries only. Tests cover the focused tab, wrap, folded reveal and an empty pane. Labels use platform defaults until remapping exists. |
| 14 | Tests cover repeated letters, menu shortcuts and switching modes. Return after asynchronous removal of an opener needs real loading. |
| 15–17 | Content swaps synchronously. Committed text is shared by server and conversation in memory. Document views have separate scroll handles. Late loads, durable attachments, pending comments, live edits and independent selections need storage and editors. Duplicate Chat views share messages and keep separate timelines, focus targets and menu openers. |
| 18 | A clean restart restores the selected server, workspaces, ratios, bounded navigation history and focused pane per window. Focus within each pane is session-only. |
| 19 | Tests cover closing beside a folded tab, reorder, strip origin, menu traversal and selecting a hidden pane. Native focus needs platform checks. |
| 20 | Tests cover 519, 520 and 521 px of remaining conversation width. The visibility preference survives restart. The complete origin matrix remains open. |
| 21 | The initial split uses 808/1376, or 760/1320 with the column, matching both frozen frames. User resizing stores a ratio per server. Tests cover limits, 16 px steps, clamping and accessible percentage bounds. Ratios survive restart. Other display widths remain open. |
| 22 | Narrow layouts fold tabs, hide the directory and show only the focused leaf below 320 px per leaf. Automated tests cover each horizontal tree through four panes, the compact threshold, focus cycling and restoration. Physical displays still need checks. |
| 23–24 | The screenshots exercise the GPU connector and action strip. Dynamic media, reversed endpoints, font fallback and the full clipping matrix still need renderer tests. |
| 25–26 | Test Find on live conversations and editable documents once available. Workspace search opens matching local work items. Provider and server search remain open. |
| 27 | Built: tray detection, host changes and the quit setting. A test follows a Linux host as it comes and goes. Windows Explorer restarts and real desktops need checks. |
