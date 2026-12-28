# What the phones show

`aulora-screens` decides what the Android and the iPhone app show, and what a tap means. It has no JNI, no
UIKit and no network, so all of it runs in host tests. Only `stores`, `chores` and `copies` touch the disk. The
desktop has its own screens.

| Module | What it does |
| --- | --- |
| [`Client`](src/lib.rs) | Runs `aulora-account`, goes where that leads, and describes the lists |
| [`enter`](src/enter.rs) | The steps of adding a workspace, and what their buttons mean |
| [`view`](src/view.rs) | What a screen is made of: a form with fields and buttons, or a list with rows |
| [`panes`](src/panes.rs) | What is open in every workspace |
| [`chat`](src/chat.rs) | A channel, a conversation or a thread: its rows, its field, and what someone can do with a message |
| [`text`](src/text.rs), [`naming`](src/naming.rs) | How a message is formatted, and the names that are offered while someone types |
| [`calling`](src/calling.rs) | The call that someone is in |
| [`files`](src/files.rs) | A file in a message, one that is on its way into it, and a page of a PDF |
| [`sharing`](src/sharing.rs) | Where something from another app goes |
| [`finding`](src/finding.rs) | The search for messages |
| [`licences`](src/licences.rs) | What others made that is in the app |
| [`stores`](src/stores.rs) | Runs each account's store in a thread of its own |
| [`chores`](src/chores.rs) | Does what files need from the disk, in a thread of its own |
| [`pictures`](src/pictures.rs) | Which pictures of messages are loaded, and which leave the memory |
| [`copies`](src/copies.rs) | Copies of the files that someone adds to a message, until the server has them |

An app tells the client what happened, carries out what it returns, and draws what is open:

| | Android | iPhone |
| --- | --- | --- |
| Drawing | `view()`, the screen on top | `open()`, all of them. A swipe back shows the one below while it lasts |
| Going back | `back()` closes the top one. If it returns false, the app is left | UIKit does it by itself, and `settle()` says how many screens are left |

`place()` says where someone is, by addresses and IDs, and `resume()` takes that at the next start.

`view()` is always the one on top in `open()`. Every test checks that each time it looks.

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

After each call that returns something to do, an app also takes:

- `errands()`, for `Stores::carry_out`. What `Stores::events` returns goes to `stored`. Neither waits for a disk.
- `wake()`, the time to call `tick`. It is another one after every call.
- `hints()`, after drawing: what to read out, to copy, or to bring into view.

While someone types `@` or `#`, `Field::offers` has names that fit. An app tells where the caret is with `caret`, and
`complete` takes one of them.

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

`Field::files` has what goes with the next message, and `Said::going` what a sent message still waits for. Each has a
number for `take_out` and, if `can_retry`, for `try_again`.

**Showing.** `Said::files` has the files of a message. `Does::OpenFile` opens one on a screen, whose `Shape::picture`
names the picture to draw. `File::preview` says what to load for a picture among the messages, and `pictures::Pictures`
keeps those that are shown. `load` brings the bytes of a file or of its small picture as `Chore::Part`, and `wrote` asks
for the next ones. `Hint::Save` asks to load a file and to save it where someone finds it.

**Stopping.** `is_busy` says whether something is still on its way. Before the system stops the app, call `pause`, and
wait for `Hint::Rested`. `go_on` is for when it doesn't stop after all.

## Sharing from other apps

`share(text, files, now)` opens a list of the conversations where someone can write, on top of everything else. It can
come before the accounts are here. After a tap, the text stands below whatever was written there, and `Hint::Shared`
names the conversation for the files: add each with `attach`, as if it had been picked there. Nothing is sent by
itself. Keep the files while `is_sharing()`, and until the hint has come.

## Search

`Kind::Search` among a list's fields asks for a field above its rows. An app reports every change of it with
`search`, and `searched` says what is in it. Each result is a row whose `at` says when it was, in the phone's own
way of writing that.

The index on the phone is filled a channel at a time, the newest first, and only while the app is in front. While the
search is open that is quick. Otherwise it is slow, for the workspace that is shown, and only if the phone can spare
it: tell `limits(metered, saving, now)` whenever either may have changed. On an iPhone those are the network path's
`isExpensive` or `isConstrained`, and Low Power Mode.

Texts say “this phone”. An app passes in only what it says about a certificate whose issuer the phone doesn't
know, because that names the system's settings.
