# Licensing

The commercial license of [COMMERCIAL.md](../../../../COMMERCIAL.md), with the rules and the requests of 1.x.

**A license never decides what anyone can read or do.** Nothing outside this module asks for it, except the
overview, which shows it. Keep it that way.

| File | What |
| --- | --- |
| [`mod.rs`](mod.rs) | The key, its state, and who counts as active |
| [`proof.rs`](proof.rs) | The signed answer of the licensing server |
| [`refresh.rs`](refresh.rs) | Asking about the key, every half an hour and right after it was saved |
| [`report.rs`](report.rs) | The monthly number, every hour |
| [`import.rs`](import.rs) | What 1.x had |

## Use it from another feature

Call `licensing::record(ctx.db(), &user, now)` when a member shows presence (people), also over a connection
that has been open for days.

Signing in, using a session after a pause and sending a message are already recorded, the last one through
chat's `MessageHook`. It counts nobody twice, ignores bots and outsiders, and does nothing without a license
that is billed by activity. It writes one row for each person and month, and otherwise only looks at three.

## Requests

Both go to `AULORA_LICENSE_SERVER_URL`, or `https://aulora-licenses.spwnd.dev`, with the key as the bearer.

| Request | Body | Answer |
| --- | --- | --- |
| `POST /api/v1/licenses/validate` | `instanceId`, `nonce`, `members` | `token`: an RS256 JWT |
| `POST /api/v1/licenses/usage` | `instanceId`, `licenseId`, `month`, `activeUsers`, `final` | `accepted` |

`instanceId` is the workspace's ID. An import keeps it, and licenses are bound to it.

## Decisions

- **An outage** changes nothing for an hour. Then the label says that validation has expired. Active people
  are counted until the end of the paid term, as in 1.x.
- **An offline server** keeps its key and its counts, and catches up when it is online again.
- **Failed tries aren't failed jobs.** A job that gives up stays dead until a restart, so an outage is only
  noted in `problem`.
- **The count is the number of rows,** not a counter, so messages on the first of a month don't wait for each
  other. After the last report the number is stored and the rows are deleted.
- **Every month has its turn.** The job tries up to a hundred each hour, first those that were never tried and
  then those that have waited longest. So months that are refused every time don't hold up the others.
- **A month is closed five minutes late,** because its last message may still be committing.
- **A held copy** reports nothing, because its HTTP client reaches nobody.

## Import

[`import.rs`](import.rs) moves the key, the last answer, the counted months, who was active in open months, and
the keys for the reports. It asks nobody. Its check also finds rows that didn't come from 1.x.

- The key was in the open in 1.x and is sealed now.
- An answer that is damaged stays behind with a note. The server asks again when it starts.
- Who was active in a month that is closed stays behind, because 1.x deleted that too.
