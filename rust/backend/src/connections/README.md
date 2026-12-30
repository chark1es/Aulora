# Connected accounts, GitHub and Google Calendar

People connect their own GitHub, Google Calendar and Google Drive accounts. This is separate from
signing in with the same provider. The wire types are in
[`connections`](../../../crates/api/src/connections.rs), [`github`](../../../crates/api/src/github.rs)
and [`calendar`](../../../crates/api/src/calendar.rs).

## Set up GitHub

An owner registers the app from Aulora, with one button there and one at GitHub:

1. In the server settings, choose to register a GitHub App, for your own account or an organization.
2. Continue to GitHub and press **Create GitHub App**. Change the name if it is taken.
3. Install the app where your repositories are. Aulora has the link.

The server gets the app's credentials from GitHub and stores them sealed. Nothing has to be copied
or restarted. The clients use [`StartApp`](../../../crates/api/src/connections.rs) for it. The app
asks for no more than the permissions below, and its private key is thrown away. If GitHub's answer
gets lost, delete the new app there and start again.

An app of your own works too. Set its variables, which win over a registered app. To change to
another app, send `connections.removeGithubApp`, and delete the old one at GitHub. Everyone then
connects once more, because a grant belongs to one app.

`connections.setup` tells an owner what is ready and what is missing.

GitHub, Calendar and Drive are off in a new workspace. Somebody who manages it turns each one on in the
workspace settings, as well as the variables or the app that it needs.

## Turning a service off

The switch is an addon of the workspace, `github`, `calendar` or `drive`. Off means stop, and delete
nothing:

| What | While it is off | Once it is on again |
| --- | --- | --- |
| Grants | They stay sealed, and nothing uses or refreshes them. `connections.list` says `unavailable`, with the ID | They work, unless the service ended them meanwhile. Then the state is `lost` |
| Reading | Queries and live reads are refused. What was read before stays | The sweeps read everything that is due, within a minute |
| Webhooks and notifications | A real one is answered with 204 and forgotten | Channels that have ended are replaced |
| Comments, changes and copies of meetings that somebody asked for before | They wait, for as long as it takes | They are sent. A change whose event is another one by now is refused, as always |
| Drive links | The engine rests, and files are edited as before | It goes on where it was |
| Connecting | Refused | Works |
| Disconnecting, and removing an account | Works, and gives the grant back | |

A request that is under way still finishes. Drive withdraws nothing while it is off: if a conflicted
copy lies in Drive and somebody loses their access to the file, they can still see that copy until Drive
is on again.

## Settings

A service without both its values is absent: `connections.list` says `unavailable`, and its webhook
doesn't exist.

| Variable | For |
| --- | --- |
| `GITHUB_APP_CLIENT_ID`, `GITHUB_APP_CLIENT_SECRET` | A GitHub App of your own, instead of a registered one. Not `GITHUB_CLIENT_ID`, which is for signing in |
| `GITHUB_APP_SLUG` | Optional. Shows people where to install the app |
| `GITHUB_APP_WEBHOOK_SECRET` | Optional. Without it the queue is read every 15 minutes |
| `GOOGLE_CALENDAR_CLIENT_ID`, `GOOGLE_CALENDAR_CLIENT_SECRET` | May be in the same Google Cloud project as signing in |
| `GOOGLE_CALENDAR_PUSH` | `off` for a server that Google can't reach. It then reads every 10 minutes |
| `GOOGLE_DRIVE_CLIENT_ID`, `GOOGLE_DRIVE_CLIENT_SECRET` | Must be in a project of its own, because Google revokes a whole project at once |

Register exactly these addresses, after the server's own. A registered GitHub App has them already:

| Where | Address |
| --- | --- |
| GitHub App, callback | `/oauth/github` |
| GitHub App, webhook | `/v2/github/webhook` |
| Google, Calendar client | `/oauth/google/calendar` |
| Google, Drive client | `/oauth/google/picker` |

The GitHub App needs these repository permissions: Metadata (read), Issues (read and write) and Pull
requests (read and write, because comments on them count as such). Subscribe it to Issues, Pull
request and Pull request review. It needs no private key.

## What must stay true

- **Only the person's own browser and client can finish a visit.** State, cookie and PKCE belong
  together, and the client's verifier and session collect the result. Nothing is connected before
  the client has shown the account and the person agrees.
- **A connection stays with one account.** Reconnecting with another one is refused, and its grant is
  given back. The connection keeps its ID until someone disconnects.
- **Tokens are sealed,** bound to their connection. No answer, log, event, receipt or job has one.
- **One worker refreshes.** It holds a lease on the row, and no transaction is open during the
  request. The refresh runs on when its caller goes away, because GitHub ends the old pair at once.
  One request refreshes once at most: a new token that is short-lived is used, and one that has ended
  or is the refused one again means `unavailable`.
- **A dead grant is a state.** `invalid_grant` or `bad_refresh_token`, or a new token that is refused
  too, sets `lost`. What was read is removed, and nothing asks the service again. An outage or a
  wrong client secret changes nothing. A refusal only ends the grant whose token was refused, so a late
  one spares what the person has connected since.
- **A pause is remembered** for every worker in `resting_until`.
- **Revoking never ends a grant in use.** Google can only revoke an account's whole grant. So a
  revocation is dropped if the account is connected again, or used by someone else here. At GitHub
  only the old token ends then. Who uses the account is asked right before the service hears of the
  end, and until that is over nobody connects the account. A grant that was made before that and comes
  here only after it is dead, so its visit doesn't take it.
- **Everyone sees only their own.** Live reads use the caller's token, and membership is checked
  before and after each request. The ETag cache belongs to one connection, and GitHub confirms every
  answer from it.

## GitHub

Reads go to GitHub at once. Comments are stored first and sent by a job. GitHub has no key against
doubles, so after a lost answer the job looks for the comment before it sends one. A comment names the
GitHub account that it was written with, and isn't sent if another one is connected by then.

`github.queue` has open review requests, changes requested on one's own pull requests, and assigned
issues and pull requests. A webhook only marks a queue as due. Its content is never stored or shown,
so a forged order, a repeat or a late one is harmless.

Reviews are read-only, and nothing changes the state of an issue, as the architecture says.

## Calendar

Reading asks for the calendar list, events and when others are busy. Writing is a second consent. The
Google Cloud project needs `calendar.calendarlist.readonly`, `calendar.events.readonly`,
`calendar.events` and `calendar.events.freebusy`. Connections from before the last one keep working, and
ask their owner to connect again before a calendar that only says when somebody is busy can be shown.

- The first read goes back a year. Then the sync token brings changes. Each page is saved with the
  place to go on. After a 410 everything is read again, and old events stay until that is complete.
- Series are stored as rules with their exceptions, and [`repeat.rs`](../calendar/repeat.rs) works
  out the times in the zone of the event. A rule with a part that it doesn't know (`BYHOUR`,
  `BYWEEKNO`, `BYYEARDAY`, `EXRULE`) shows its first time with `incomplete`.
- Whoever may write to a calendar decides what is in it for everyone who shows it, so an answer never
  grows with that. [`pick.rs`](../calendar/pick.rs) first chooses the earliest 2,000 times as numbers.
  Only these are made into events, up to 4 MiB together, and the answer says `more` if some are
  missing. All rules of one request share a limit of days to look at.
- For the same reason [`keep.rs`](../calendar/keep.rs) limits what is stored of one calendar: 20,000
  events and 64 MiB, of which 4,000 and 16 MiB are for series. Over it, the events nearest to today
  stay, and the calendar is `limited`. Changes still come with the sync token. Google never sends
  again what was left out, so such a calendar is read anew once a week. One person can show 50 calendars.
- A notification only marks a calendar as due. Channels last a week and are replaced a day early.
- Events can be changed by an organizer or a guest whom the organizer lets. Create has an ID that
  Aulora chose. Update and delete name the version that the person saw.
- What Google answers to a change is stored at once, unless a read of the calendar has gone on since
  the change left (`sync::apply`): the read can have brought something newer, and brings it only once.
- A change of a series is for one time, for all of them, or for one and all later ones. For that last
  one the series ends earlier and a new one goes on: see [`series.rs`](../calendar/series.rs). The new one
  is made first, so nothing is lost if it breaks off. Its guests are asked again, because Google takes
  no answer from anybody else. Times that were changed on their own go back to the series, and those
  that were deleted stay deleted. A rule that Aulora doesn't know isn't cut or moved.
- Others change the same events at any moment, also between a change and its retry: see
  [below](#what-may-be-changed-at-google).
- An answer to an invitation changes nothing but the person's own entry, with `attendeesOmitted`. If the
  event has moved since they looked, they are asked to look again.
- Google mails guests only if the person says so, except guests without Google Calendar, whose copy
  would be wrong otherwise. Show `MAIL_NOTICE` beside a no.
- Calendars that only say when somebody is busy have no events. [`busy.rs`](../calendar/busy.rs) asks every
  30 minutes for a month back and five months ahead, up to 4,000 times for each calendar.
- What is shared of a calendar can change at any time, and its events and the list of calendars are read
  apart. Whichever is first, the calendar stays on and is read again at once. It is only turned off
  if Google refuses it although the list still has it with the same role.

### What may be changed at Google

**Aulora changes or deletes something at Google only against a version that it had written down before:**
what the person saw, or what Google answered when Aulora made it. It never takes one that it reads while it
makes up for a lost answer. Whatever has no such version stays as it is, and the person hears that nobody can
say what became of the change. [`deliver.rs`](../calendar/deliver.rs) has the changes of series, and
`tests/connections/calendar_others.rs` lets somebody else change things before every single request.

| Request | Guarded by | What Google sets back with it | Without that version |
| --- | --- | --- | --- |
| `POST` a new event, or the second half of a series | Nothing: Aulora chose its ID | Nothing | If the ID is taken, an earlier try made it. For a new event that is the end. The second half stays as it is, and so does the first: it can be there twice, and the person hears that |
| `PATCH` or `DELETE` an event, or one time that was changed on its own | The version that the person saw (`version`) | Nothing | It is refused, and they look again |
| `PATCH` or `DELETE` one ordinary time of a series | The version of the series that the person saw, and then `target_version`: that of the time, written down once it surely says all that the series says | Nothing | It is refused |
| `PATCH` the words of a series | The version of the series that the person saw (`version`, or `series_version` from a time that was changed on its own) | Nothing | It is refused |
| `PATCH` when a series is, or how it repeats | The same, and the versions of all its single changes in the plan, compared right before. The plan only takes those that the person saw: `version` and `series_version` name them all (`seen::marks`), because a command can wait on a device for long | All single changes, whatever they are | It is refused. If some are too old for Aulora to have them, it says so |
| `DELETE` a series | The same | All single changes | The same |
| `PATCH` that ends a series earlier | The version of the series, the versions of the single changes from then on, and `made_version`: that of the second half as Google answered it | The single changes from then on | Both halves stay as they are |
| `DELETE` the second half, if the first surely has all its times: Google has just refused the cut, or the first still begins and repeats as in the plan (`uncut`) | `made_version`, and that it has no single changes, looked at right before: Aulora made none, so each of them is somebody's | Its single changes | Both halves stay, and the person hears that some times can be there twice |
| `DELETE` a single change that belongs to no time any more | Its version in the plan | Nothing | It stays, and the person hears of it |
| `PATCH` the person's own answer to an invitation | What they had answered as they saw it, because the version is that of all guests. The version that was read is only there so that nothing changes in between, and `target_version` tells a retry whether that happened. If an answer got lost and the event is another one since, nobody knows whether theirs arrived and they took it back: it isn't said for them again | Nothing: `attendeesOmitted` | Their last word counts, and the change is refused |
| `PATCH` or `DELETE` the copy of a meeting | What Aulora wrote last (`known`, `sent`), for each part by itself, because a color or a reminder changes the version too. Each request has a name in the copy (`auloraCopy`), so a retry knows whether the last one arrived: then only `sent` is ours, and whoever sets a title back to the one before keeps it | Nothing, because the time of a copy that somebody made repeat isn't changed any more | The part is the person's own from then on, and such a copy stays when the meeting goes. So does one that repeats, that others are invited to or that has files |

**One moment can't be guarded.** Google doesn't look at single changes, or at the second half, when the series
changes. Aulora compares them with the last request before that, so only what somebody changes between those two
requests is lost.

## Seams

| Package | Call or fill in |
| --- | --- |
| Chat | Done. A message with a GitHub link shows its address, and `/v2/github/resolve` what each reader's own account sees. With `github.shareLink` its author can show everyone the title and state from a preview. [`cards.rs`](../github/cards.rs) removes them when the link or the message goes |
| Board, notes | `github::link(url)` recognizes the links of 1.x. The client gets a preview from `/v2/github/preview`, shows it, and sends its ID. In the command, `github::shared(ctx, &id)` gives the title and state to seal with the card or message. For everyone else, `/v2/github/resolve` shows what their own account sees |
| Operations | `connections::setup(state, db)` says for each service whether it is `Ready`, `Incomplete` or `Off`, with a sentence. `operations::examine` asks it, so `auloractl check` and the owner's overview show them |
| Notifications | Connected in [`seams.rs`](seams.rs). A review names the entry of the queue, which the client reads with `github.waiting`. A lost connection names the connection. Each has its own setting |
| Meetings | Done, in [`calendar/meetings.rs`](../calendar/meetings.rs). An event is only a copy for as long as `calendar_meetings` has it: one that stays without its meeting can be changed like any other. It follows `MeetingWatch`, and tells the meetings with `copies_ended` when a copy is gone. Show `COPY_NOTICE` to whoever puts a meeting into their calendar. An event has `meeting` if it is such a copy, so show it once |
| Drive | `seams::drive_token(state, &connection, rejected)` is the engine's `Tokens::access`, and the connection's ID is its grant. Joined in [`seams.rs`](seams.rs) when the server has the two settings. An account that is deleted ends its links through the files' own `Cleanup`. The picked files are in `connection_picks` for a day, see [`picks.rs`](picks.rs) |
| Import | Done. A row of `kanbanGithub` becomes a connection with its ID and time, `lost = 'retired'` and no tokens. The person sees that they have to connect again, and the report names them |

## A new key

The modules name their sealed columns with `Module::sealed`, and [`reseal.rs`](../reseal.rs) seals them again.
Fingerprints change with the key, and the queue then keeps its entries without announcing them again. Each
keeps its `id`, so a notice from before still finds it.

## Decisions

- **A registered app is public at GitHub.** Otherwise only the repositories of its owner could take
  part. Anyone can then install it, which gives them nothing here.
- **No installation tokens.** The architecture allows them for background work. The queue uses each
  person's own token instead, so the server keeps no private key, and nothing is read that the
  person couldn't see.
- **Aulora decides about copies of meetings** (the default for question Q11). Cancelling the meeting
  removes the copy. Deleting the copy only removes the copy. Answers to invitations are shown and
  can't be changed yet.
- **Calendar IDs and times are stored in the clear,** like other references. Titles, places, texts,
  guests and account names are sealed.

## Only real accounts can show

The tests use fakes made from the public documentation. These are still open:

- **Registering a GitHub App:** the form from another site, for an account and an organization, with
  and without being signed in there; a name that is taken; the credentials that come back.
- **GitHub:** that `scope=offline_access` gives expiring tokens to an app that has them switched off;
  `@me` and the review filters in a search with a user's token; how repositories with single
  sign-on, and an app that isn't installed, answer; that `DELETE …/grant` works with a refreshed
  token; the headers of real secondary limits; how a comment's text comes back; real deliveries of
  webhooks.
- **Google sign-in part:** PKCE for a web client, which Google's page doesn't mention; the consent
  screens for Calendar with and without write access; unticked scopes; that revoking Calendar
  leaves signing in alone; how long a revocation takes; the limit of 100 refresh tokens.
- **Google Calendar, series and answers:** what Google does with single changed times when a series
  ends earlier or moves; whether `originalStart` takes a date for whole days; whether an answer for one
  time keeps the rest of the series; how a rule comes back after a change; how long a question to
  `freeBusy` may be; the consent screen with the scope for busy times.
- **Google Calendar:** `timeMin` on the first read with a sync token after it, which Google's sample
  does; the 410 of a real old token; `If-Match` on patch and delete; IDs chosen by the client after
  a deletion; `writerWithoutPrivateAccess`; notifications to a real certificate, their delay and
  the life of a channel; how Google shows changed series.
- **The picker:** the redirect on all eight kinds of clients, `picked_file_ids`, and picking again.
- **Consent screen:** verification of the calendar scopes, which Google asks of public apps.

Read for this in December 2026: GitHub's pages on
[user tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app),
[refreshing](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens),
[limits](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api) and
[webhooks](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries), and Google's on
[OAuth](https://developers.google.com/identity/protocols/oauth2/web-server),
[sync](https://developers.google.com/workspace/calendar/api/guides/sync),
[notifications](https://developers.google.com/workspace/calendar/api/guides/push),
[errors](https://developers.google.com/workspace/calendar/api/guides/errors) and the
[picker](https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker).
