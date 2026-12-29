# GitHub, the calendar and meetings on the desktop

Four sections for the desktop app: `github`, `calendar`, `meetings` and `connections`, which is the page for connected
accounts. They stand on [`aulora-feature`](../feature/README.md) and draw what
[`aulora-connections`](../connections/README.md) holds. No decision about a server is made here.

**The app** calls `install()` before the first window opens, and `keep(server, cx)` for each account that is there, so
that reminders and doors work without a tab. It sets the global `Join` to whatever runs its calls. Until then, no page
offers to join a meeting.

| Address | What it shows |
| --- | --- |
| `connections` | How each service stands, connecting, taking it back, and for owners how the server is set up |
| `github` | What waits for the person, and their repositories |
| `github/repository/<owner>~<name>` | Its pull requests and issues |
| `github/pull/<owner>~<name>~<number>`, `github/issue/…` | One of them, with its conversation and its changes |
| `calendar`, `calendar/day/<2027-03-01>` | A day, a week, a month or a list |
| `calendar/event/<2027-03-01>~<mark>` | One event on its day, by [`Key::mark`](../client-connections/src/calendar.rs). A reminder leads there |
| `meetings`, `meetings/meeting/<id>` | What is planned and what is over, and one meeting with its door and its guests |
| `meetings/library/transcripts`, `meetings/transcript/<id>` | All transcripts with a search, and one of them with its summary |

- **All tabs of an account share one [`Model`](src/model.rs).** A view only has what belongs to it, such as the day
  that is chosen.
- **Guests** are in [`GuestsView`](src/guests.rs). The page of a meeting shows it, and so does the page of a call, for
  the guests of its meeting or its channel. `Waiting` tells whatever stands over every page that some wait.
- **Under a message with a link to GitHub** is what [`Linked`](src/linked.rs) draws. A view that draws messages has one,
  tells it which messages it shows with `see`, and measures the rows again that `changed` names.
- **Drafts are in the account.** Closing a tab or the app loses nothing, so no screen has unsaved work of its own.
- **After a restart**, tabs of the calendar and of meetings return to their page. Those of GitHub have a repository's name
  in their address, so they must not ask for that: the file with the open tabs isn't sealed.
- **Every page says how old it is** and why, with `Age` in [`parts`](src/parts.rs).
- **The keyboard.** In the calendar, the arrow keys choose a day, Page Up and Page Down turn the page, and Enter opens
  the day. Mod+Enter sends a comment or saves a form. Escape closes a form and keeps it as a draft,
  also the note for an answer to an invitation and the correction of a transcript. In a day or a week, Up and Down choose a half hour, and Enter begins an
  event there. All windows share a draft, so each form follows what another one changes.
