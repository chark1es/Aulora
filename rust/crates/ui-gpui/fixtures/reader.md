# M0a reader protocol

Pair this script with [controls.txt](controls.txt). These are expectations.
There are no recorded reader passes. Record the exact reader, OS and inspection
tool versions before each run. Use English (US), normal punctuation, character
echo and full control descriptions, states and hints. Record any setting a
reader cannot support. Use Orca with Accerciser, NVDA with Accessibility
Insights, or VoiceOver with Accessibility Inspector. Keep the app, platform
tree and speech observations separate.

Run these executable checks from `rust/` first. They cover the GPUI tree,
focus, Enter and Space activation, caret and live updates. Record actual
platform behavior separately.

```sh
cargo test --locked -p aulora-ui-gpui --lib -- --nocapture
# Set run and state as in the qualification runbook. Use a fresh state per restart.
mkdir -p "$run/reader"
mkdir "$run/reader/$state"
target/release/aulora-desktop --reader > "$run/reader/$state/gpui.txt"
```

Enable the reader first. In reader mode F10 prints the last GPUI tree on
stdout, including the synthetic draft. Capture after each step settles.
Use Fn on keyboards with media keys. Match names and roles with the inspector.
Pin the commands you use in the run record, including the reader's pass-through
command for app shortcuts. For object traversal use VoiceOver Control+Option
with Left/Right and interact with Control+Option+Shift+Down, NVDA desktop
object navigation with NVDA+Numpad 2/4/6/8, or Orca flat review on the
desktop keypad with 4/6 and Accerciser's tree view.

Restart before each state. Begin with the initial state. For scrolled, focus
message 996 and press Up three times. For General, Board, Notes, Roadmap and
Guide, activate the matching tab. For reorder, activate Launch board then
press Alt+Shift+Left. For close, follow reorder with Ctrl+W (Cmd+W on Mac).
Use the selected tab names in the manifest and the labelled Servers, Sections,
Channels or directory, Chat tabs and Drive tabs lists. Confirm the position
and total in each list, level-one channel headings, popup semantics on Normal
text and no pressed state on Undo, Redo, Link or Read only.

For each state, start on the divider. Press Tab for each F entry in order and
Shift+Tab to return. Navigate static and disabled nodes in object order with
the reader's next-object command. Compare the spoken name, role, state and
available action for every row of the expanded manifest. Accept “checked”
for a checked box and “pressed” for a toggled button, with the corresponding
negative phrases for false states. Require “selected” for the current tab,
“unavailable” or “disabled” on disabled nodes, and a percentage on the
vertical splitter. Stop on any missing node, wrong action or unexplained
speech. A disabled action must do nothing. A visual fixture with no click
action must never claim to activate.

- Test Enter and Space separately, resetting between actions. Sidebar activation
  changes the destination once. Design and General focus the corresponding draft,
  Drive and Q3 roadmap focus the paper, Board, Notes and Guide focus their preview.
  Activating a tab selects it once and focuses the tab. Reordering preserves
  selection and focuses the moved tab. Closing focuses the surviving active tab.
  Verify the [timed cycle](trace.txt) and the exact spoken names at each stop.
- Tab through message actions and inactive close targets and verify they become
  visible on focus. Hover them independently. Move up three rows from 996 to
  993 and verify the row author, time, text and position after recycling.
- Set the splitter to 50 percent. Check one resize to equal widths. Press Right
  and Left separately and expect one 16 px step per press, keeping focus there.
- In an empty Design composer type `Map`, press Home, then use the following
  steps. Offsets are zero-based and selections are half-open.

| Key | Anchor | Active | Selection | Expected speech |
| --- | --- | --- | --- | --- |
| Home | 0 | 0 | empty | start |
| Right | 1 | 1 | empty | M |
| Shift+Right | 1 | 2 | a | a selected |
| Right | 2 | 2 | empty | selection cleared |
| Shift+Left | 2 | 1 | a | a selected |
| Shift+Right | 2 | 2 | empty | a deselected |
| Shift+Right | 2 | 3 | p | p selected |
| Left | 2 | 2 | empty | selection cleared |

### Live events

In a fresh Design draft, keep focus on the composer throughout. Record the
tree before and after every key and wait for speech to finish between keys.

| Key | Message count | Expected change | Expected new speech |
| --- | --- | --- | --- |
| F8 | 1,001 | Append row.1000, update polite status | “Mira Solen, Looks good!” once |
| F8 | 1,001 | None | None |
| F9 | 1,002 | Prepend row.1001, preserve status | None |
| F9 | 1,002 | None | None |

After recording silence, navigate to the first row and verify “Theo Park,
June 2 · 23:30. Earlier trail notes.” at position 1 of 1,002. The original
messages keep their IDs. Restart to reset the two one-shot triggers.
`reader_live_events` verifies the status changes. Only the native reader
can verify speech counts.
