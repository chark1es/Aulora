# The 2.0 web client

A Cargo workspace of its own, so that Wasm dependencies stay out of the desktop and server
builds.

## Decision: Leptos

The plan allows GPUI web only if accessibility, IME and browser support all pass. **Accessibility
fails in every browser**, so the web client uses Leptos 0.8.23 and semantic HTML.

One small app was built in GPUI web 0.3.0 and in Leptos: sign-in, a channel list, 10,000 messages of
varying height, a composer and a long document, in both themes. Both ran the same checks on
28 December 2026 in Chromium, Firefox and WebKit from Playwright 1.64.1, on macOS and Linux, at
desktop and phone sizes ([run 52202491810](https://github.com/chark1es/Aulora/actions/runs/52202491810),
commit `fc3a43d0`, which still has the GPUI version).

| | GPUI web | Leptos |
| --- | --- | --- |
| Names, roles, states, live region, outline | Nothing in any browser. The page is a canvas and a hidden text area | Pass in all |
| Composition through Chromium's own input path (Japanese, Chinese, Korean) | Pass | Pass |
| Sign in and send by keyboard only | Pass where it starts | Pass |
| Select and copy a message | Not possible in any browser | Pass |
| Copy and paste in the composer | The paste didn't arrive in any browser | Pass |
| The reader's text size at 200% | Ignored in all | Pass |
| Page zoom at 200%, reduced motion | Pass where it starts | Pass |
| Start, median of 5 on macOS: Chromium, Firefox, WebKit | 265, 8,867 and 560 ms | 92, 134 and 252 ms |
| Wasm: raw, gzip, brotli | 8,911, 3,016 and 2,085 kB, with fonts | 374, 122 and 101 kB |
| Fonts apart from Wasm: raw, brotli | — | 262 and 118 kB |

GPUI 0.3.0 leaves its accessibility callbacks empty on the web, so this can't be fixed from the
outside. In Firefox on macOS it also drew Arabic as empty boxes.

**These failures in that run say nothing about GPUI**, and the choice doesn't rest on them:

- Scrolling. The check expected the height of all 10,000 rows, and GPUI's list reports only the rows
  that it has measured. Its scrolling cost is unknown.
- The strict policy. The logged errors came from Playwright's screenshots in WebKit and from leaving
  the page in Chromium.
- Scripted composition events at desktop size. Chromium's real input path passed.
- Starting in Firefox on Linux. That machine offered no WebGL2 or WebGPU.

**The same run found four gaps in the Leptos version.** Each now has a fix, and the check stays:

| Gap | Cause |
| --- | --- |
| Home didn't bring the first message into view | The list still followed the newest message and jumped back |
| Tab stopped at an unnamed element in Firefox | Firefox makes every scroller a tab stop |
| The strict policy reported an error in WebKit | Playwright adds a `<style>` element for each screenshot. The policy is unchanged |
| Scrolling fell short in WebKit and in Chromium at phone size, on Linux only | See [scrolling](#scrolling) |

Four more came up on the way:

- A screenshot showed that the newest message could open below the edge of the screen.
- WebKit reported a `ResizeObserver` loop, because the timeline drew rows from inside a size report.
  It now measures new rows before they are painted.
- Focus was lost when older messages loaded. Leptos's `<For>` moves rows that were already there when
  others come before them. The timeline now places its own rows and never moves one.
- Quick arrow keys lost steps, because each step started from the row that still had the focus.

### Scrolling

The check now first scrolls a plain page the same way, so that its distance separates the machine
from the list. In [run 52206836906](https://github.com/chark1es/Aulora/actions/runs/52206836906) both
moved 36,000 px at desktop size in every browser on both systems, with WebKit on Linux
among them. So the list was the cause: it corrected the scroll position while someone scrolled. It
now waits for a pause.

Frames during that scroll, as median and 95th percentile on Linux: 16.7 and 33.4 ms in Chromium,
17.1 and 17.1 ms in Firefox, 16.0 and 17.0 ms in WebKit. These machines draw without graphics
hardware, so they compare changes and don't predict a real computer.

### What needs real devices

VoiceOver, NVDA, Orca and TalkBack. Real input methods, above all on phones. Selection handles,
momentum scrolling and the on-screen keyboard in iOS Safari and Android Chrome. Playwright's WebKit
isn't Safari, and CI machines have no graphics hardware.

## Add a feature

Each feature is a crate of its own in `features/<name>`, so packages can work side by side.

1. Implement [`Feature`](crates/client/src/feature.rs): its name, its label on the rail, its home and
   whether this server offers it. It draws every [`Route`](../crates/api-client/src/route.rs) whose
   `feature()` is its name. The routes already exist.
2. Implement [`View`](crates/shell/src/lib.rs): `view(shell, place)` draws one view with one `<h1>`,
   and `badge(shell)` says what waits.
3. Add one line to `features()` in [`apps/web`](apps/web/src/lib.rs), and one to `begin()` if the
   feature shares state between its views. That state lives as long as the page, so it has to start and
   end with `Shell::account`.

`shown(shell)` hides the feature's link from people who can't use it, and `pane(shell)` puts a list
beside its views on a wide page.

[`Shell`](crates/shell/src/shell.rs) gives a feature what it needs:

| | |
| --- | --- |
| `live()` | Streams, commands and signals over the page's one socket. Views of the same stream share it |
| `http()` | Queries |
| `local()`, `storage()` | The account's encrypted store: drafts, cached records, the outbox. It is open, or known not to work, before the first view is drawn |
| `go`, `replace`, `route()` | Addresses. Plain links to a `Route` work by themselves |
| `account()` | Who is signed in, once their store is settled |
| `tell(text)` | Shows a refusal or a loss until the reader dismisses it |
| `protect(unsaved)` | Keeps the view and asks before the page closes |
| `say(text)` | Speaks through the shell's live region |
| `offers(capability)`, `user()`, `link()` | The server, the account and the connection |

When a session ends by itself, whoever signs in again goes on where they were, and anybody else begins at the
start. The shell drops all views when the session ends, keeps the five most recent ones mounted while they
are hidden, moves focus to a new view's heading, and purges what was cached for a stream that this
account may no longer read. `place.visible` says whether anyone sees the view.

[`Menu`](crates/ui/src/menu.rs) from `aulora-web-ui` is the menu of a right click, of the context-menu key
and of a long press. It only repeats what a button or a dialog offers, so make one list of actions for both.
The browser keeps its own menu for fields, links and pictures, for selected text, and with Shift held.

[`Text`](crates/ui/src/text.rs) is for every field that shows what the server has. Give it each answer with
`follow`. What comes late fills only a field that nobody has touched, and if somebody else changes the same text
later, both stand there. Never set the signal of a field from an answer.

[`follow_stream`](crates/shell/src/again.rs) is for every view that follows a stream and stays when access to it has
ended. The server says nothing in a stream that it has closed, so this asks for it anew when it can be there again:
once a right changes, once somebody comes back to the view, and by itself with longer and longer pauses. Say "Not
available" until the first snapshot is here. `again` beside it is the same for whoever subscribes in a way of their own.
What a view asks for once can fail too, while the connection stays. `failed` there says why, with "Try again", and asks
again by itself. No view may say "Loading…" when nothing is on its way any more.

A view can be gone when an answer comes: it goes once five others were opened after it, and a command waits for the
connection. Then `get`, `with`, `get_value`, `with_value`, `update_untracked` and `Callback::run` stop the whole
client, and `set`, `update` and their like do nothing. So after an `.await`, in what `run` calls and in a timer, begin
with a `try_` form and return if there is nothing.

[`Draft`](crates/shell/src/draft.rs) keeps what somebody writes. This browser can say late what it has. A form that is
kept as JSON uses `Draft::keeps`, which gives it what comes late, and never reads the text once and writes over it.
A form that can be closed during a save keeps what was sent as well. Going back to the old words is a change then,
and what the page shows meanwhile isn't what the server has: see `LineForm` in
[`words.rs`](features/board/src/words.rs).
If two forms can't become one, as with an event or a new meeting, the older one waits behind the one that is open.

[`Drag`](crates/ui/src/drag.rs) follows a pointer that moves something.

Use these from the features that are there already:

| | |
| --- | --- |
| [`act(shell, &command)`](features/identity/src/act.rs) | Runs a command, asks for a proof of who it is if the server wants one, and shows a refusal |
| [`workspace()`](features/workspace/src/model.rs) | Channels, roles, rights and names, kept current. `hear` passes on what other features send to `user:<id>` |
| [`for_members`](features/workspace/src/lib.rs) | Draws a view for members, and the way in for everyone else |

The server's rights decide what is offered. When it takes a channel away, the open view closes, and its
messages, search index, drafts and unsent messages leave the store at once. The same goes for a board.
What somebody wrote there and didn't send is [shown to them](crates/shell/src/rescue.rs) once, to copy. A
stream that ends because the server is busy costs nothing: only `Denied` and `NotFound` mean lost access.

## Other servers

The rail and the settings have links to [other servers](crates/shell/src/servers.rs) that someone uses. They are names
and addresses in this browser. The page never asks another server for anything. `Options`
also has `rail_end`, a place at the end of the rail for something like the controls of a call, and
`home_end`, one at the end of the page `/`.

## Icons and tips

[`aulora_web_ui::icons`](crates/theme/src/icons.rs) names every icon, and `icon(icons::HASH)` draws one in the size
and color of the text beside it. Most are the desktop's files, and the rest are in [`crates/theme/icons`](crates/theme/icons/shield.svg).
The page has all of them in one hidden drawing, so an icon costs a view only its name. A new one is a file and a line
in that list.

Screen readers skip icons. A button that shows only one is an `IconButton`, whose label is read out and is its tip. Any
other control gets a tip with `data-tip`, besides its own label. `empty(icon, text)` stands in for a list without
anything in it. The rail's icons are in [`glyph`](crates/shell/src/frame.rs), by the name of the feature.

## Signing in

[`aulora-api-client`](../crates/api-client/README.md) decides each step.
[`features/identity`](features/identity/src/sign_in.rs) draws it. A browser adds this:

- The session is in a cookie that no script can read, so no code here has a token.
- A visit to a provider ends the page. What it needs afterwards waits in `sessionStorage`: see
  [`visits.rs`](features/identity/src/visits.rs).
- The way back from a provider and the link in a password mail have a secret in the fragment. `arrive()`
  takes it out of the address before anything else runs.
- The browser takes the cookie of every answer, also of one that nobody waits for any more. So requests
  that can sign someone in go one at a time, and a session that was given up is ended.
- Signing out deletes what this browser stored, says so if it can't confirm that, and starts the next
  person at the beginning.

## Chat

[`aulora-client-chat`](../crates/client-chat/README.md) has the rules that every client shares.
[`features/chat`](features/chat/src/lib.rs) adds what a browser needs:

- **Messages.** A [room](features/chat/src/room.rs) goes on from the last event that this browser stored,
  so a channel shows before the server answers. Older pages come from the store first.
- **Sending.** The [outbox](features/chat/src/outbox.rs) stores a message and clears its draft in one step,
  then sends it under one ID until there is an answer, also after a reload.
- **One's own messages** stand on the left like all others, or on the right for whoever chooses that in the
  settings. The choice stays in this browser.
- **Files on their way.** A message whose files haven't all arrived [waits](features/chat/src/parcel.rs) above the
  field with them, and later messages go ahead of it. What draws it comes with the part that uploads. Closing its thread stops nothing. A reload loses the files,
  so the browser asks first, and the words come back into the field.
- **Emojis.** [`aulora-client-emoji`](../crates/client-emoji/README.md) has the list. The
  [picker](features/workspace/src/emoji_picker.rs) and the list are a part that loads when someone opens the
  picker, types a `:code:`, or in the background. What stays in the first screen is
  [`emojis()`](features/workspace/src/emoji.rs): the ones used last, for reactions, and what finds a code in a
  text. A new use needs only `<EmojiPicker open on_choose />`. A right click, Shift+F10 or a finger that rests on
  an emoji offers its skin tones, and for two people one each.
- **Search.** The [index](features/chat/src/search.rs) fills in the background, one page every half
  second. A search in one channel reads the past of that one first, and then what is new in the others. While
  nobody searches, the channel on screen comes first. A search everywhere begins with what is new. An open search
  shows what it finds as the pages come. Each hit is read from the server before it is shown. What fills the index
  is in a part of its own. A search that comes first says that it waits, and goes on without it if it can't be
  loaded.

- **The list.** Channels and categories [move](features/chat/src/arrange.rs) by dragging, with Alt and the
  arrow keys, and from the menu. [`arranged()`](features/workspace/src/order.rs) shows a move at once and
  takes it back if the server refuses it. A folded group still shows what is open and what is unread. Which
  ones are folded is stored like a draft: encrypted, for this account in this browser.

A quote isn't stored with its words, because the quoted message can be deleted without an event about
the message that quotes it.

## Boards

[`aulora-client-board`](../crates/client-board/README.md) has the rules that every client shares.
[`features/board`](features/board/src/lib.rs) adds what a browser needs:

- **Moving a card.** By [dragging](features/board/src/drag.rs), with the arrow keys on its handle, or in a
  dialog. All three make the same move, and a screen reader hears where the card went.
- **Changing a card.** [`Whole::change`](features/board/src/card.rs) shows a change at once and sends one
  at a time. After a conflict it goes over the card as it is by then.
- **Reading first.** What only changes something, such as the editor of the description and most dialogs, is a
  part of its own: see [`tools.rs`](features/board/src/tools.rs). It comes with its first use, or in the background.
- **Links.** A link names only a kind and an ID. The card [asks](features/board/src/facts.rs) for the title, and
  whoever may not see the target reads "A note" or "A file".
- **Texts.** The [description](features/board/src/words.rs) is a draft until it is saved. If someone else
  changed it, their text stands beside it. A change to a comment or a message is a draft too. So is a
  [new card](features/board/src/adding.rs), also half a title in the field. If its column is gone, it stands above the
  others under ["What didn't get in"](features/board/src/strays.rs), where it can be put into another one, copied or
  thrown away. And so is a [line for the checklist](features/board/src/checklist.rs) until the server has it: after a
  reload it stands there with "Try again", and its ID keeps it from being added twice. What is still in the field, or
  back in it because the server refused it, is there again too once the card is opened.

## Notes

[`aulora-client-notes`](../crates/client-notes/README.md) has the rules that every client shares.
[`features/notes`](features/notes/src/lib.rs) adds what a browser needs:

- **The library.** One [list](features/notes/src/shelf.rs) of all notes makes every view of it. A note goes
  into a folder by dragging or in its dialog.
- **Writing.** The [editor](features/notes/src/write.rs) is the browser's own text field. Buttons and keys
  change its text as typing does, so the browser's undo takes them back. The keys are those of 1.x. It saves after a pause, and what
  isn't saved is a draft. The draft also has the lines that its author wrote themselves. Whoever may not see the
  notes any more can copy those, and nothing of the note.
- **Together.** Where nobody typed, the other person's changes show up at once. Where both did, their
  version stands beside it, line by line.
- **Losing the notes and getting them back.** The library, what a search has found and every open dialog go at once.
  A page that is still open has the notes again when the right or the add-on returns, as every view has.

## Files

[`aulora-client-files`](../crates/client-files/README.md) has the rules that every client shares.
[`features/files`](features/files/src/lib.rs) adds what a browser needs:

- **Lists.** One [list](features/files/src/lists.rs) is open at a time, and follows its own stream. "Recent" has
  none, so it is read again when one's own files change, after a break, and once a minute while it is on screen.
- **Saving.** Content goes up like an [attachment](features/attachments/src/tray.rs). Then
  [one request](features/files/src/saving.rs) makes a version of it. It is sent again under the same ID until there is
  an answer, and the browser asks before the page is left meanwhile. Nothing of it is kept over a reload. It names the
  version that was on screen when the button was pressed, so whoever saved since is never overwritten. If a file changes
  or goes away on the disk while it is sent, the upload ends and says so, and nothing of it stays on the server. Chromium
  refuses to read such a file by itself. Firefox doesn't, the WebKit of the tests on Linux never ended the request, and no
  page can ask which kind of browser it has. So [each part is read](features/attachments/src/sums.rs) into memory, at most
  six at once, gets a sum and is sent from there. The whole file is read once more before the end.
  What this can't see is a file that grows between being picked and being sent: the browser still knows the old size. The
  test records what each one does then.
- **A whole folder.** The browser gives everything in it. What is hidden stays out, and what systems leave there. It has
  [one line](features/attachments/src/folder.rs) that says how far it is, one question about the places of its photos,
  and one button for a new try. Two files are on their way at once, at most 2,000 belong to it, and nothing of it is kept
  over a reload. By default the server takes 300 uploads at once from one person and then 10 a second
  (`UPLOAD_RATE_LIMIT`). After that a folder waits, says so, and goes on by itself. So does a single file. A folder that somebody drops onto the page isn't taken, because no test here can
  drop a real one. The page leads to the button instead.
- **The place of a photo that is here.** Before somebody new can open a picture, a film or a sound, by a move or by sharing it, the server
  [looks at it](features/files/src/passing.rs) and at its older versions. The person can give the others a clean copy.
- **The place of a photo.** One's own files stay as they are. Before others can open a new one, the tray
  [asks once](features/attachments/src/care.rs) about everything that was picked together.
- **Pasting.** The tests paste a picture with the keys only in Chromium. In Firefox the test looks at what the
  browser offers and leaves out the rest if that is no picture, because Firefox without a window may keep
  only text on its clipboard. So with the keys this was never proven in Firefox, and not at all in Safari. What
  the client does with a pasted file is tested in all three.
- **Every kind of file.** The server decides by the content what a file is. One that nothing here shows has its name,
  its size and "Save to disk", and is never opened.
- **One file.** [Pictures and texts](features/files/src/file.rs) are shown up to 1 MB of text. Two versions that wait
  for a decision are shown with author and time. The desktop app decides.
- **Films and sounds** play in [the browser's own player](features/files/src/player.rs), which begins before all of it is
  here. If its address ends meanwhile, it goes on at the same place with a new one. Which kinds play is up to the browser.
- **Documents, slides and tables.** The server reads them out of the file, and [one part](features/files/src/paper.rs)
  draws them, with [another](features/files/src/sheet.rs) for tables. The answer is
  [read by hand](../crates/client-edit/src/read.rs), because the decoders of all types of a document weighed more than
  what draws them. Numbers of lists, colors and fonts are left out, and the page says that it can look different elsewhere.
  Whoever reads a table keeps their sheet and their cell when someone saves the file.
- **The pages of a PDF.** The server draws them too. [The viewer](features/attachments/src/pages.rs) loads what is near,
  and has the text of each page for screen readers and for copying. It takes a file or an attachment.
- **Search.** [By name](features/files/src/search.rs), on the server. It looks at some thousand names at a time, so the
  page says if older files haven't been looked at yet.

[`Grid`](crates/ui/src/grid.rs) from `aulora-web-ui` is a table of any size for all features. It has only the cells near its
viewport in the page, one stop for Tab, and the arrow keys inside.

- **Google Drive.** [One part](features/files/src/google.rs) has what somebody picked, their documents at Google to read,
  how the link of a file stands, and notices. It comes only for people who have connected Google, which they do with their
  other accounts. Whatever needs a decision, the desktop app has.
  Only ending a link for good is here too, for whoever may.

### Google Drive with a real account

The tests play what Google would answer, so they prove nothing about Google. Somebody with an account has to try it once
before a release, and [one list](../../docs/rust-redesign/google-account-checks.md) has all of it, for every client.

## Administration

[`features/workspace`](features/workspace/src/admin.rs) has the list of the pages, who may see each, and those
about the workspace. [One of them](features/workspace/src/features.rs) switches boards, notes and the like on, and
says what the server lacks for each. A new server leads there from the page about mail. Four more parts are
loaded only when somebody opens a page of theirs. One has invites, bans and the audit log. The others are:

- [`features/server`](features/server/src/lib.rs), for owners: how the server is, storage limits, variables,
  backups, updates and the license.
- [`features/bots`](features/bots/src/lib.rs): webhooks, bots with their code, variables, rights and logs, and
  tokens for AI clients. One bot is a part of its own, because its editor and logs weigh more than all the
  lists. An AI client can write a revision and never deploy it, so
  [one dialog](features/bots/src/approve.rs) shows a person every line that differs from what runs now, and
  what the bot may do.

The [audit log](features/workspace/src/log.rs) says in words what happened and what changed. On a person's page
[one dialog](features/workspace/src/why.rs) shows what they may do, and which role or exception decides it.

The words, who may do what, and the checks before a request are in
[`aulora-client-settings`](../crates/client-settings/README.md), which has nothing of the web in it.
[`asked.rs`](features/workspace/src/asked.rs) is what the pages have in common: it asks again after an event,
says from when an answer is while there is no connection, and leaves alone what somebody is typing. If someone
else changes the same text meanwhile, both stand there, and the person chooses.

## Pictures of people

[`face` and `emblem`](features/workspace/src/face.rs) draw somebody's picture and the logo of the workspace, wherever a
name stands. Without an uploaded one there is the picture that belongs to the account, drawn by
[`aulora-client-avatars`](../crates/client-avatars/README.md) as in 1.x. The first screen has only the
[place for it](crates/ui/src/avatar.rs), in its size from the first moment. What stands in it is
[drawn by a part](features/workspace/src/paint.rs) that is the first to load. An uploaded picture is loaded once it is
nearly on screen, and stays with the page: an address of the server ends after five minutes. If it can't be loaded,
the generated one stands there.

[`portrait.rs`](features/workspace/src/portrait.rs) chooses one's own picture and the logo. Nothing goes up that says
where it was taken.

## Notices

[`aulora-client-notices`](../crates/notices/README.md) decides for every client what is announced.
[`features/notices`](features/notices/src/lib.rs) adds what a browser needs:

- **The rules.** They are a part that is loaded two seconds after the first screen. [`page.rs`](features/notices/src/page.rs)
  shows them this page's connection and lists, and [`engine.rs`](features/notices/src/engine.rs) carries out
  what they decide. The chat's number then leaves out what someone doesn't want to hear of.
- **The settings.** Few people open them, so they and the menu of a channel are another part. They reach the
  engine only through [`rules.rs`](features/notices/src/rules.rs). A direct call would tie both parts together.
  They show and change what is stored in this browser before the engine is there. The rest follows with it.
- **For you.** [`list.rs`](features/notices/src/list.rs) draws what waits, as a part of its own that also goes
  through `rules.rs`. The rules have the list, which is the server's, so it is the same on every device.
- **Several tabs.** Each decides for itself, but [one of them](features/notices/src/stage.rs) shows and plays
  for all. A notice is a card in the page that has the focus, and otherwise the system shows it.
- **Sounds.** All are made in [`sound.rs`](features/notices/src/sound.rs), also those of a call. The calls feature
  says when with `call_sound`, `silence` and `declined`, and somebody's switches and volume decide.
- **Closed pages.** [`device.rs`](features/notices/src/device.rs) turns push on after a click, and registers this
  browser again at every visit. A push is empty. The service worker asks the server for its kind and says only
  that there is something, or that someone calls. A page that is open decides instead, with words.
- **Quiet times.** The service worker gets the times for four weeks ahead, and not the rule for them. A browser
  can insist on showing something for a push, and then it comes without a sound.
- **One channel.** `<ChannelNotices shell channel />` has the choices of a channel, for any dialog.

## Budget

Most of a view's weight is generic code that the compiler writes again for each use. So take
[`Show` and `For`](crates/ui/src/once.rs) from `aulora-web-ui`, commands through `act` and `run`, and no
`parse::<f64>()`, which brings 13 kB of tables. Write an `f64` with [`px` or `decimal`](crates/ui/src/lib.rs) and
never with `{}` or `to_string()`: that brings 20 kB, about 7 kB of what is downloaded. So does an `f64::clamp` whose
limits the compiler doesn't know, because its panic writes them. Read
JSON only with `read` and `decode` from [`aulora-api`](../crates/api/src/plain.rs). The readers of `serde_json` write
code for each type to take a struct from a list too, and to say in words what is wrong. The first screen lost 30 kB
without that and with [the facts of calls](apps/web/src/lib.rs) in their part. A single call of one brings all of it back:
signing in weighed 40 kB as long as only its answers were still read that way, and 25 kB since. Whoever needs one field of a large answer takes `ask_as` and
reads only that: the titles of links on a card cost 11 kB when their code could read whole meetings and files. `tests/weigh.sh` shows what a part consists of.

| Part | Limit, Brotli |
| --- | --- |
| First screen of the signed-in client, Wasm | 550 kB (now 546 kB) |
| Guest page, Wasm | 69.9 kB (now 69.4 kB) |
| Guest page, later: the call | 95.9 kB (now 94 kB) |
| Guest page, when chosen: what covers a room | 8.4 kB (now 8.2 kB) |
| Fonts | 120 kB (now 118 kB) |
| When chosen: the noise network | 175 kB (now 170 kB) |
| When chosen: what finds a person | 211 kB (now 205 kB) |
| When chosen: what covers a room | 7.9 kB (now 7.7 kB) |
| Later: signing in | 26.3 kB (now 26 kB) |
| Later: people and invites | 37 kB (now 32 kB) |
| Later: pictures of people and the logo | 32.5 kB (now 32 kB) |
| Later: settings, with groups and other servers | 48 kB (now 43 kB) |
| Later: going somewhere by name | 18 kB (now 13.5 kB) |
| Later: who is here | 32 kB (now 26 kB) |
| Later: emojis, of which the list is 31 kB | 67.5 kB (now 65 kB) |
| Later: joining | 12 kB (now 9.5 kB) |
| Later: one's threads, and filling the index | 21.3 kB (now 20.7 kB) |
| Later: administration | 49.7 kB (now 42 kB) |
| Later: invites, bans and the audit log | 45 kB (now 35 kB) |
| Later: the server, for its owners | 54.1 kB (now 46 kB) |
| Later: webhooks, bots and tokens | 23 kB (now 20 kB) |
| Later: one bot | 65.5 kB (now 62 kB) |
| Later: connected accounts | 31 kB (now 28 kB) |
| Later: the calendar | 54 kB (now 49 kB) |
| Later: dialogs of the calendar | 54.1 kB (54 kB at the last count) |
| Later: GitHub | 84.2 kB (now 74 kB) |
| Later: GitHub under messages | 28 kB (now 26 kB) |
| Later: boards | 80 kB (now 46 kB) |
| Later: one card | 85 kB (now 57 kB) |
| Later: the list of boards, and the search in it | 25 kB (now 21 kB) |
| Later: changing a card, and the filter's choices | 27 kB (now 25 kB) |
| Later: settings of a board | 21.7 kB (now 21 kB) |
| Later: the library of notes | 49.3 kB (now 48.1 kB) |
| Later: one note | 50 kB (now 39 kB) |
| Later: calls | 64.6 kB (now 63 kB) |
| Later: choosing devices | 28 kB (now 28 kB) |
| With the first call: its engine | 60.2 kB (now 58.8 kB) |
| With the first call: its small window | 15 kB (now 14.5 kB) |
| With the first call: its stage | 18 kB (now 13.5 kB) |
| With the first transcript: the way of a voice | 9.5 kB (now 9 kB) |
| Later: moderating a call | 10 kB (now 9.5 kB) |
| Later: meetings | 37.5 kB (now 35 kB) |
| Later: who waits for a meeting or a call | 6.5 kB (now 5.5 kB) |
| Later: planning a meeting | 19.5 kB (now 16 kB) |
| Later: links for guests | 17 kB (now 15.5 kB) |
| Later: one transcript | 38 kB (now 34 kB) |
| Later: the list of transcripts | 20.5 kB (now 18 kB) |
| Later: settings for transcripts | 17 kB (now 14 kB) |
| Later: what the parts of meetings share | 40 kB (now 28 kB) |
| Later: what calls, their stage and meetings share | 35 kB (now 34 kB) |
| Later: showing attachments | 30 kB (now 21 kB) |
| Later: uploading | 20 kB (now 19 kB) |
| Later: a whole folder | 22.5 kB (now 22 kB) |
| Later: what these two share, with what takes places out of photos | 71.7 kB (now 71 kB) |
| Later: lists of files | 30 kB (now 27 kB) |
| Later: the pages of a PDF | 26 kB (now 24 kB) |
| Later: documents and slides | 22 kB (now 20 kB) |
| Later: tables | 32.6 kB (now 32.0 kB, and 27 kB before it wrote numbers as their format says) |
| Later: the versions of a file | 15.5 kB (now 13.5 kB) |
| Later: name, place and people of a file | 22.5 kB (now 21 kB) |
| Later: what a search for files finds | 9 kB (now 8 kB) |
| Later: Google Drive | 38.6 kB (now 38 kB) |
| Later: one file | 29.8 kB (now 29.2 kB) |
| Later: notices | 110 kB (now 103 kB) |
| Later: For you | 20 kB (now 15 kB) |
| Later: settings of notices | 40 kB (now 25 kB) |
| Later: dialogs of channels and messages | 49.7 kB (now 48.5 kB) |

What two parts have in common is a file of its own, which only those two load. So there is also a limit for
what someone waits for who opens a page first: the first screen, its part, and what that shares with others.

`wasm-split-cli` also puts small shared files together, and then every part that needs one of them loads all of it.
So a single call can cost much more than itself: a button on a card only asked whether an account is connected, and
the card then loaded a shared file of 14 kB for it. Leave such things to the part that opens later. A type that only
bigger parts use costs as much: a signal of `Option<&'static str>` brought 16 kB, and a `NodeRef` for a heading 6 kB.
A map with a new kind of value brings its own copy of the code for maps: one from numbers to routes was 4.5 kB of the
first screen. For a few entries, take a list: the readers of a stream, the rows on screen and the names of drafts
are in one. The crates that the apps share count too, because the first screen has the store and the connection.
`tests/weigh.sh` compresses each group by itself. Together with everything else it takes less: nine kilobytes of
functions taken at random were 4.2 kB by themselves, and the first screen lost 1 to 1.8 kB with them.

One card is the largest of them, because it opens beside its board. It grew by 17 kB when boards began to draw in
steps and `--request-cost` went from 4 to 2 kB: the first screen stays small that way, and a card loads 29 files
instead of 20.

The cutter can also move code out of the first screen into a file that many parts share. The first screen is smaller
then, and each page that needs the file is larger. On 29 December 2026 that was 2 kB less there and 5 to 7 kB more for
most pages, while all code together had grown by 7 kB, of which 1.7 kB were in the parts themselves. So the limits of
signing in, one card, a call, a table, one bot and the dialogs of a channel are 0.5 % above what was measured then.
Later that day another 7 kB left the first screen in the same way, and a table and GitHub got their 0.5 % again.

| Opened first | Limit, Brotli |
| --- | --- |
| Signing in | 665 kB (now 662 kB) |
| One card, by its link, with its board | 802 kB (now 789 kB) |
| A call, by its link, with its stage and engine | 801.8 kB (now 798 kB) |
| Something over the page of meetings, with that page | 750 kB (now at most 710 kB) |
| Connected accounts, a group on the page of the settings | 763.9 kB (now 753 kB) |
| An event in the calendar, over the days | 750 kB (now 729 kB) |
| Settings of notices, a group on the page of the settings | 765.5 kB (now 754 kB) |
| Administration | 726 kB (now 714 kB) |
| Settings | 716.6 kB (now 706 kB) |
| Calls, before one is open | 721.5 kB (now 711 kB) |
| A table, by its link | 731 kB (now 727 kB) |
| GitHub | 705 kB (now 702 kB) |
| One bot, by its link | 705.5 kB (now 702 kB) |
| A dialog of a channel or message | 714 kB (now 704 kB) |
| Any other page | 700 kB (now at most 694 kB, for the rules of notices) |

[`budget.mjs`](tests/budget.mjs) fails the job `size` above these. The build of the server's image is some bytes
larger, and only names a part that is over. Near the limit, move something that the
first screen doesn't need into a part instead of raising it.

What a feature tells the others belongs to the first screen, and its part fills it in: see
[`rooms.rs`](features/calls/src/rooms.rs). Otherwise whoever asks it one thing downloads all of it.

[`parts.rs`](apps/web/src/parts.rs) names the parts: signing in, people and invites, settings,
administration, and more. `on_first_use` draws a dialog that is in one when somebody
opens it. If one can type into it at once, as in a search, only what stands below the field comes later: see
[`dialogs.rs`](features/chat/src/dialogs.rs). `wasm-split-cli` cuts the client apart at those functions. What
several parts share comes in files of its own, and small ones are joined, even with the first screen. `--request-cost`
in [`build.sh`](build.sh) says how small: a lower number makes more files, and each page loads less that it doesn't
need. A part is loaded when it is
opened, or in the background three seconds after someone is connected, so that it also opens without a
connection. The pages about the server and about bots only come when somebody opens them. If a part can't be
loaded, its page says so and offers another try.

An open channel stays in the first screen. As a part of its own it saved 133 kB there, but the messages of a
channel came 90 to 237 ms later on a first visit with 80 ms to the server and back
([run 52308862116](https://github.com/chark1es/Aulora/actions/runs/52308862116)).

Leptos uses one type for all views (`--cfg erase_components`). That saved 60 kB. On a processor slowed down
four times, scrolling 14,400 pixels cost 1,194 instead of 1,143 ms of work. The start (576 and 578 ms), a
change of view (33 ms) and typing a letter (4 ms) stayed the same ([run
52231624439](https://github.com/chark1es/Aulora/actions/runs/52231624439)).

The browser's own tables of letters serve the search. `url` has none for foreign letters in domain
names, because the browser has written such a name in ASCII before the client sees it.

## Licences

`/licences.html` says who made what is in the client, and under which licence. It is a page of its own without a
script, so anyone can read it, also without an account, without a connection or in a browser that is too old. The
sign-in page and the settings lead to it.

- [`release.py`](../deploy/release/release.py) collects it from Cargo's metadata each time that the client is built, so
  it can't be out of date. It is the same list as the one in the proxy's image. A package without a text stops the
  build, until someone adds one to [`deploy/licenses/web`](../deploy/licenses/web/leptos.txt).
- What is no package goes into `licenses/*.txt` beside the crate of ours that has it, as for the
  [emojis](../crates/client-emoji/licenses/UNICODE.txt).
- [`tests/licences.py`](tests/licences.py) asks `cargo tree` for the packages, and fails if the page of a built client
  lacks one, or if there is a program that nobody named.

## Browsers

The client needs **Safari 16, Chrome or Edge 108, or Firefox 102**. [`boot.js`](crates/bundle/src/boot.js) looks before it
loads anything, and says so in words. By MDN's compatibility data of 17 December 2026, these decide:

| What | Safari | Chrome | Firefox |
| --- | --- | --- | --- |
| Wasm under a policy without `unsafe-eval` | 16 | 97 | 102 |
| `AbortSignal.timeout` | 16 | 103, complete in 124 | 100 |
| `dvh`, for the height of the page | 15.4 | 108 | 101 |
| Web Locks, one tab at a time in the store | 15.4 | 69 | 96 |
| `inert` | 15.5 | 102 | 112, but hidden views can't be reached before that either |
| References in Wasm | 15.1 | 96 | 79 |

Older ones than Safari 17, Chrome 114 and Firefox 125 draw tips below dialogs. CI runs only current engines, so nobody has
tried the oldest ones.

## When the client fails

A failure in the client's own code ends all of it, although the page still takes what people type. So the
page then says that it has stopped, and offers to reload: see [`crash.rs`](crates/client/src/crash.rs). The
place in the code is in the browser's console. Every browser test fails if this happens, or if an error or a
promise is left without anyone to catch it.

**The error log** is in the settings and on the page for signing in. [`log`](crates/client/src/log.rs) keeps the last
200 things that went wrong in memory: requests and commands that failed, the state of the connection, parts that
couldn't be loaded, and errors that nobody caught. After a crash, the next page knows the place in the code. The page
takes out addresses, links, IDs and passwords by [the rules of all clients](../crates/client-log/README.md), and shows
the whole report before anybody copies or saves it. Nothing is sent, and signing out empties it.

The usual cause is a value that is read after its view is gone. After an `await`, use `try_get_untracked` and
its like, and read what you need before it. State that lives as long as the page is a
[`Shared`](crates/shell/src/shared.rs), whose signal nobody can lose.

A quieter fault is an effect that never runs again. `memo.track()` only names the memo as a source. If nobody else
reads it, it is never worked out, so it hears of nothing, and the effect sleeps for good. Use
[`follow`](crates/ui/src/lib.rs), or read the memo with `memo.with(|_| ())`. A signal can be tracked.
[`memos.mjs`](tests/memos.mjs) finds this in every check.

## An account in memory

IndexedDB answers only later, so [`crates/storage`](crates/storage/src/lib.rs) holds the whole
account in memory and stores its changes. Synthetic messages of about 80 characters, searchable, in
channels of 500, on CI machines (runs 52207788757 and 52209709123):

| Messages | Browser | Open | Wasm memory | JS memory | Newest page of a channel |
| --- | --- | --- | --- | --- | --- |
| 10,000 | Chromium | 91 ms | 6.3 MB | 16.1 MB | 1 ms |
| 10,000 | Firefox | 62 ms | 6.3 MB | not reported | 3 ms |
| 10,000 | WebKit | 107 ms | 6.3 MB | not reported | 3 ms |
| 100,000 | Chromium | 953 ms | 48.9 MB | 53.5 MB | 1 ms |
| 100,000 | Firefox | 531 ms | 48.9 MB | not reported | 2 ms |
| 100,000 | WebKit | 922 ms | 48.9 MB | not reported | 2 ms |

Every run of `rust-web.yml` prints these for each browser. Phones still need measuring.

Of a call with a transcript, the server never gets the sound. [`voice.rs`](crates/call/src/voice.rs) sends
the person's own microphone to the transcriber, for members and guests alike. The browser runs
[`voice.js`](crates/call/src/voice.js) beside the page for that. It is the only script that isn't written
in Rust and takes part in a call, and the pages name it in `<meta name="voice">`.

Views wait for the store to open. When a page is hidden or goes away, the writes that IndexedDB
hasn't confirmed go to `localStorage`, still encrypted, and the next start applies them unless
something newer was stored: see [`journal.rs`](crates/storage/src/journal.rs).

## Layout

| Path | What it is |
| --- | --- |
| [`apps/web`](apps/web/src/lib.rs) | The signed-in client: the shell and the list of features |
| [`apps/guest`](apps/guest/src/lib.rs) | The guest page. A separate program: no member cookie, no stored data, none of the client |
| [`features/identity`](features/identity/src/lib.rs) | Signing in, the account's settings, and the server's mail and sign-in settings |
| [`features/connections`](features/connections/src/lib.rs) | Accounts at GitHub, Google Calendar and Google Drive, and an owner's GitHub App. Other sections ask [`links()`](features/connections/src/model.rs) what is connected |
| [`features/github`](features/github/src/lib.rs) | What waits at GitHub, repositories, issues and pull requests, a card made from one, and what is [under messages](features/github/src/cards.rs) with a link |
| [`features/calendar`](features/calendar/src/lib.rs) | A day, a week, a month or a list with the events at Google and the meetings, the form for an event, and answers to invitations |
| [`features/workspace`](features/workspace/src/lib.rs) | Joining, people, channels, roles, invites and the audit log |
| [`features/chat`](features/chat/src/lib.rs) | Channels and conversations |
| [`features/calls`](features/calls/src/lib.rs) | Being in a call: joining, ringing, the bar and the stage |
| [`features/meetings`](features/meetings/src/lib.rs) | Planned meetings with their doors, guests with their links, and transcripts |
| [`features/notices`](features/notices/src/lib.rs) | What someone is told about, sounds, push and devices |
| [`crates/client`](crates/client/src/lib.rs) | The page's socket and requests, driven by [`aulora-api-client`](../crates/api-client/README.md), which also has every [route](../crates/api-client/src/route.rs), and the [feature interface](crates/client/src/feature.rs). No views |
| [`crates/shell`](crates/shell/src/lib.rs) | The frame around the features: gate, session, navigation, kept views, notices, updates, themes and [push](crates/shell/src/push.rs) |
| [`crates/storage`](crates/storage/src/lib.rs) | Runs [`aulora-storage`](../crates/storage/README.md) over IndexedDB, with one Web Lock for each account |
| [`crates/theme`](crates/theme/src/lib.rs) | Ember Loam as CSS, from `aulora-tokens`. One sheet for all features, so a class stands under the heading of one of them, which a test checks |
| [`crates/quiet`](crates/quiet/src/lib.rs) | RNNoise for microphones, with its [licence](crates/quiet/licenses/RNNOISE.txt). It runs beside the page |
| [`crates/cover`](crates/cover/src/lib.rs) | Finds the person in front of a camera, by [`crates/person`](../crates/person/README.md). It runs beside the page too, in [`cover.js`](crates/call/src/cover.js) |
| [`crates/ui`](crates/ui/src/lib.rs) | The components, with the [timeline](crates/ui/src/rows.rs) |
| [`crates/bundle`](crates/bundle/src/main.rs) | Assembles the pages, the service worker and `headers.json`, which says what a server sends with each file |
| [`crates/fake`](crates/fake/src/main.rs), [`crates/harness`](crates/harness/src/lib.rs), [`crates/demo`](crates/demo/src/lib.rs) | For browser tests only |
| [`trial`](trial/leptos/src/lib.rs) | The trial's screens, which the [component checks](trial/tests/trial.spec.mjs) run on |

`./build.sh <package> <name>` writes `dist/<name>`, with `parts` at the end for the released client, and `trial/build.sh` writes the trial to `dist/`.
The [platform checks](tests/harness.spec.mjs) cover storage, the connection, the gate, the worker and
the guest page. The [shell checks](tests/demo.spec.mjs) cover everything around the features.
The [transcripts](tests/web-transcripts.spec.mjs) and [who is in a call](tests/web-calls.spec.mjs) run in the
released client with the fake server, because the real one has none without a transcriber or LiveKit.
What else the real server can't show in a test, such as an account that GitHub confirms, runs with the
fake one too: `tests/web-*.spec.mjs`.
The released client runs with the real server and Postgres: a [stage](tests/real/stage.mjs) puts HTTPS, a
mail relay and an identity provider around them, and can cut the connection or end a stream.
The [licences](tests/licences.py) of what isn't Cargo code are compared with `Cargo.lock` and with the built client.
`rust-web.yml` fails when any check fails in any browser.
