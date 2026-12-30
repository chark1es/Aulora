# Rules for GitHub, the calendar and meetings

What every client has to decide in the same way: the desktop, the web, iOS and Android. Functions and
small state over the wire types of [`aulora-api`](../api/src/lib.rs): no network, no storage, no views and no
clock. Times are Unix milliseconds. The caller says what time it is, and passes an
[`Offset`](src/day.rs), which tells how far the reader's clocks are from UTC at a moment. An app asks its
time zone database for that, and a page asks the browser.

| Module | What it decides |
| --- | --- |
| [`connect`](src/connect.rs) | How a connection stands, what someone can do about it, and what to say before they do |
| [`github`](src/github.rs) | Lists that are read page by page, the queue, the order of a conversation, and states in words |
| [`card`](src/card.rs) | GitHub links in messages: which ones count, what to ask the server, and what a reader may see |
| [`patch`](src/patch.rs) | The lines of a changed file with their numbers |
| [`calendar`](src/calendar.rs) | The days of a view, what is on each and where, reminders, and whether an event can be changed |
| [`event`](src/event.rs) | The form for an event |
| [`meeting`](src/meeting.rs) | The meetings from the stream, who gets in and how, and the form for a meeting |
| [`day`](src/day.rs) | Days, clock times, and which moment they are, also in the nights when the clocks change |
| [`words`](src/words.rs) | Lengths, and how long ago or ahead something is |

The visit to the browser that connects an account is in
[`aulora-api-client`](../api-client/README.md#signing-in), because it is almost a sign-in.

## A calendar

1. `View::range` says what to ask the server for. A month fits into one question.
2. `entries` makes one list of the events and the meetings. A meeting and its copy at Google are one entry.
3. `plan` puts them on their days. Pieces that overlap get a column each.
4. `remind` says of which events to remind now, and when to ask again. The server itself tells people about
   meetings, so they aren't in it.

`EventList::more` and `since` mean that something is missing. Say so.

**The form for an event keeps moments, and not only clock times.** Whoever travels with an unfinished form moves nothing.
Call `Form::keep_up` when a form begins or is opened again, and after every change of its times: then it shows the same
moments as the clocks do there. The start and the end each keep their exact moment until somebody changes that one. When
the clocks go back, a day and a time are two moments: begin a form with `Form::at` if one of them is meant, such as that of
an event, or `soon`. The form for a meeting does the same.

**All times of a series share the ID of their event.** `invite::is_one` says whether a draft is about this very one, and
`invite::concerns` whether a change on its way is. Show `Form::before` in the form, and `words::DRAFTED` if somebody
wanted to change another one than the draft that opens.

## A meeting

`door` says what someone can do now. When it changes from waiting to `Join`, as `Door::opened` tells, the
app joins without another press. A `MeetingEntry::InUse` needs a yes from the person first: `put_out` has
the question.

## What isn't here

- **Checks of pull requests.** The server doesn't read them, so no client may say that a pull request is
  ready.
- **Answering an invitation, and changing a series.** `Change` says so, and leads to Google Calendar.

## Rules that are written twice

These repeat something of the server's. If it changes there, change it here:

- `event` has the limits of `calendar/write.rs`.
- `meeting::door` decides as `meetings/door.rs` does, and `meeting::Form` checks as `meetings/plan.rs`.
- `card::links` finds what `github/links.rs` finds.
- `connect::offers` knows which access each service has, from `connections/visit.rs`.

The server decides again in any case. A refusal is shown in its words.
