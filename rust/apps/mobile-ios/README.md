# Aulora for iOS

The app for 2.0, by the plan in [ios-client.md](../../../docs/rust-redesign/ios-client.md). It adds a workspace
by its address, signs in, and shows workspaces, channels, conversations, threads and signed-in devices. It
searches messages, sends and shows files, and names what others made that is in it.

[`aulora-screens`](../../crates/screens/README.md) decides what is shown and what a tap means, for Android too.
What is here draws that and carries it out, on the foundation of
[`aulora-ui-uikit`](../../crates/ui-uikit/README.md):

| File | Job |
| --- | --- |
| [`app.rs`](src/app.rs) | Runs the client on the main thread, and carries out what it wants. It outlives the window |
| [`scene.rs`](src/scene.rs) | What iOS reports about the window, and which stacks and screens are in it |
| [`screen.rs`](src/screen.rs) | When a screen is still the same one, and the buttons in the bar |
| [`form.rs`](src/form.rs), [`list.rs`](src/list.rs) | The two kinds of screen |
| [`face.rs`](src/face.rs) | A person or a workspace in a row: a picture, or letters on a color, and whether they are there |
| [`paper.rs`](src/paper.rs) | A page to write on: fields that others may change too, buttons, and rows below them |
| [`talk.rs`](src/talk.rs), [`message.rs`](src/message.rs) | A conversation or a thread: its list, the field, and one message |
| [`emojis.rs`](src/emojis.rs) | All emojis, to react with one |
| [`call.rs`](src/call.rs), [`sound.rs`](src/sound.rs) | The screen of a call, and the phone's sound for it: the microphone's question, interruptions, and where the sound goes |
| [`entry.rs`](src/entry.rs) | The field, which also takes files that someone pastes |
| [`play.rs`](src/play.rs) | A film or a sound of a message, with iOS's own player |
| [`going.rs`](src/going.rs), [`tile.rs`](src/tile.rs), [`look.rs`](src/look.rs) | Files above the field, a file in a message, and one picture on a screen of its own |
| [`pick.rs`](src/pick.rs), [`files.rs`](src/files.rs), [`image.rs`](src/image.rs) | The system's sheets for photos and documents, what becomes of a picked file, and reading and making pictures |
| [`visit.rs`](src/visit.rs) | The system's sheet for signing in with a provider |
| [`network.rs`](src/network.rs) | Hears at once when the network comes, goes or changes, whether it costs something, and about Low Power Mode |
| [`vault.rs`](src/vault.rs) | The sign-ins, and why nobody is signed in who installs the app again |
| [`keychain.rs`](src/keychain.rs) | The keychain: the sign-ins, and a key for each account's messages. All of it stays on this phone |
| [`trust.rs`](src/trust.rs) | iOS judges every server's certificate, also with an authority that somebody installed |

Each account has a stack of its own. The list of workspaces is another one, and so is adding a workspace,
which lies on everything. UIKit goes back by itself, and the client hears how many screens are left. While a
screen slides, nothing is put on its stack. The app looks again when the slide is over.

A field belongs to whoever types. While a form is open, the app changes the words around the fields and the
buttons, and never a field. Text goes to the client only with a tap, or when the app is put away, and the
client keeps no password.

Where someone is goes to a small file each time it changes, by addresses and IDs. The next start opens the same
screens again.

Calls need the feature `calls`, which brings LiveKit. Without it the app says that it can't make any.
[`rust-ios-calls.yml`](../../../.github/workflows/rust-ios-calls.yml) builds it that way for real phones and says how
large it is.

The checks in [`device`](device/lib.rs) look at an app from outside, in Apple's test runner.
[`prove.sh`](device/prove.sh) runs them on simulators, with the iOS versions that it is given.

## Files in messages

- **Choosing.** Photos and documents come from the system's own sheets, which run outside of the app. It needs no
  permission, and sees only what someone picks. A photo that is only in iCloud shows how far it is.
- **HEIC photos from the photo library become JPEG** in their full size, because not every browser can show them, and
  Drive has no preview of a HEIC. The others keep their pixels. Pick a photo through Files to send or add the original.
  A JPEG for Drive says what the photo said, also where it was taken, so the question about the place stays.
- **Where a photo or a film was taken** never leaves the phone by accident. `aulora-client-clean` takes the place and the
  camera out of the copy, whatever kind of file it is and wherever it comes from. If it can't, the file waits above the
  field, and someone decides.
- **Copies** lie beside the accounts' stores in folders that backups leave out. `Helper` of `aulora-screens` says when
  they go.
- **Pictures can come from anyone.** ImageIO reads the head first, and nothing with more than 100 million pixels is
  drawn. A picture is only ever drawn in the size that is needed, away from the main thread.
- **Leaving the app.** What is on its way goes on for as long as iOS allows. Then the client writes everything down,
  and goes on when someone comes back.
- **Saving** opens the system's sheet, which offers Photos, Files and other apps.

- **Pasting and dropping.** The field takes pictures, films and other files from the clipboard, and files of other
  apps can be dropped anywhere in the conversation. They go the same way as picked photos. What has words too is
  pasted as words. Nobody has tried yet whether the stickers of Apple's keyboard arrive.
- **The camera** is asked for once, by iOS, when someone first takes a photo. A simulator has none.

- **Films** from the photo library go as they are, without the place. Newer iPhones film in HEVC, which not every
  browser can play.

- **Films and sounds** play in their message and on the file's own screen, with one `AVPlayer` that goes along. It asks
  for the file through [`aulora-player-apple`](../../crates/player-apple/README.md), and waits there for parts that are
  still on their way. A film has iOS's own controls: the full screen, the speed, and the captions as the settings of iOS have
  them. A sound has a small bar of ours, with labels for VoiceOver.
- **Other apps' sound** pauses while something plays here, and goes on about a second after ours has become quiet. iOS
  pauses ours for a phone call and when a headset is pulled out, and the client does while a call rings or is on.

Not there yet: PDFs in the app.

# The demo

It stays until the app itself shows conversations, because its checks for typing are worth keeping. Open it
with `AULORA_DEMO=1 ./simulator.sh`. It is a conversation list and a chat, in native
UIKit through [objc2](https://docs.rs/objc2). It runs offline on the sample
conversations in [`aulora-chat`](../../crates/chat/src/lib.rs). There is no account or network,
and messages you send reach nobody. Drafts, pending replies, recent sent messages and
the open chat are kept on the device and come back the next time you open the app. Each screen
says "Offline" once, under its title. VoiceOver reads the full explanation there.

This is a demo, so don't type anything private. The saved session is a plain file
that the app doesn't encrypt.

The list shows each chat's draft or latest message. Search filters it as you type,
by title, sender, draft and message text, ignoring case. Each row then shows the
draft or message that matched, and tapping a message match opens the chat at that
message, highlighted. If more messages in the chat match, the navigation bar shows
which one you're on, such as "2/5", with arrows to the older and newer ones. A
title or draft match opens the chat as usual.

Tap a message to reply to it. The message appears above the composer, with a button to
cancel, and your draft stays as it was. Until you send or cancel, the reply waits with
the draft in its own chat. Sending adds a short plain-text quote above your text. In VoiceOver, double-tap a message to reply.

Touch and hold a message to copy its text, without the sender. VoiceOver has the same
Copy action on each message.

Messages you sent also have Edit, in the same menu and as a VoiceOver action. It opens
the whole message in a sheet, including any quote, with Save and Cancel. Save changes
the message in place and is off while the text is blank or unchanged. Cancel discards
the edit without asking. Your draft and pending reply stay as they were either way. The
sample messages can't be edited, including the ones from Eli Rowan, the name you send
under.

Colors follow the system's light or dark setting, including while the app is open.

## Run it in the simulator

You need an Apple silicon Mac, Xcode with an iOS 18 or later simulator, and
rustup.

```sh
./simulator.sh             # booted simulator, or the first available iPhone
./simulator.sh "iPhone 17" # a simulator by name or UDID
./simulator.sh --package   # only build Aulora.app and print its path
```

The app is signed ad hoc, so it needs no Apple account, certificate or profile. Its
bundle ID is `dev.spwnd.aulora.rust-preview`, so it installs beside the released
app and never replaces it.

## Notices

[`notices.rs`](src/notices.rs) shows what the shared client wants to say. For a push, iOS starts a process of its own
beside the app: [`push.rs`](src/push.rs), packaged as [`AuloraPush.appex`](ios/Push.plist). It asks the server what the push is about and
hands iOS the text. It reads the sign-ins from the group `group.dev.spwnd.aulora` in the keychain and gets no key of a
store, so it can't read any message that the phone has. The app and it leave each other files with IDs and times in the
folder of the same group. A simulator has no group, so there each push shows its text without content.

[package.sh](package.sh) builds the app for real phones, as it replaces 1.x. [The packages for
phones](../../../docs/rust-redesign/phone-packages.md) says how, and who signs it.

To type-check what the screens stand on without a Mac, run this from `rust/`. The app itself needs one,
because its libraries for TLS have C code:

```sh
rustup target add aarch64-apple-ios-sim
cargo clippy --locked -p aulora-ui-uikit --target aarch64-apple-ios-sim -- -D warnings
```

On other systems the binary only prints a pointer to this file, which keeps
`cargo build --workspace` working.

## How it fits together

| File | Job |
| --- | --- |
| `demo/app.rs` | App and scene delegates, the window, and the one shared `Chat` |
| `demo/session.rs` | Restoring the saved session at launch, and saving it in the background |
| `demo/directory.rs` | The conversation list, its previews and search, and closing a chat once back finishes |
| `demo/chat.rs` | Messages, replies, moving between matches, the composer, sending and drafts |
| `demo/copy.rs` | A message's long-press menu and VoiceOver actions, and copying |
| `demo/edit.rs` | The sheet that edits a message you sent |
| `demo/header.rs` | Each screen's title and its "Offline" cue |
| [`ui-uikit/src/theme.rs`](../../crates/ui-uikit/src/theme.rs) | Light and dark Ember Loam colors, and Dynamic Type text |

- **Drafts** are saved on every committed edit and again before going back.
  Text an input method is still composing stays in the editor until it's
  committed, or is copied into the draft when the app enters the background. A
  cancelled back swipe keeps the chat open.
- **Search** matching lives in `Chat::search_hits`. Each hit has the conversation,
  the preview to show and the matching messages, if any. Rows and taps share the same
  saved hits, never a row number. The list searches again on every edit and each
  time it reappears, so a changed draft can add or remove a match. The query lasts
  only as long as the scene.
- **The matching messages** come from `SearchHit::matches` and belong to the open
  `ChatController`, so they go away with the chat. The current one is highlighted,
  and stays in view while the keyboard or layout changes, until you scroll. The
  arrows wrap at the ends and leave the composer alone, so typing and composition
  carry on. The highlight and arrows stay until you send or leave. A cancelled back
  swipe keeps them.
- **Replying** state lives in the shared `Chat`. `ChatController::show_reply` only shows
  it, and `Chat::send` adds the quote, so never put the quote in the composer. Each chat
  has its own pending reply, which ends only when you send or cancel it there. It
  survives going back and is in the saved session. The list doesn't show it, and search
  doesn't look in it.
- **A pending reply** is the sender and a copy of the excerpt, up to 96 characters and an
  ellipsis, not a row number. It stays the same when the original is too old for the
  saved session, and it can't move to another message.
- **Copying** puts the message body on the system clipboard exactly as stored,
  including its spaces and line breaks. It always copies the whole message, not a
  selected part. The app's own code never reads the clipboard, and writes to it only
  when you choose Copy. Like any copied text, it can reach your other Apple devices
  through Universal Clipboard.
- **Editing** works on rows `Chat::can_edit` allows, which are the ones added on this
  device. The sheet holds the chat that opened it, the row and the original text.
  `ChatController::replace_sent` saves only if that chat is still open and the message
  still has that text. Otherwise the sheet stays open and says it couldn't save, so you
  can copy your text.
- **An edit in progress** is only in the sheet. It never enters the draft or the saved
  session, so it's lost if iOS closes the app. A saved edit is in the session file from
  the next visit to the background.
- **After an edit**, the message and the list's previews and search results update. In a
  chat opened from a message match, the matches are searched again, so the highlight,
  count and arrows can change, go away or come back. That search lasts until you send or
  leave, even while nothing matches it. Quotes that other messages or a pending reply
  already copied keep the old wording.
- **Long messages** open whole. A sent reply can be over 4,000 UTF-16 units once its
  quote is added, so its limit when editing is its original length.
- **Colors** are chosen by role, such as `color(|p| p.text)`. UIKit picks the
  palette from `aulora-tokens` and updates the views itself. A `CGColor` doesn't
  update, so don't store one.
- **State** lives outside the scene, so drafts survive iOS disconnecting it in the
  background. Reconnecting uses what's in memory, not the file.
- **The saved session** is one size-limited file in the app's `Library/Caches`,
  written by `aulora_chat::SessionFile` when the app enters the background. It
  leaves out the search and its matches. Files from earlier versions still open, without
  replies, but an earlier version of the app can't read the current format. iOS doesn't
  back this folder up and may clear it when storage runs low. Changes made since the
  last visit to the background are lost if the app crashes or is stopped, including by
  rerunning `simulator.sh`.
- **A failed read** starts with the samples and leaves the file alone until there is
  a new draft, reply or message to save, which then replaces it. A failed save keeps
  everything in memory and is tried again the next time the app enters the
  background. Both failures are logged without any message text.
- Like Android, the composer accepts up to 4,000 UTF-16 units. Each conversation
  keeps up to 256 recent sends within a 64 KiB history budget.
- **UIKit callbacks** can run synchronously. Never call UIKit inside `with_chat`.
- Both lists use `UITableView` with reusable cells. The planned collection view
  layout for richer messages is still open.

## Check by hand

Nothing here has an automated UI test. In the simulator, check that:

1. A draft survives the back button, the back swipe and a visit to another chat.
2. A back swipe that is let go halfway keeps the chat and its draft.
3. Send is disabled for blank text, and clears the composer after sending.
4. The composer stays above the keyboard, in portrait and landscape.
5. VoiceOver reads the rows, the composer and Send, and the largest text sizes
   stay readable.
6. Text composed with a Japanese or Chinese keyboard is sent in full.
7. Going back shows the new draft or latest message in the list, and a direct
   message doesn't repeat its title there.
8. Both screens stay readable in light and dark. Switch while the app is open with
   `xcrun simctl ui booted appearance light`, then `dark`.
9. Search finds a title, a sender, a draft and an older message, and tapping a match opens
   the right chat. Going back by button or swipe keeps the query, and a cancelled
   swipe keeps the chat.
10. With a query that matches only a draft, open the chat, clear the draft and go
    back. The row is gone.
11. The clear button and Cancel both bring back every conversation. A query with no
    match shows only "No results", which can't be tapped.
12. VoiceOver reads the search field, announces when the matches change, and can
    reach "No results". The placeholder and typed text are readable in light and dark,
    and at the largest text sizes.
13. Send a message, leave a draft in another chat, go to the Home Screen, then close
    the app from the app switcher. Opening it again restores both, and the chat
    that was open. Do the same with the list open.
14. Leave the app halfway through composing Japanese or Chinese text. Coming back
    doesn't interrupt the composition, and closing the app keeps the text as a draft.
15. Search for a word in an older message. The row shows that message, and tapping it
    opens the chat with the message highlighted and in view, including when the list's
    keyboard was open, in a long chat and at the largest text sizes.
16. From there, open the keyboard or rotate, and the match stays in view. Scroll away
    first, and it doesn't jump back. No other message is ever highlighted.
17. A cancelled back swipe keeps the highlight. Sending clears it and shows the new
    message. Going back and opening the chat without a search shows no highlight.
18. VoiceOver starts on the matched message and reads "Search result" with it. The
    highlight is clear in light and dark.
19. Search for a word that several messages in one chat contain, and open the chat. The
    bar starts at the newest match, such as "3/3". The up arrow goes to older
    matches and the down arrow to newer ones, wrapping at both ends. Each step
    highlights and shows only that message, including far apart in a long chat.
20. A lone message match, a title match and a draft match show no count or arrows.
21. Step with the keyboard open and Japanese or Chinese text half composed. The
    keyboard, draft and composition stay. Then close the keyboard or rotate, and the
    new match stays in view. After scrolling away it doesn't jump back, and the next
    step still goes to the right match.
22. A cancelled back swipe keeps the count and arrows. Sending removes them with the
    highlight. Going back keeps the query, and opening the chat again starts at the
    newest match.
23. VoiceOver reads "Match 2 of 5", "Older match" and "Newer match". After a step it
    stays on the arrow and reads the position and the message.
24. The count and arrows fit on the narrowest iPhone, though a long title may be cut
    short. At the accessibility text sizes, holding the count or an arrow shows it
    enlarged.
25. Touch and hold a message, choose Copy, and paste it into Notes. Only the body is
    there, with its spaces, line breaks and emoji. Closing the menu without choosing
    leaves the clipboard alone, and no paste prompt ever appears.
26. Copy after scrolling up, and from a highlighted match. The list stays where it was,
    and the highlight, count and arrows stay.
27. Copy with the keyboard open, with part of the draft selected, then with Japanese or
    Chinese text half composed. The draft, selection and composition stay, and the list
    returns to the same place.
28. In VoiceOver, swipe up or down on a message to reach Copy, then double-tap. It says
    "Message copied" and stays on the message. After scrolling a long chat, it still
    copies the message it reads out.
29. The menu and its preview are readable in light and dark, at the largest text sizes,
    and for a message taller than the screen.
30. "Offline" shows once on each screen, including while searching. The title and
    "Offline" fit in portrait and landscape, beside the count and arrows, and holding
    them at the accessibility text sizes shows the title enlarged.
31. Tap a message. The keyboard opens and the message appears above the composer, cut to
    two lines. Tap another message and it changes. The cancel button removes it and the
    space it took. The draft, selection and any half-composed Japanese or Chinese text
    stay throughout.
32. Send a reply. It has one quote, and the reply above the composer goes away. Replying
    to that message quotes only its own text.
33. Start a reply, then let go of a back swipe halfway. The reply stays. Start another in
    a second chat and go back and forth. Each chat has its own reply and draft. Go to the
    Home Screen, close the app from the app switcher and open it: both are still there.
    Cancel one and send the other. Neither changes the other chat.
34. Scrolling, or touching and holding to copy, never starts a reply. At the newest
    message, starting a reply keeps that message in view.
35. In VoiceOver, a message's hint says it can be replied to. Double-tapping moves to the
    composer, which reads "Reply to" and the sender. "Cancel reply" returns to the
    composer, which reads "Message" and the chat's title.
36. Send a message, touch and hold it, and choose Edit. The sheet shows the whole
    message. Change it and save. It changes in place, with nothing added to the chat. Do
    the same in a direct message. Sample messages offer only Copy, including those from
    Eli Rowan.
37. Save is off for blank text and until something changes. Cancel leaves the message as
    it was, and swiping the sheet down doesn't close it.
38. With a draft and a pending reply waiting, edit a message and save, then edit again and
    cancel. The draft and the reply stay both times, and in every other chat. With the
    draft half composed in Japanese or Chinese, choosing Edit keeps the composed text.
39. Edit a sent reply. Its quote line is there and can be changed. Then paste 4,000
    plain letters, which are 4,000 UTF-16 units, into the composer, send them as a reply
    and edit that. Nothing is cut off when it opens. Replace a character in the middle
    and save, and the end of the message is still there. It can't be made longer than it
    was.
40. Edit with Japanese or Chinese text half composed and choose Save. All of it is saved.
41. Edit the newest message and go back. The list shows the new text, unless the chat has
    a draft. Search finds the new words and no longer finds the old ones.
42. Open a chat from a search with several matches and edit the highlighted message so it
    no longer matches. The highlight moves to another match and the count goes down. Edit
    it back: the count goes up and the highlight stays where it is. An edit that still
    matches keeps its place. Then edit the matches away one by one until there is no
    highlight, count or arrows, and edit one back: its highlight returns. Edit a second
    one back, and the count and arrows return. Send a message, then edit one to match:
    nothing is highlighted. The same goes for a chat opened from a title or draft match.
43. Save an edit, go to the Home Screen, close the app from the app switcher and open it.
    The edited text is there.
44. In VoiceOver, swipe up or down on a message you sent to reach Edit. The sheet reads
    its title, Cancel, Save and the text. Closing it returns to the message if it's in
    view.
45. The sheet is readable in light and dark and at the largest text sizes, and its text
    stays above the keyboard in portrait and landscape.

## Not here yet

An in-app theme choice, DM Sans and Space Grotesk, an app icon, iPad layout,
sign-in, sync and notifications.
