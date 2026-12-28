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

## Use it from another feature

Call `licensing::record(ctx.db(), &user, now)` in the same transaction when a member

- sends a message (chat)
- shows presence (people), also over a connection that has been open for days.

Signing in and using a session after a pause are already recorded. It counts nobody twice, ignores bots and
outsiders, and does nothing without a license that is billed by activity. Call it on every message: usually it
only reads two rows.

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
- **A month is closed five minutes late,** because its last message may still be committing.
- **A held copy** reports nothing, because its HTTP client reaches nobody.

## Import

| 1.x | Here |
| --- | --- |
| `server.licenseKey` | `license.key_sealed` under the context `license-key`, and its SHA-256 in `key_hash` |
| `server.licenseValidation` | `license.verdict`, unchanged. Make its times and `seats` whole numbers |
| `licenseReportKeys` | `license_report_keys`. The sealed key moves as it is |
| `licenseActivity` | `license_activity`, with the creation time in `at` |
| `licenseUsageMonths` | `license_months`. `activeUsers` stays as the least that is reported |
