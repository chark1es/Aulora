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
# Set app, run and state as in the qualification runbook. Use a fresh state per restart.
mkdir -p "$run/reader"
mkdir "$run/reader/$state"
"$app" --reader > "$run/reader/$state/gpui.txt"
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
message 996 and press Up three times. For General choose general in the Chat
directory. For Board, Notes, Roadmap and Guide activate the matching tab.
For reorder, activate Launch board then press Alt+Shift+Left. For close,
follow reorder with Ctrl+W (Cmd+W on Mac). For servers, open the account
menu and toggle Show server list. Inspect the Servers and Features tab lists,
Left pane tabs and Right pane tabs, the Conversations navigation and the
selected destination. Check positions, list totals, level-one headings and
the Paragraph listbox hint. Undo and Redo have no pressed state. In the
initial view Forward and Send are disabled and skipped by Tab. From
a fresh launch, Back opens general, disables itself and enables Forward.
Forward returns to design-review. Back is unavailable on the other seeded
tabs. Check each direct-message row for presence in the accessible name
alone. Mira Solen, Theo Park and Nina Vale are Online. Liv Chen is Away.
Confirm each status is spoken once. For Theo, listen for Online before
the unread count.
Nina’s Eyes reaction leads directly to React. Only Mira has an Add
reaction stop. Focus on Nina’s message speaks “New messages. Nina Vale,
10:28 AM.” before the text, because the first unseen message names the
New line. Object navigation inside Nina’s message reaches the New
line before Eyes as a separator named “New messages”, with no value or
action and no Tab stop. AT-SPI and UIA report Separator. macOS reports
AccessKit’s splitter role with the role description “separator”, so
VoiceOver says “separator”.

From Document options press Tab once to enter the horizontal Formatting
toolbar at Undo. Confirm the Read only status and the following description
on the toolbar and all eight disabled buttons. “Read only. Editing isn't
available for this document.” Use Right to visit each button including
Redo, wrapping to Undo. Left wraps to Bulleted list. Home and End go to
Undo and Bulleted list. Move Left to Insert link. Enter and Space must
leave the selection and pressed states unchanged and make no announcement.
Tab goes to the paper. Shift+Tab returns to Insert link. Shift+Tab again
goes to Document options. Restart to reset the toolbar stop before the
manifest traversal.

For each of these states, start on the divider. Press Tab for each F entry
in order and Shift+Tab to return. Navigate static and disabled nodes in object order with
the reader's next-object command. Compare the spoken name, role, state and
available action for every row of the expanded manifest. Accept “checked”
for a checked box and “pressed” for a toggled button, with the corresponding
negative phrases for false states. Require “selected” for the current tab,
“unavailable” or “disabled” on disabled nodes, and a percentage on the
vertical splitter but not on the New messages separator. Stop on any missing node, wrong action or unexplained
speech. A disabled action must do nothing. A visual fixture with no click
action must never claim to activate.

- Focus Channels, press Enter and confirm it announces collapsed. Its rows
  leave traversal while Direct messages remains expanded. Press Space to
  restore the rows. Repeat on Direct messages. Focus stays on each button.
- Test Enter and Space separately, resetting between actions. Feature and directory
  activation changes the destination once. Design and General focus the draft,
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

### Menus and palette

Read each `!` line as the popup name, background state, expanded button
and trapped focus target. Decode underscores in the button name as spaces.
Inspect the full declared background and popup in each state. Right All
tabs uses the Roadmap background with the right pane focused. Open the
title-bar server switcher, the other-servers chip (elsewhere),
Eli Rowan's account menu, Add to message and All tabs in each pane. Check
the opener changes to expanded and returns to collapsed after Escape, and
after activating it again, by pointer or with the reader, with focus left on
it.
Check the menu name and the checked item. Up and Down wrap, Home and End
reach the boundaries, and Escape returns to the opener. In the switcher,
press N to select North Bay. Enter switches to it. Fixture entries such
as Upload a file only dismiss the menu.

Use Ctrl+K for palette and Ctrl+T for newTab (Cmd on Mac). Check the named
modal dialog, expanded combobox, Results list and selected option. The GPUI
dump keeps the background under a hidden Workspace group. Readers must skip
that subtree. Tab, Shift+Tab, F6 and Ctrl+Tab must all leave focus in the
query field and the selected option unchanged.
For tabCommands, searchCommand and linkCommand open Jump and type `tab`,
`search` and `link` respectively. Verify Next tab and Previous tab by
pressing Enter on each in separate runs from design-review. Expect Launch
board and Field trip itinerary and packing list respectively. Search messages
focuses title-bar search. Insert link only returns focus in this fixture.
Check Escape and the return target on each restart.

### Live jump control

These steps need a live Design connection, so the scripted live tests cover
them first. [controls.txt](controls.txt) lists the control as `liveJumpDown`
and `liveJumpUp`, and the blank-line section of [focus.txt](focus.txt) holds
the expected replay. Scroll up, let 20 messages from others arrive, then
press Shift+Tab from the composer. Expect a button named “20 new messages.
Jump to new messages”, followed by the hint “Escape marks this
conversation as read”. Press Enter. Focus moves to the first new message
and speaks “New messages. Theo Park.” before its text, with the whole last
line of the previous message still on screen. A pointer click on the
control leaves focus in the composer.

On a Mac, repeat with VoiceOver: move the VoiceOver cursor to the control
and press VO-Space. Expect the same result as Enter. Focus moves to the
first new message with the same spoken prefix and does not go back to the
composer. Narrator’s Invoke, Voice Control and Switch Control take the same
path.

Restart and repeat the arrivals. Press Shift+Tab past the control and a
message's actions until focus reaches a message, then press End. On a
message, Home and End go to the first and last loaded message, and Page
Up and Page Down scroll by a view and focus the first message that starts
in it, as in a feed. In a message taller than the view, Page Down keeps
focus on it until the next message starts in view. At the end, Page Down
stays at the end and focuses the last message. When Page Up first has to
measure the messages above, expect one focus change per press, on the
message where the page lands, and nothing spoken in between. With Ctrl, Shift, Alt
or Command these keys do nothing on a message, so Ctrl+Page Up and
Ctrl+Page Down still switch tabs. In the composer these keys still move the caret.
End moves focus to the last message and the view past the arrivals.
Only messages above the view are unread. Press Tab past that message's
actions and the control to the composer, then Shift+Tab. Expect a button
named “N new messages. Jump to earlier new messages” with an up chevron.
N always counts every unread message, wherever it is, and the control
always goes to the oldest of them, so its chevron and name point up
whenever that message is above the view. Enter moves focus to the oldest with the same spoken prefix. When
every unread message is on screen, as in an unfocused window, no jump
control is offered. If the control disappears while it has focus, because
the messages were read on another device or access was denied, focus
moves to the composer. The same happens when a reconnect drops the message
that has focus, or the message whose React, Reply or More actions button
has focus.

With focus on the jump control, and again on a message, deny access to
the channel. With NVDA, Narrator and VoiceOver, each must speak the
composer first and then “You don’t have access to this channel”. The
status region stays empty in the update that moves focus and speaks in
the next one.

Press Esc in the composer, on a message or on the jump control while
messages are unread: the New line, its name prefix and the control
disappear, the sidebar item has no “, unread”, and the polite status region
speaks “Marked as read” once. From the jump control, focus moves to the
composer. Esc has no confirmation and no undo.

Repeat Esc on the jump control with NVDA and with Narrator on Windows, and
with VoiceOver on a Mac. Each must speak the composer first and then
“Marked as read”. The message arrives one frame after the focus move, so
the focus announcement does not cut it off. Also press Esc in the
composer just as a message from someone else arrives. “Marked as read” is
still spoken, and the arrival count follows about a second later.

### Live Mark unread

The scripted live tests cover these first. [controls.txt](controls.txt)
lists the menu as `liveMessageMenu` and `liveMessageMenuOwn`, and
[focus.txt](focus.txt) ends with the keyboard replay. In a live Design
conversation with no unread messages, Shift+Tab from the composer reaches
the newest message's More actions button. With the newest message from
someone else, expect a button named “More actions”, with a menu, collapsed.
Press Enter. Expect the “Message actions” menu with focus on “Mark unread”.
Press Enter again.

With VoiceOver, NVDA, Narrator and Orca, each must speak the More actions
button first and then “Marked as unread”, once. The New line appears above the
message, and the message's name now starts “New messages.” when you move
to it. It stays unread while it is on screen.

On your own message, open the same menu. The reader must say that Mark
unread is unavailable, or disabled, and give the description “Only messages
from other people can be marked unread”. Narrator must speak that
description after “Mark unread, unavailable” or “dimmed”. Enter and Space
leave the menu open. Escape returns to the button. Down and Up on More actions open the
menu, as on the other menu buttons.

Then Alt+click (Option+click on a Mac) a message from someone else. Focus
goes to the message, and the reader speaks its name before “Marked as
unread”. On Linux, note whether the window manager takes Alt+click to move
the window. If it does, the menu is the remaining route.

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
