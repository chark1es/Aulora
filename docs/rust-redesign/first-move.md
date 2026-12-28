# The first real move

> **Nobody can do this today, and 2.0 doesn't wait for it.** A real move needs an export that only release 1.9.2 can make,
> and 1.9.2 won't be published (decided on 28 December 2026). 2.0 is a new product, and a server begins empty. This page
> stays for the code that is there and for rehearsals.

A checklist for the first server that people really use. The [guide for operators](../moving-to-2.md)
and the [export guide](bridge-export.md#operator-procedure) have the
commands. This page adds the order, the times, and what to look at.

**The times are from the [rehearsal](bridge-rehearsal.md)** on 28 December 2026: 137 members, about 640
messages, 2.6 MB of files, on a virtual machine with 16 GB of memory. They only show what the software needs
by itself. **Your own rehearsal in part B gives the real times.** Plan twice as much as it took.

A second rehearsal had 594 members and 50,752 messages, on the same kind of machine: `prepare` 79 seconds,
`freeze` 191, `export` 40, `verify` 2, import 23 and its comparison 4, the start 26, and `unfreeze` 133. **`freeze`
and `unfreeze` grow with the messages of the last week,** because Convex keeps a finished job for each.

## A. Weeks before: is everything there?

| Check | It is well if |
| --- | --- |
| 1.9.2 is published and the old server runs it | Instance settings say 1.9.2, and `bridge status` answers. Only the published images count |
| The importer knows it | `RELEASE` in `rust/backend/src/import/mod.rs` names the version and commit of 1.9.2. **It is `None` today, so no real import is possible yet** |
| 2.0 is published | The pages `server-stable` and `apps-stable` open, with an app for every system that your people use |
| Large channels | The fix from #240 is in that release |
| What people would miss | You have read [what changes](changes-from-1x.md). Nobody depends on a bot that ran inside the server |
| Sign-in | You know which providers people use, and each has been tried once with a 2.0 server |
| Room | On the new machine, three times the size of the stored files is free: export, storage and first backup. On the old one, once more what they take. That is calculated, not measured |
| Settings | You have a copy of the old `.env` offline. `AULORA_ENCRYPTION_KEY` and `BETTER_AUTH_SECRET` are in it |

## B. A week before: rehearse with your own data

An export needs a frozen server, so do it at night. **Don't start a copy of the old server for this:** it
has the real mail and push settings, and would write to people.

| Do | Time in the rehearsal | It is well if |
| --- | --- | --- |
| Announce half an hour without writing | | |
| `prepare`, `drain`, `freeze` | 1 minute | "the server is frozen" |
| `export`, `verify` | 10 seconds | "the export is complete" and a digest. Write it down |
| `unfreeze`, `docker compose up -d` | under 1 minute | You can write again. **Leave `gate` out this time,** or every app says that the server is moving |
| Import with `--rehearsal`, then `--verify`, on the new machine | under 1 minute | "Verified", and you understand every line under "Good to know" |
| Start with `AULORA_OPEN_REHEARSAL=1` | under 1 minute | It ends with success and says that a rehearsal sends no mail. Your password, an old message and an old file work |
| Remove the data of the rehearsal | | `.env` stays, without `AULORA_OPEN_REHEARSAL` |

Write down each time. **Stop here if a row was rejected or something differs.** There is a week to find out why.

## C. The day before

- [ ] Lower the TTL of both host names, the site and the old API, to 5 minutes.
- [ ] The new machine has certificates for both names, and its clock is right. Second factors depend on it.
- [ ] If another proxy stands in front, `AULORA_OUTER_PROXIES` names it. **Otherwise all people share one limit
      for sign-in,** and everybody signs in on this evening.
- [ ] The same limit counts for an office with one address: 30 sign-ins at once, then 20 a minute. Let a large
      office come in groups.
- [ ] Set `SEND_RATE_LIMIT`, `SEND_RATE_WINDOW_MS` and `AUDIT_LOG_RETENTION_DAYS` if you had your own values.
- [ ] Automatic updates are off, and `update.sh --watch` is stopped. Nothing may deploy onto a frozen server.
- [ ] Pick an evening away from the nightly backup (03:00 UTC by default).
- [ ] Tell people: update the app to 1.9.2, send what is unsent, know your password, and when it starts.

## D. The evening

Nobody can write from step 3 to step 9. In the rehearsal, steps 2 to 8 took 3 minutes without the time for
looking and copying.

| | Do | Time there | It is well if | If not |
| --- | --- | --- | --- | --- |
| 1 | Backup of the old server | | It is listed as succeeded | Don't begin |
| 2 | `prepare`, `drain` | 15 seconds | "every backfill has finished", then "phase draining" | `unfreeze`. Another day |
| 3 | `freeze`, stop the runners, `gate 2.0.0` | 40 seconds | "the server is frozen". A 1.9.2 app says that the server is moving | Run `freeze` again. It goes on |
| 4 | `export`, `verify` | 10 seconds | The digest. No "WARNING" that you can't explain | Way back 1 |
| 5 | Copy both files, import with the digest | under 1 minute | "Imported, but not verified" | Run it again. It goes on. Else way back 1 |
| 6 | `--verify` | under 1 minute | "Verified", and the same notes as in part B | Way back 1. Never accept rejected rows that part B didn't have |
| 7 | `auloractl install`. **From now on the new server is real:** it sends mail and reminders | under 1 minute | Exit code 0, and the test mail has arrived | Way back 1 |
| 8 | Look, through an entry in your `hosts` file: your password, a second factor, each provider, an old private message, an old file, the member list, a role. **Write nothing** | 15 minutes | Everything is there | Way back 1 |
| 9 | Change DNS for both names, or the ports. Then `auloractl check` | 5 minutes | No `BROKEN`. From a phone without Wi-Fi: the page opens, and a 1.9.2 app offers "Get Aulora 2" or "Update now" | Way back 2 |
| 10 | Get the app that way yourself, sign in, and write the first message. Then let people in | 10 minutes | A second person answers, and their phone rings | Way back 3 |

**Decide before step 9.** Set a time for it, for example two hours after step 3. If step 8 isn't done by then,
go back and try another day.

## E. The same evening, and the week after

- [ ] `auloractl backup`, then `auloractl restore <name>`, which only tries it. **Do it before you go to bed:**
      until then the new server has no copy of what people write.
- [ ] `AULORA_ENCRYPTION_KEY` of the new server is on another machine. A second place for backups is set.
- [ ] Take `BETTER_AUTH_SECRET` out of `.env`, and delete the copy of the old `.env` from the new machine.
- [ ] Look at the first day: people who can't sign in, mail that doesn't arrive, a planned call that opens and
      reminds, a webhook, notifications in a browser and on a phone.
- [ ] Run `auloractl check` each day of the first week.
- [ ] Keep the old server **stopped and frozen**. Never let it start by itself on the old address.

## The ways back

| | When | How | What is lost |
| --- | --- | --- | --- |
| 1 | Before step 9 | Stop the new server. On the old one `gate off`, `unfreeze`, `docker compose up -d` | Nothing. The rehearsal did exactly this in under 1 minute |
| 2 | After step 9, and nobody has written on the new server | The same, and turn DNS back first | Nothing. Whoever got the 2.0 app already needs 1.9.2 again |
| 3 | After people have written there | **Don't go back. Repair the new server,** or restore its backup | Going back would lose everything that was written since step 10 |

In 1 and 2, mail or reminders that the new server has already sent can't be taken back. That is one more reason
to be quick between steps 7 and 9.

## What nobody has seen yet

This move will be the first time for: an export by the published images, `RELEASE` in use, signed images
downloaded by a server that moves, real DNS and certificates in a move, sign-in with a provider after an import,
push on moved devices, and the way from a 1.9.2 app to the 2.0 app. So move a small server first if there is one,
and have someone at hand who can read logs.
