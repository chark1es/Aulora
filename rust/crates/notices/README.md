# What waits for someone, and what they are told

`aulora-client-notices` decides for the desktop, the iPhone and Android what is announced, what is in For you
and which number the app's icon has. It has no view, thread, clock, network or file. The package isn't called
`aulora-notices` because that one makes the texts of the licences.

**Owner:** the notices worker. Rules about levels, mutes and Do Not Disturb are in
[`aulora_api::notifications`](../api/src/notifications.rs), and the server uses the same ones for pushes.

| Part | What it does |
| --- | --- |
| [`Notices`](src/notices.rs) | One for the whole app, over all accounts and windows. An app talks to this one |
| [`One`](src/account.rs) | One account: what it follows and asks. [`news`](src/account/news.rs) finds what is new, [`offer`](src/account/offer.rs) decides and has the words, [`woken`](src/account/woken.rs) is for pushes |
| [`Choices`, `Edit`, `Scope`](src/choices.rs) | What someone chose on the server, for a workspace, a channel or all of a category |
| [`Settings`](src/settings.rs) | What they chose for this device: content, sounds, quiet hours, a pause, the badge |
| [`Inbox`, `Entry`](src/list.rs) | For you |
| [`Job`](src/book.rs) | What the device remembers, sealed in the account's store |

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
| `declined(account, call)` | They don't want to answer a call, so it isn't a missed one |
| `list(account, open)` | They have For you open. Only then it asks for the words of messages |
| `see(account, entry)`, `see_all` | They marked an entry as seen, or all of them |
| `choose(account, edit)`, `set(settings)` | They changed a choice. The app keeps `Settings` for the device |
| `zone(minutes)` | At the start, and when the difference to UTC changes |

`inbox`, `waiting` (one account) and `badge` (all of them) say what to draw.

## On a phone

The process that a push wakes needs an `Accounts`, a `Notices` and the store, and no live connection:

1. Call `woken(account, wake)` with the ID in the push, or with nothing if it has none.
2. Follow the steps until `Step::woken` has that ID. `Outcome::Shown` has the notice, with its words.
   `Outcome::Nothing` means that it was read, shown already, or isn't for this person any more.
   `Outcome::Unreachable` means that nobody answered: say only that there is something.
3. When the app itself comes to the front, call `reopened`. It takes over what that process decided.

If a system insists on showing something for each push, show a text without content for the last two.

## What it holds to

- **Each thing is decided once on a device,** and a restart, a second window, a new connection or a push for the
  same thing don't change that. The IDs of what was decided are kept, and no content.
- **Nothing is announced** that is in front of someone, that they have read, that is older than ten minutes, or
  that the account can't see at the moment of showing it. That is looked at again after each answer.
- **What was shown goes** as soon as it is read elsewhere, deleted, over, or not for this person any more.
- **A choice counts at once,** says that it is being saved, and goes back if the server refuses it. A change from
  another device at the same time isn't lost.
- **What waits stays honest.** Offline the list has `as_of`. A card from while the app was away has no time,
  because nobody knows it.

## What the server doesn't have

There is no inbox on the server. Cards and missed calls are only events, kept for 31 days, and a missed call is
only known to an app that was connected. Whether they were seen is known to one device. Notes have no notices.
A reply that names nobody is announced only in threads that someone follows, while the server's push goes to
everyone who has joined the channel.
