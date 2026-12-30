# GitHub, the calendar, meetings and transcripts in a native app

`Services` holds what one account has at GitHub and Google Calendar, and its planned meetings: what was read
and how old it is, what is on its way, drafts, and a visit to the browser. It is for the desktop, iOS and Android.
It has no thread, clock, network, file or view. The rules and the words are those of
[`aulora-client-connections`](../client-connections/README.md).

## Driving it

Make one `Services` for each account that is signed in, with how the browser comes back to this app, and keep it for
as long as the account is there. Reminders and doors work only then. Each call returns a `Step`:

| In a step | What to do |
| --- | --- |
| `dos` | Carry them out, as those of `Accounts`. `Do::Browse` opens the system's browser |
| `jobs` | Give each to `Cabinet::run`, in the store's thread and in this order. Its answer goes to `back` |
| `orders` | After the jobs, pass them to the account's outbox, `Talks`. It uses the same thread, in the same order |
| `says` | Tell the views |
| `wake` | Call `tick` after so many milliseconds. It replaces the last one |

Tell it what happens:

1. Everything that `Accounts::told` says goes to `told`, also what is about another account. `Told::Returned` names
   none, and only the visit tells whose it is.
   `concerns` says beforehand whether something matters here, which most of it doesn't.
2. After an `Order::Post`, say with `written` whether the device has the command.
3. Whenever the outbox is different, and once after a start, give all of `Talks::posted` to `outbox`.

## What a view does

- **It calls `open_…` when it appears.** What is younger than a minute isn't read again. Several windows share
  everything. A failure doesn't ask again by itself, except when the connection comes back, so offer the person
  another try with `again`.
- **It shows what is there and says how old it is.** `Loaded` and `List` have `at`, `problem` and `is_loading` beside
  the content. `is_online` says whether anything new can come. What the person may no longer see is gone from there.
- **It never says that something is done which isn't.** `letters` has every comment and every change of an event,
  until GitHub or Google has it. `Standing` tells how far it is, and why it was refused. If GitHub's answer got
  lost, nobody knows whether a comment arrived: it says so, and the person looks and sends it again or not. What was
  refused stays on the device with its reason, also after a restart, until someone calls `try_again` or `give_up`.
  `Wish::text` is what they wrote, for copying it.
- **It keeps what someone writes** with `open_draft`, `draft` and `typed`. A form is JSON. The title of a card from an
  issue (`card_draft`) is only there if somebody wrote another one than GitHub has. `has_drafts` says whether
  anything is written or was refused anywhere, for the question before someone signs out.
- **Words are in the draft or in the outbox, and never in neither.** The outbox takes them out of the draft in the
  same step. If it can't, they are back in the draft. While `is_sending` is true, nobody may send that form again,
  and `comment` refuses with a sentence. What is typed meanwhile is the next draft and is stored at once.
- **What the server has taken is never only in memory.** GitHub or Google can still refuse it. The outbox lets go of
  it and puts it among the letters in one step (`Posting::keeps`), and every start looks there and asks what came of it.
  What the outbox has no room for goes there in the same way, before anybody types the next words over it.
- **A draft that can't be read isn't empty.** While `is_draft_unknown` is true, say `UNREADABLE` and offer
  `start_without_draft`. The store is asked again by itself, and nothing is written over it before.
- **A comment names its GitHub account,** because everybody sees who has written it. `try_again` keeps it. If another
  one is connected by now, `other_author` has its name: ask with that name before `send_as`.
- **A comment is begun with one account.** The device keeps its ID in the same draft as the words, so it has both or
  neither. An app reports the first letter at once with `typed`, and not a moment later: that is when the account
  counts. `commenter` has the name to show where somebody writes. If `other_commenter` has one, ask with it and with its
  sentence before `comment_as`. That is also so if nobody knows with which account a draft was begun. `comment` sends
  nothing then.
- **It asks before `agree`,** with the name of the account, from `connect::confirm`.

A meeting is planned and changed with `plan` and `replan`. Its draft has the name `meeting` in every client. They return
an ID: keep the form and its draft until `ended` says what came of it.

**A new meeting is planned once,** also if the app ends before the answer. The device writes the command and its ID down
beside the draft before it leaves. Without a clear answer the same one goes again, with the next connection or the next
`plan`, and the server recognizes it. It only leaves once the device surely has its record. If that can't be stored,
nothing leaves, the form stays on its way, and it is tried again. Nobody says that it wasn't sent, because the next start
can find the record after all. The record goes after the draft is settled on the device, and not before. A form that
didn't send it itself finds its ID with `sending`. After a week nobody can be sure any more, so it says that somebody has
to look. A draft goes by itself once the server has what was sent from it, also if its form is closed by then. What
somebody has typed since stays, and for a new meeting the draft gets its ID as `of` and the form that was sent as `was`:
whoever saves it then changes that meeting and makes no second one.
**If the draft is for another place by then, it gets neither.** No change moves a meeting, so what is written for a few
people would come into a channel where others read it. Say `meeting::ELSEWHERE`, and it stays the draft of a new one.

**A form that changes a meeting keeps what it began from,** as `was`, also in its draft. Before it is saved,
`Form::follow` takes over what others have changed since, and says what was changed on both sides. Without that, an old
form would invite somebody again who was taken out on another device.

**A form also keeps which moment its start is.** Whoever writes it in one time zone and sends it in another means the same
moment. Call `Form::keep_up` when the form is opened or shown again, after each change of the start, and before it is
sent. After a trip it shows that moment by the clocks there, and says so with `true`.

**The note of an answer** is a draft with the name `reply_draft`. `invite::keep` of `aulora-client-connections` says
what is in it: a note that somebody emptied isn't the same as no draft. Nobody discards one or sends an answer before
`draft` has said what was there.

**Links to GitHub in messages.** Call `see_messages` for every message that is drawn. `linked` says what to show under it:
what its author showed to everyone, or what this person's own account sees. For a link in their own message, call
`offer_link`. `Say::Offer` brings the question that they read first, and `answer_offer` takes their answer. `hide_link`
takes it back. `Say::NotOffered` says why one of these didn't work.

**A card from an issue.** `open_making` begins it, and `making` has the boards, the columns and what others will see.
Show that before `make_card`. `ended` has the card's ID. Call `close_making` when the form is gone. Each link has a form
of its own, and views with the same link share it.

**Guests.** `guests` has who waits at each call that this person answers for. Meetings that they host are asked about
by themselves, and `open_lobby` is for the call of a channel. Whoever doesn't answer for a call any more loses its
guests here at once, because the stream says so. A new link is in `made` once and only on this device:
show it until the person puts it away.

**Transcripts.** Call `open_library` for the list, and `open_transcript` for one, with `leave_transcript` when its tab is
gone. A correction is a draft with the name `correction_draft`, one at a time for each transcript. The rules are in [`aulora-client-calls`](../client-calls/README.md). `Say::Exported` has the text for a file.

`Say::Enter` means that a door opened for someone who waits on this device. Join the meeting for them, with
`aulora-client-calls`.

## What a device keeps

The connections, the queue of GitHub, the calendar around today with the last two ranges that someone looked at, the
meetings, drafts and an open visit. All of it is in the sealed store, in the person's own stream. Comments and changes
that are on their way or were refused have a stream of their own there, `connections:letters`. What was read goes when
the person disconnects or uses another account. Everything goes when they leave the workspace or sign out.

Transcripts and guests are only in memory, because they can be deleted for everyone at any time. Only the part of a
transcript that someone is correcting is in a draft, until that is saved or discarded.

Repositories, issues and pull requests are only in memory. The server doesn't keep them either.

## Tests

`cargo test -p aulora-connections` goes the whole way with real accounts and a real store in memory. CI runs it in the
`Rust desktop shell` workflow.
