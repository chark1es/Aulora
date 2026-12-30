# What the phones show

`aulora-screens` decides what the Android and the iPhone app show, and what a tap means. It has no JNI, no
UIKit and no network, so all of it runs in host tests. Only `stores`, `chores` and `copies` touch the disk. The
desktop has its own screens.

| Module | What it does |
| --- | --- |
| [`Client`](src/lib.rs) | Runs `aulora-account`, goes where that leads, and describes the lists |
| [`enter`](src/enter.rs) | The steps of adding a workspace, and what their buttons mean |
| [`arriving`](src/arriving/mod.rs) | What 1.x has left on this phone, links that open the app, and the way to a newer version |
| [`view`](src/view.rs) | What a screen is made of: a form with fields and buttons, or a list with rows |
| [`panes`](src/panes.rs) | What is open in every workspace |
| [`chat`](src/chat.rs) | A channel, a conversation or a thread: its rows, its field, and what someone can do with a message |
| [`sections`](src/sections.rs) | The parts of a workspace beside its conversations, and what the client needs from each |
| [`notes`](src/notes/mod.rs) | The library of notes, a note to read and to write in, its history, and what others change meanwhile |
| [`paper`](src/paper.rs) | A screen on which someone writes a text that stays: its fields and its buttons |
| [`input`](src/input.rs) | A field for a text that others may change at the same time |
| [`aim`](src/aim.rs) | Which row a finger meant, if the rows of a list have just moved |
| [`rows`](src/rows.rs), [`prose`](src/prose.rs) | Puts the rows of a list together, also those of a longer text with Markdown |
| [`board`](src/board/mod.rs) | The boards: their list, one with its columns, a card, and what someone can change there |
| [`asking`](src/asking.rs) | A question before something happens, and one out of several |
| [`text`](src/text.rs), [`naming`](src/naming.rs) | How a message is formatted, and the names that are offered while someone types |
| [`reacting`](src/reacting.rs) | All emojis, to react with one |
| [`calling`](src/calling.rs), [`before`](src/before.rs) | The call that someone is in, and the page before one in a voice channel |
| [`own_screen`](src/own_screen.rs) | Sharing one's own screen in a call: the system's question, whether its answer still counts, and what every screen says meanwhile |
| [`camera`](src/camera.rs) | One's own camera in a call: the questions before it goes on, front and back, and when it goes off |
| [`seeing`](src/seeing.rs) | The pictures of others in a call: where they stand, how large they are loaded, their way to the screen, and the one for a small window |
| [`files`](src/files.rs) | A file in a message, one that is on its way into it, and a page of a PDF |
| [`sharing`](src/sharing.rs) | Where something from another app goes |
| [`alerts`](src/alerts.rs), [`reach`](src/reach.rs) | Notices of the system, and whether a server can wake this phone |
| [`foryou`](src/foryou.rs) | The list of everything that waits for someone |
| [`finding`](src/finding.rs) | The search for conversations, people and messages |
| [`searches`](src/searches.rs) | What someone searched for last |
| [`pins`](src/pins.rs) | The pinned messages of a conversation |
| [`threads`](src/threads.rs) | The threads that someone follows |
| [`tuning`](src/tuning.rs) | What someone chose for calls on this phone, and what the app keeps of it |
| [`review`](src/review.rs) | A workspace without a server, for whoever reviews the app for a store |
| [`licences`](src/licences.rs) | What others made that is in the app |
| [`services`](src/services/mod.rs) | Planned meetings, the calendar, GitHub, and the accounts at other services |
| [`account`](src/account/mod.rs), [`setting`](src/setting.rs) | One's own account, and the state of all settings |
| [`log`](src/log.rs) | What went wrong on this phone |
| [`stores`](src/stores.rs) | Runs each account's store in a thread of its own |
| [`chores`](src/chores.rs) | Does what files need from the disk, in a thread of its own |
| [`drive`](src/drive/mod.rs) | The files of a workspace: finding them, and showing what they hold |
| [`playing`](src/playing.rs) | The film or the sound that someone plays |
| [`standing`](src/standing.rs) | What stands in for a picture until it is there |
| [`pictures`](src/pictures.rs) | What an app loads, which pictures are in memory, and which leave it |
| [`copies`](src/copies.rs) | Copies of the files that someone adds to a message, until the server has them |

An app tells the client what happened, carries out what it returns, and draws what is open:

| | Android | iPhone |
| --- | --- | --- |
| Drawing | `view()`, the screen on top | `open()`, all of them. A swipe back shows the one below while it lasts |
| Going back | `back()` closes the top one. If it returns false, the app is left | UIKit does it by itself, and `settle()` says how many screens are left |

`place()` says where someone is, by addresses and IDs. [`reopening::Note`](src/reopening.rs) takes that at the next start,
before anything else, and `Note::follow` comes after every call, once the new place is written down. A page can end the app,
and it would do so at every start. So the note lies on the disk until the pages were on the screen for ten seconds, or until
someone went back to a list or left the app. If a start finds it, it opens the lists and says why. The iPhone does this.
Android begins with the lists at every start, so it needs none.

`view()` is always the one on top in `open()`. Every test checks that each time it looks.

## Coming to 2.0

**What 1.x has left.** Start a [`Disk`](src/arriving/disk.rs) with the app. It works in a thread of its own:

1. When it wakes the main thread, hand `Disk::found()` to `Client::found_past`.
2. Call `Disk::look()` whenever the app comes to the front. A phone that nobody has unlocked yet can't read the store of
   1.x, and then this asks again.
3. Pass `Hint::Leave1x` on to `Disk::leave()`, and `Hint::Forget1x` to `Disk::forget()`. The second one comes when
   somebody has deleted their account. Hand `Disk::left_behind()` to `Client::say_left_behind`.
4. Whenever the main thread wakes, hand `Client::signed_in()` to `Disk::signed_in()`. It removes what an earlier start
   couldn't, but nothing of anybody who is signed in.

The workspaces of 1.x stand by name where someone adds one, and below those where they are signed in. Its unsent messages
stand in a list, for everybody before the sign-in, and for one person in their workspace. **None is ever sent by itself.**

| A message goes from the list | When |
| --- | --- |
| "Put into the conversation" | Once this phone's store has the text as a draft. If it can't keep it, the message stays |
| "Don't show again" | After a question |

1.x's sign-ins go from the phone once someone has seen every message in full, copied it or put it away. Without any
message, that is at once.

**Links.** Hand every address that opens the app to `returned`. `aulora://connect?server=…` fills in the address of a
server, and `aulora://invite/<code>` the field for an invite. Any app can open one, so it never goes on by itself. An
invite belongs to the first account that it can be for, and is gone when that one signs out.

**For the review of a store.** Whoever enters `demo.aulora.example` as the address, and then any email and password, gets
a made-up workspace. [`review`](src/review.rs) answers the real client in the place of a server, so these are the real
screens, and nothing for it reaches the network. An app needs no code for this. It has a film, a sound and a text to open, no files to add, and no calls.

**When it ticks.** `Hint::Tick` asks for a short vibration. [`ticks`](src/ticks.rs) says for which taps, so no app decides
that itself.

**A newer version.** `Hint::Store` asks for this app's page in the phone's store.

## Conversations

`Shape::room` says that a screen shows messages. Then `rows` is empty, and an app draws these instead:

| Call | What it is for |
| --- | --- |
| `board(room, now)` | The rows by ID, with something that differs when a row does, who is typing, and the field |
| `said(room, at)` | One row, when the list asks for it |
| `write(room, text, now)` | The field has this text now. `Field::fill` is only there when it needs another one, so that a keyboard that is composing is left alone |
| `send`, `cancel` | The button beside the field, and the one that gives up a reply or an edit |
| `look(room, last, now)` | The last row whose end is in view. It decides what counts as read. Also call it when `wants_look` says so |
| `near_start`, `near_end` | Someone is near an end of the list, and `has_older` or `has_newer` is true |
| `leave_reading`, `reading` | Where someone was in the list |
| `Action::Message` | A tap on a row, with `Does::Choose`, and everything in the list that opens then |

A thread has "Follow" or "Unfollow" among `Shape::buttons` once the server has said which. Whoever writes in one, or is
named in a reply, follows it from then on, so the button can change by itself.

After each call that returns something to do, an app also takes:

- `errands()`, for `Stores::carry_out`. What `Stores::events` returns goes to `stored`. Neither waits for a disk. Only
  when somebody leaves the app, it has to wait for the last words: an iPhone gives time in the background for that, while
  `Stores::watch` is on. Android gives none, so there `Stores::settle` waits for a second at most. If older words had to
  be read first, both are only written down after that answer, so the app hands it on and waits again.
- `wake()`, the time to call `tick`. It is another one after every call.
- `hints()`, after drawing: what to read out, to copy, or to bring into view.

While someone types `@` or `#`, `Field::offers` has names that fit. An app tells where the caret is with `caret`, and
`complete` takes one of them.

## Emojis

The menu of a message offers the six that someone used last, and `Does::PickEmoji` opens all of them. That screen has
`Shape::emojis`: a field with the label `reacting::SEARCH`, and below it what `picker()` describes. Its rows are a
virtual list, whose cells are drawn as they are, with the skin tone in them.

- Once after a start, call `draws_emojis` with `Support::probe`. Say `emoji_columns` whenever the width changes.
- `find_emoji` takes each change of the field, and what a screen reader has to say about it comes as `Hint::Say`.
- `pick_emoji` takes a cell's text, or one of `Picker::choices` after a long press, and closes the screen.
- `emoji_tone` changes the skin tone of all of them, and it is remembered.
- `press_emoji` moves with a keyboard.

While someone writes, `:smi` offers emojis in the same line as names, and a finished `:smile:` becomes one.

## Calls

`with_calls` gives the client what it needs for them: an ID of this installation, a way to make the engine, and `wake`,
after which the app calls `calls_work` soon. A channel or conversation where someone can call has a button in
`Shape::buttons`, and a list says which channels have a call.

`call()` describes the call that someone is in: who is there, the pictures on its stage, what is happening and which
buttons there are. It is the same for its screen, which has `Shape::call`, for the line above other screens, and for a
notice of the system. It stays valid while no screen is open.

- **Microphone.** `Hint::Microphone` comes when someone wants to be heard for the first time, and never before. Answer
  with `microphone`. Whoever says no goes on listening.
- **Sound.** Say with `call_sound` whether the call has the phone's sound. While something else has it, nobody hears
  this person, and what they chose stays.
- **Pictures.** Each `Shown` can name a picture. Say with `show_picture` how large it is drawn, in pixels, and that it
  isn't any more. `engine()` has the newest frame and the levels.
- **Transcripts.** As long as there is a `Call::transcript`, all its sentences have to be on the screen. Say so with
  `notice_shown`: whoever comes into such a call isn't heard before they have stood for three seconds.

## The account and its settings

[`account`](src/account/mod.rs) has the screens of one's own account: profile, sign-in and security, devices, the error
log, and the end of the account. They also work for someone who isn't in the workspace. [`setting`](src/setting.rs)
keeps one `aulora-settings` for each account, for these screens and for every other one that changes a setting:

- **Pages open and close by themselves.** `Pane::settings_pages` names those that a screen needs.
- **Fields** are a `Paper::Setting`, with the page and its fields. What isn't saved goes to the account's sealed store
  within half a second, and is there again after a restart. A password or code never is: it goes through a field of
  `Shape::fields`.
- **The question for the password** or a code opens on top of whatever is open, and what waited goes on afterwards.
  Going back gives it up.
- **While someone signs out** the account shows only that, until the phone's disk knows it. Its screens close, its call
  ends, and it takes no words and no files any more: they would go with it, and nobody would ask.
- **Before someone signs out or deletes the account,** the question says whether unsent messages will be lost. Open
  conversations know that, and the store is asked about all others when the account's screen opens. Boards know it
  about their own texts, changes and files (`Boards::has_unsaved`). If nobody knows, such as before all channels are
  here, or if there is something of both, it says that whatever isn't sent or saved will be lost.
- **An account whose session is over** has a `Lapse` and one screen, `lapsed` in `lib.rs`. Whatever leads into it ends
  there. Its sections write down what was typed and then rest, as without a network, so that the next sign-in finds it.
  Notices, reminders and calls treat it as gone. A section that asks for all accounts takes `Accounts::signed_in`.
- **Someone without a place in the workspace** keeps nothing of it on the phone, also if that happened while the app was
  closed. A part that keeps words in the person's own stream clears them when `is_outside` says so.
- **An account that is deleted** leaves nothing on the phone, also if the server ends the session before it answers.

The page for notifications draws what [`alerts`](src/alerts.rs) knows. A switch there is an `Act::Turn` for this phone or
an `Act::Wish` for all of someone's devices. The volume counts only for the sounds of calls, which the app plays itself.

An app also does this:

| When | What |
| --- | --- |
| `Hint::CopySecret` | Copy it so that the system neither shows it nor passes it on to other devices |
| `Hint::Open` | Open the address in the browser or for a mail, after another `is_link`. Nothing else in the app opens one |
| `Hint::Authenticator` | Open the address in an app for codes, or say that there is none |
| `Hint::Picture` | Let someone choose one picture, make it ready with `chores::portrait` in a thread of its own, and hand it to `Client::portrait` |
| A provider's page was closed | Call `Client::visit_closed` |
| At the start, after an update from 1.x | Hand the `choices` of `Disk::found` to `Client::choices_from_1x`, at every start and also if there are none. It passes them on to the sounds and to the calls. Call `Disk::took_choices` only if it returns true |
| At the start | Say with `Client::version` which version this is, for a copy of the error log |

The error log only takes words that stand in the code, names of questions and commands, and numbers. So no message, name,
address or password can be in it. It lasts until the app ends.

## Files in messages

An app asks for `chores()` after every call, as for `errands()`, and does them in their order in a thread that may
wait for the disk. `owner` in them names the account's folder for copies of picked files.

`chores::Helper` does all of that, and hands back what it means for the client: `carry_out` for each chore, `take` for a
picked file, with the small picture of it if the app made one, `collect` for something that is being loaded.

**Adding.** `Field::may_attach` says whether to offer it.

1. When someone opens the picker, call `choosing`, which asks what the server takes. For each file that they pick,
   `largest` is the limit for `Helper::take`. If it isn't known yet, copy the file all the same.
2. `attach(room, name)` shows the file at once and returns its number. Make a copy meanwhile, because the phone lets the
   app read a picked file only for a moment. `fetching` says how far that is.
3. Hand it in with `picked`, whose `source` is the name of the copy, or say `lost`.
4. Answer each `Chore::Read` with `read`, and with nothing if the copy is gone.

`Helper::take` takes out of a photo or a film where it was taken. If it can't, the copy `asks`: call `ask_about` instead
of `picked`. `Going::question` then stands with the file, with the buttons `SEND` for `send_anyway` and `REMOVE` for
`take_out`. If someone sends the message before that, `Hint::Ask` names the file that needs the focus, and the message
goes after the last answer.

`Field::files` has what goes with the next message, and `Said::going` what a sent message still waits for. Each has a
number for `take_out` and, if `can_retry`, for `try_again`.

**Showing.** `Said::files` has the files of a message. `Does::OpenFile` opens one on a screen, whose `Shape::picture`
names the picture to draw. `File::preview` says what to load for a picture among the messages, and `pictures::Pictures`
keeps those that are shown. `load` brings the bytes of a file or of its small picture as `Chore::Part`, and `wrote` asks
for the next ones. `Hint::Save` asks to load a file and to save it where someone finds it: `collect` it with
`Goal::Hand`. `Done::Holds` then says that a picture of Drive tells where it was taken. Pass it to `ask_before_handing`,
and nothing leaves the app before the answer.

**Until a picture is there,** `standing::stand_in` makes a tiny one from `File::blurhash`, as a file that the system reads.
Draw it as large as the real one.

**Playing.** A film or a sound plays in the row of its message, and on the file's own screen. One of Drive plays on the
screen of the file. It begins with the first parts and loads the rest meanwhile. The part that the player waits for comes
next. The file's bytes decide whether a player gets it, by [`aulora-media-kind`](../media-kind/README.md), and not its name
or what the server says.

1. `File::plays` in a row says how far it is. `Stage::press` is its button: Play, Stop or Try again. `Stage::words` is
   what it says beside that.
2. Hand `chores::Done::Track` to `loaded_track`. Each one asks for the next part.
3. After every call, compare `Client::track()` with what the app's player has. Another one means another player, and
   nothing means none. The player reads from `Track::coming`, in a thread of its own, and begins if `may_play()` says
   so.
4. `Stage::There` in a row and `Shape::plays` on a screen are where the controls stand. The same player goes on when
   someone goes from one to the other. `Action::Watch` opens `Shape::is_film`, a film as large as the window.
5. Pause it whenever `may_play()` says no: during a call, while one rings, behind another app and below another screen.
   It never goes on by itself.
6. Call `cannot_play` if the system's player gives up. If parts were missing when it began, the file goes on loading, and
   `track()` gives another one once all of it is here. Only a player that had everything ends it. If the system says at
   once that it has none for this kind of file, call `no_player`, and the rest isn't loaded.

There is one at most, because the client has room for one. The copy is a file without a name, so nobody finds it, and
nothing is left of it after a crash.

On a phone where a saved file is a file of its own, say so with `saved`. The screen of a film, a sound or a PDF then has
"Open", and `Hint::OpenSaved` asks for another app that can show it. Android does this. An iPhone has the system's sheet,
where someone chooses such an app at once.

**Leaving the app.** `shown(false)` writes down whatever someone has typed, because Android can end the app at any moment
after that. Files on their way go on.

**Stopping.** `is_busy` says whether something is still on its way. Before the system stops the app, call `pause`, and
wait for `Hint::Rested`. `go_on` is for when it doesn't stop after all.

## Sharing from other apps

`share(text, files, now)` opens a list of the conversations where someone can write, on top of everything else. It can
come before the accounts are here. After a tap, the text stands below whatever was written there, and `Hint::Shared`
names the conversation for the files: add each with `attach`, as if it had been picked there. Nothing is sent by
itself. Keep the files while `is_sharing()`, and until the hint has come.

## Sections

The first screen of a workspace has a row for each of its sections, above the channels: those that the server calls
available for this person and that this version has. Everything about one is in a module of its own. How to add one is
at the top of [`sections`](src/sections.rs).

### Writing a text that stays

`Shape::paper` says that someone writes here, such as a note or the title of a card. Others can change the same text
meanwhile.

| Call | What it is for |
| --- | --- |
| `page_is_new(account, paper)` | The app has built the screen, so its fields are empty. Also after a rotation |
| `page(account, paper, now)` | The fields, and the buttons. Ask again after every call. `View::rows` stand below them |
| `wrote_page((account, paper, field), typing, now)` | The field has this text now, with this selected, and the keyboard is composing or not |
| `chose((account, paper, field), chosen)` | Only the caret or the selection moved |
| `take_offer((account, paper, field), name, now)` | Someone took one of the names on offer |
| `mark((account, paper, field), format)` | One of `paper::FORMATS`, the buttons for Markdown. Put what comes back into the field as if someone had typed it, so that the system can undo it |

`Field::fill` is only there if the field needs another text, and never while the keyboard composes: what others wrote
then waits, and both become one text afterwards. After a fill, the app calls `wrote_page` as if someone had typed it.

`Page::starts_in` is the field that someone begins in. Follow it once, when the screen was opened, and not after a
rotation. What is pasted into a field of one line loses its breaks: `input::one_line` turns them into blanks.

The buttons of such a screen are in the `Page` and not in the `Shape`. They change while someone types, and another
shape is another screen, which would take the field away.

## Rows, questions and choices

Most screens are a list or a form, and need nothing drawn for them. Put a list together with [`rows`](src/rows.rs).
Besides its words, a `Row` can have:

| Field | What it is |
| --- | --- |
| `check` and `sign` | A tick, a switch, or one out of several. A tap changes it, and the row comes back with the new value |
| `face` | A person or a workspace: an uploaded picture, or letters on a color, and whether they are there |
| `color`, `depth` | A dot, and how far it is indented |
| `more` | What a long press does, and a button at its end. Its name is only “More”, so it opens a menu or a question and changes, sends or discards nothing by itself. The tests look at that on every screen |
| `is_danger` | It takes something away. Say that in its words too |
| `prose` | It is a piece of a longer text |
| `wide` | A picture as wide as the list, such as a page of a PDF. Its words are only for a screen reader |
| `cells` | It is a row of a table, with all of its words in cells beside each other |

- **Before something happens** that can't be undone: `Action::Ask`, with the words and with what happens then.
- **One out of several:** `Action::Pick`. It opens a list, and a tap there closes it and does what was chosen. For three
  or fewer, rows with `Sign::One` under a heading are quicker.
- **Something to write:** `Shape::paper`.

What changes while a screen is open belongs into its rows or its `Page`, and never into its `Shape`: another shape is
another screen, and takes the keyboard away. Only the buttons may change.

### Notes

`aulora-notebook` decides everything about notes, and [`notes`](src/notes/mod.rs) says what each screen shows.

- **Reading comes first.** `Pane::Note` is a list whose rows have `Row::prose`. "Edit" opens `Pane::Write` above it,
  which is a `Shape::paper`. Leaving that saves.
- **Folders and tags** remember how they were when someone began. If somebody else changes the same meanwhile, the
  screen says so and asks. Neither answer is the main button, because the keyboard presses that one.
- **The rows of a text aren't made anew with every letter,** only with the next pause: nobody sees them then.
- **The order of the lists** is what someone chose under "Sort by": last changed, last made, or by title. It holds for
  every list of this account, and the notebook keeps it on the device.
- **After a restart** the library, the note and its fields are open again. What someone wrote is a draft in the store.
- **When access ends,** every screen of notes closes, on every stack. The person's own lines are offered for copying.

## A server that never stops sending

An app hands everything of the network to `hear_some`, and never all of `Net::events` at once. If that says that there is
more, the app comes back after `TURN` milliseconds, and its main thread does everything else before that. Otherwise one
broken or hostile server would freeze the app for all, and nobody could sign out of it.

## Search

`Kind::Search` among a list's fields asks for a field above its rows. An app reports every change of it with
`search`, and `searched` says what is in it. That can change without the keyboard, when someone takes one of their last
searches, so the field follows it. `Row::marks` are the words in a message that were found. Each result is a row whose `at` says when it was, in the phone's own
way of writing that.

The index on the phone is filled a channel at a time, the newest first, and only while the app is in front. While the
search is open that is quick. Otherwise it is slow, for the workspace that is shown, and only if the phone can spare
it: tell `limits(metered, saving, now)` whenever either may have changed. On an iPhone those are the network path's
`isExpensive` or `isConstrained`, and Low Power Mode.

Texts say “this phone”. An app passes in only what it says about a certificate whose issuer the phone doesn't
know, because that names the system's settings.

## Boards

Most screens of boards are ordinary lists, questions and texts. An app has to draw two things of their own:

**A board.** `Shape::wall` names it, and `rows` is empty.

| Call | What it is for |
| --- | --- |
| `wall(account, board)` | The names of the columns with their counts, which one is in view, and the rows of each by ID, with something that differs when a row does |
| `walled(account, board, column, at)` | One card, when the list of its column asks for it, with what a tap and a long press do |
| `show_column(account, board, column)` | Someone swiped to this column. It ticks if it is another one |
| `drop_card(account, board, card, (column, below), now)` | Someone dragged a card, and let it go above these rows, as they saw them |

[`board::drag`](src/board/drag.rs) decides what a finger means that carries a card: where the gap goes, and when the next
column comes into view. While a card is carried, the rows stay as they are, whatever others do. So the place is named by
the rows below it, and the first one of them that is still there counts.

Everything that dragging does is in the menu of a card too, for whoever can't drag. `Tile::spoken` has a whole card for
a screen reader, and `Head::spoken` the name of a column.

**A new card that the server didn't take** stays in its column. A tap, a long press, the button and the action of a screen
reader all open the same menu: try again, copy, or discard, which asks first, because nobody else has the words.

A touched notice about a card opens the card on its board, and none comes for a card that is open in front.

**A calendar.** `Shape::day` asks for that of the phone and says where it begins. `choose_day` takes the chosen day.

**Photos and files for a card.** `Hint::Choose` asks to let someone choose. Then it goes as for a message, except that
`attach_to_card` takes the place of `attach`, and stops at the most that a card takes, before anything is read. `ask_about`, `picked`, `lost` and `read` are the same.

## People and channels

[`people`](src/people/mod.rs) and [`channels`](src/channels/mod.rs) are parts of their own. Their rules are in
[`aulora-people`](../people/README.md) and [`aulora-settings`](../settings/README.md).

- **Members, a profile, a private note, a new conversation, one's own status, an invite, timeouts and bans** are
  lists and texts. An app draws nothing for them. `Kind::Find` stands above a list of people, and the keyboard waits
  for a tap there: ask `Kind::opens_keyboard`.
- **The members of a conversation:** `Action::OpenMembers`, for a swipe from it against the way that goes back, and in its
  menu for whoever can't swipe. A private channel and a conversation show [their own people](src/people/inside.rs), and
  a public channel everybody. A thread has none.
- **A channel's menu** is what `Row::more` opens on the first screen of a workspace.
- **Pictures of people:** `Face::drawing` has the generated one as shapes, for as long as there is no uploaded one. Draw it
  on `surface-3`, and keep it by `seed` and size.
- `Hint::Share` hands a text to the system, for another app.

[`keeping`](src/keeping.rs) seals words that nobody has saved, for a part whose rules have no draft of their own.

## Meetings

[`services`](src/services/mod.rs) runs one `Services` of [`aulora-connections`](../connections/README.md) for each account,
also while no screen shows it. Its work goes to the store with everything else, and its orders to the account's outbox.

- **Tell it the time zone** with `use_zone`, at the start and whenever the app comes to the front: its name, and a function
  that says how far the clocks are ahead of UTC at any moment, also one that is months away.
- **The form** has fields for its title and description. Everything else is chosen from lists, so nobody writes a day or
  a time. It is a draft in the account's sealed store until the server has the meeting. If the phone ends the app before
  the answer, the same one goes again after the next start, and the meeting is planned once. A new channel and a new
  category work the same way.
- **Whoever waits at a door** goes in by themselves when it opens, but only while they look at the phone and have a
  connection. In another call they are told instead.
- **Its note** is one of the workspace's, so whoever may see notes can read it, and that stands there before the first
  one is made. It opens only if someone still looks at the meeting then.
- **Nothing reminds of a meeting on the phone itself.** The server sends a notice when it opens, and that leads here.

A `Call::question` can also be about a meeting whose channel is in use. `Call::goes_on` says that someone is still in a call,
whatever there is to say about another one: don't give the sound back then.

## GitHub and connected accounts

The same module has the page for accounts at GitHub and Google. A question with what Aulora may do comes before the
browser, and another one with the name of the account after it. Nothing is connected without that yes.

- **The browser** opens with `Do::Browse` and comes back as after a sign-in, through `Client::returned`. The app may end
  meanwhile. Say `visit_closed` or `no_browser` as for a sign-in.
- **An issue or a pull request** is a list of rows: Markdown is [`prose`](src/prose.rs), and so are the lines of a change.
  A row with a link opens it.
- **A comment** is a draft in the sealed store. After that it stands below the others as not sent, until GitHub has it.
  Its field is locked until the phone has said what was written there before. If another GitHub account is connected
  than when it was begun, it goes out only after a question with the new name.
- **Names of repositories** are never in `Client::place`, because that goes into a plain file.

- **What a link to GitHub leads to** stands below its message, in `Said::cards`, for whoever may see it. Someone who
  writes such a link is asked before others see its title.

## The calendar

It is in the same module too: the person's own events at Google and the meetings between them, by day. Only they see it.

- **Every view is a list.** `Shape::title` says which days it shows. `use_zone` decides where a day begins.
- **An event** is named by one of its days and by a mark, which says nothing about it. So its page may be in
  `Client::place`, and in the address of a notice.
- **The form** works as the one for a meeting: three fields, and rows for the rest. Its draft is in the sealed store. What
  is saved goes through the outbox, also without a connection, and stands in the calendar until Google has it.
- **A yes is about what was in the question.** `Act::DeleteEvent` has the state of the event that was shown (`Asked`).
  If it is another one by the time of the yes, nothing is deleted, and the page says that somebody has changed it.
- **A button stays as it is under a finger,** although the page says something else by then. So "Cancel" only closes a
  form, and only the yes to a question gives up what is written there.
- **Reminders** are for the system, because nobody else shows them while the app is stopped. `Alert::Later` gives one
  for a moment and `Alert::TakeBack` takes it away, whenever the event, the settings for notices or the zone change. They
  reach about two days ahead, so a phone on which nobody opens Aulora for longer says nothing. An event that is
  moved or deleted elsewhere is still announced at its old time if the app doesn't run before that. Quiet hours count as
  the clocks were when the reminder was given: after a change to summer or winter time they are an hour off until Aulora
  runs again. Meetings have none: the
  server announces those.
- **One list says which reminders may be shown,** the `ReminderFile`. `Alert::List` has it before the system gets a
  reminder and before it loses one, and `Alert::Later` and `Alert::TakeBack` wait until `listed` says that it is written.
  Whatever shows a reminder asks the list first. If the file is missing or can't be read, nothing is shown. If it can't
  be written, it is deleted, and tried again after half a minute. It has no words, only a short mark by which others are
  told apart.
- **The app can end between any two steps.** So the list also has how far each reminder has come: wanted, given, quiet
  or gone. An app says with `reminded` and `taken_back` what the system has done. Whatever isn't confirmed is done
  again at the next start, also shortly before its moment. A test ends the app after every single step, for both
  phones.
- **An iPhone asks nobody** before it shows a reminder. So it loses the old one before anything else happens, and at
  every start and return `Alert::Look` has the app tell with `system_has` what iOS really holds. What isn't in the list
  like that goes, and what is missing comes again.
- **What someone chooses on this phone counts without a connection,** also before the server has said anything. Notices
  off and less to read take back every reminder, even if its moment has come: Android can be late. No sound and a pause
  take back those that are to come. One whose moment has come may lie there already, so it stays, but it can't come any
  more. They come back with the calendar.
- **A reminder goes with its event,** also if its moment has come and the system is only late: once the event is deleted,
  moved or declined, its calendar isn't shown any more, or somebody chooses "Never". That needs no connection either.
  While Do Not Disturb silences it, one that lies there stays, and one that is late doesn't come any more.

## Files of a workspace

[`drive`](src/drive/mod.rs) shows what [`aulora-drive`](../drive/README.md) keeps current. A phone shows files and changes
nothing in them, so every file says that the desktop app does that.

- **Lists, search and what a file holds** are lists. An app draws only two kinds of rows for them: `Row::wide` and
  `Row::cells`. `Kind::FindFile` stands above the first screen, and the keyboard waits for a tap there.
- **A long file** shows its first 400 rows, and more when someone asks. A table shows three columns at a time, and a tap on
  a row opens all of it.
- **Adding files.** `Hint::Files` asks for the phone's picker. Give each picked file to `add_file`, and with its number go on
  as for a message: `Helper::take`, then `picked` or `lost`. Its copy stays as it is, in a folder of its own. If others
  will read a picture that says where it was taken, someone is asked first, and nothing leaves before the answer. What
  `Helper` says as `Done::Copied` goes to `copied`. An upload goes on after a restart; a file that still waited for an
  answer doesn't.
- **Pictures, pages and whole files** are loaded like those of messages: `Client::load` takes a `pictures::What`, and
  brings `Chore::Part`. Give it the longest side of the picture on the screen, which decides how large the server draws
  a page. If the address of a page has ended, a new one is asked for by itself.
- **Google Drive** has a page of its own: what someone picked there, their documents, and what happened to linked files.
  Connecting, picking and disconnecting go through the browser, on the page for connected accounts. A file is linked only
  after its terms and what is known of its history were shown together. A document is only read here, as a whole.
- **A linked file** says in its details how the link stands and what someone can do. Only the desktop app takes a missing
  version, and decides between two that wait. A link ends after a question that says what is still open. Going back keeps it.

## Notices

[`aulora-client-notices`](../notices/README.md) decides what is said. An app switches it on with `use_notices`, before
anything else, and hands in what `Alert::Keep` had last. After every call it does what `alerts()` returns, in that order.

| Tell it | When |
| --- | --- |
| `allowed` | At every start, whenever the app comes to the front, and after the system's question |
| `reachable_at` | Apple or Google said where they find this phone, or another place |
| `woken` | A push came, with its `serverId` and `messageId`. `Alert::Done` is its end |
| `use_reminders` | Right after `use_notices`: what the `ReminderFile` has |
| `reminded`, `taken_back` | The system has taken a reminder or refused it, or it has lost one |
| `system_has` | Only on an iPhone: the answer to `Alert::Look` |
| `answered`, `declined` | A button of a call that rings. Only the account of that notice answers, whatever they touch next. If they enter another call themselves, the answer is off |
| `tapped` | Someone touched a notice. Hand back the `id` and the `place` that `Alert::Show` had, so that it works before the store is open |
| `tapped_push` | They touched a text that the system showed for a push by itself |
| `reopened` | Only on an iPhone: what the process for pushes left, when the app comes to the front |
| `kept_notices`, `listed` | `Alert::Keep` or `Alert::List` was carried out, or it failed |
| `zone` | The local time is another one |

**What someone chose counts once it is written.** `KeptFile` writes what `Alert::Keep` has. If that fails, the settings
say so, it comes again every half minute, and the file is emptied if it allows something else than what was chosen. A
file that can't be read shows the least: only that there is something. No file at all is a phone where nobody has chosen.

**An account that is gone** has its notices hidden by how their IDs begin, with `Alert::HideAll`. At the start and whenever
the app comes to the front, `Alert::HideOthers` has everything hidden that the system still shows of someone who isn't on
this phone any more. If nobody knows yet who is signed in, it comes as soon as that is known.

**Nobody is asked at the start.** If a server can wake this phone, two lines above the channels offer it: one brings the
system's question, the other ends the offer. Without a relay on any server nobody is asked for anything, and Google
or Apple hear nothing of this phone.

**A call rings once.** While `ringing()` returns a call and the app is in front, its card makes the sound, and the notice
for it has no `cue`. Nothing rings into another call, wherever the app is. If that changes while the call rings, the same
notice is shown again, with its sound or without.

**Where this phone is registered** follows by itself: with every server that has a relay, at each start and after each
sign-in. It ends there when someone switches notices off here or in the system. Signing out ends the session, and with
it the registration. When nobody is left, `Alert::DropAddress` says so to Apple or Google.

**On an iPhone** a push starts a process beside the app. [`apart`](src/apart.rs) is the client for it: hand it what
`Alert::Keep` had, the push and the files of `Alert::Ledger`, and carry out what it returns until `outcome` has something.
It reads the sign-ins through [`Here`](../account/README.md), so that nobody counts who has just left.
Right before iOS gets that, `still` looks once more whether that person is still signed in and has chosen the same. What
it leaves goes to `reopened`, and its file goes with `Alert::TookIn`, once the store has it.
