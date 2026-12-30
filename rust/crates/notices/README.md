# What waits for someone, and what they are told

`aulora-client-notices` decides for the desktop, the iPhone and Android what is announced, what is in For you
and which number the app's icon has. It has no view, thread, clock, network or file. The package isn't called
`aulora-notices` because that one makes the texts of the licences.

**Owner:** the notices worker. Rules about levels, mutes and Do Not Disturb are in
[`aulora_api::notifications`](../api/src/notifications.rs), and the server uses the same ones for pushes.
[`heard.json`](../api/fixtures/heard.json) says who hears of which message, and both are tested with it.

| Part | What it does |
| --- | --- |
| [`Notices`](src/notices.rs) | One for the whole app, over all accounts and windows. An app talks to this one |
| [`One`](src/account.rs) | One account: what it follows and asks. [`news`](src/account/news.rs) finds what is new, [`offer`](src/account/offer.rs) decides and has the words, [`woken`](src/account/woken.rs) is for pushes |
| [`Choices`, `Edit`, `Scope`](src/choices.rs) | What someone chose on the server, for a workspace, a channel or all of a category |
| [`Settings`](src/settings.rs) | What they chose for this device: content, sounds, quiet hours, a pause, the badge |
| [`Inbox`, `Entry`](src/list.rs) | For you, from what waits in the chat and from the server's list |
| [`waits`](src/waits.rs) | Follows the server's list, sends what was seen, and stores the last list for when there is no connection |
| [`Job`](src/book.rs) | What the device remembers, sealed in the account's store |
| [`Host`, `Known`, `Roster`](src/host.rs) | What the rules need of whoever has the accounts |

## Use it

Keep one `Notices` beside the app's `Accounts`. Each call returns a `Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `jobs` go to `Job::run`, in the thread of that account's store and in their order. What that returns goes to
   `Notices::back`.
3. Take away `hides`, then show `shows`. `Notice::id` names a notice for good, also after a restart.
4. `says` is for the person, once. `changed` means that lists, badges or choices look different.
5. `wake` says when to call `Notices::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` to `Notices::told`, also if it is empty: an answer to
the accounts themselves, such as a name, is told to nobody.

| Tell it | When |
| --- | --- |
| `front(views)` | What is visible in the window that has the focus is another. Empty if none has it |
| `touched(id)` | Someone clicked on a notice, or put it away. Returns the account and the `Place` to open |
| `tell(account, route, title, words)` | The app itself has something to say that no server tells of. `take_back(account, route)` ends it, and so does the next start: say it again if it still holds |
| `later(account, route, (title, words), at)` | What `tell` would show at that moment, for a system that takes notices beforehand. It changes nothing. Look again when settings, choices, the time zone or the thing itself change, and hand over all of them anew |
| `declined(account, call)` | They don't want to answer a call, so it isn't a missed one |
| `list(account, open)` | They have For you open. Only then it asks for the words of messages |
| `see(account, entry)`, `see_all` | They marked an entry as seen, or all of them. It counts at once, and on every device |
| `older(account)` | They want to see older threads. `Inbox::more_threads` says whether there are any |
| `choose(account, edit)`, `set(settings)` | They changed a choice. The app keeps `Settings` for the device |
| `zone(minutes)` | At the start, and when the difference to UTC changes |

`inbox`, `waiting` (one account) and `badge` (all of them) say what to draw.

## Without `Accounts`

The rules ask a [`Host`](src/host.rs) for everything, and a `&mut Accounts` is one by itself. The web client has
its own connection and lists, so it brings its own host. Such a host can carry out everything itself and return
no `dos`. It still tells `Notices::told` what came of it, but never from inside of a call by the rules.

## On a phone

A push only has an ID. What it was about comes from the server, without a live connection:

1. Call `woken(account, wake)` with that ID, or with nothing if the push has none.
2. Follow the steps until `Step::woken` has the ID. `Outcome::Shown` has the notice, with its words.
   `Outcome::Nothing` means that it was read, shown already, or isn't for this person any more.
   `Outcome::Unreachable` means that nobody answered: say only that there is something.

If a system insists on showing something for each push, show a text without content for the last two.

**A silent push** has the kind `seen` or `ended`: something that this phone may still show was read elsewhere, or taken
back. `PushKind` in [`aulora_api::notifications`](../api/src/notifications.rs) has the names, and a test compares them
with the relay's. Call `hushed(account, wake)`. The server says what is over, `Step::hides` takes it away, and nobody
sees or hears the push itself. Call `came_back` whenever somebody opens the app, because such a push can get lost and
none comes during a pause.

**On an iPhone** a process of its own gets the push, and it can't open the store while the app has it. So the two
write a file for each other. Each one only writes its own, and both have IDs and times but no content:

- The app: whenever a job has a `Job::ledger`, write that too.
- The process: `Notices::new` with the app's `Settings`, and `Job::run_apart` with both files in place of
  `Job::run`. `Apart::Write` is what to put into its own file.
- The app comes to the front: hand it that file with `reopened`, and delete it once `Step::taken` has the account.
  Until then only this process and that file know what it says.

If both decide at the same moment, a notice can come twice. It has the same `Notice::id`, so it replaces itself.
In that process nobody knows the channels, so the title has only the person's name.

## What it holds to

- **Each thing is decided once on a device,** and a restart, a second window, a new connection or a push for the
  same thing don't change that. The IDs of what was decided are kept, and no content.
- **With more than one account** a title says which workspace it is of. If two people here are signed in to one server,
  it has the person's name too.
- **Nothing is announced** that is in front of someone, that they have read, that is older than ten minutes, or
  that the account can't see at the moment of showing it. That is looked at again after each answer.
- **Nothing is written before it was read.** A store that can't be read, such as after too long without a connection,
  isn't an empty one. Notices go on without it after a few seconds, and join what it has as soon as they can.
- **A mention is found behind many other messages,** in a channel and in a thread, as long as it is among the newest
  few hundred there.
- **What was shown goes** as soon as it is read elsewhere, deleted, over, or not for this person any more.
- **A choice counts at once,** says that it is being saved, and goes back if the server refuses it. A change from
  another device at the same time isn't lost.
- **What waits is the same on every device.** Missed calls, cards, meetings, reviews and lost connections are on the
  server's list, `for_you:<user>`, with what was seen of them, and so are notices of files. A mark that can't be sent now is stored and sent later.
- **A reply is found behind older mentions.** The server puts threads with a mention that nobody has seen first, fifty on
  a page. If the last reply can be in one that isn't there, the next ones are asked for too.
- **Words in the list are never older than the last question about them.** They are asked for again when somebody opens
  the list, when anything is heard of their channel or thread, and each minute that the list is open, because an edit
  is told only to those who have the conversation open. What was there stays until the answer, and nothing that isn't in
  that answer stays, also none of the older threads. An answer to an earlier question counts no more.
- **Offline the last list is there,** also after a restart, and says with `as_of` how old it is. Then only what is on
  the server's list can be marked. Messages have marks of their own, which need a connection.

## What each device still knows for itself

- **Someone at the door of a meeting** is new until a host answers. Nobody can mark that.
- **Reviews:** only what GitHub asks this person to review is new. The rest of their queue is in the list, and
  never counts. With another GitHub account, what waits there already is no news either.

A reply that names nobody is announced in threads that someone follows, and in all threads of a channel that they
set to all messages by itself. That is the rule for pushes, too. Notes have no notices.

The messages of a channel are only for those who have joined it. A thread that someone follows is announced in any case.
Whoever chooses all messages joins the channel with that, and the server does both at once. `Chosen::joins` says so
before anyone makes that choice: show its words beside it, and don't offer it while that is `Refused`.
