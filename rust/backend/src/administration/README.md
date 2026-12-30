# Administration

What owners see and change about the server while it runs. Backups, updates and the commands at the
machine are in [`operations`](../operations/README.md), sign-in and mail settings in
[`identity`](../identity/README.md) and [`mail`](../mail/mod.rs), and the workspace's own settings in
[`access`](../access/README.md).

| File | What |
| --- | --- |
| [`overview.rs`](overview.rs) | One screen: versions, counts, storage, backups, jobs, license, keys and checks |
| [`checkup.rs`](checkup.rs) | Every half an hour: count, try everything, warn about backups |
| [`backups.rs`](backups.rs) | What the backup runner's history means |
| [`settings.rs`](settings.rs) | Values that win over the deployment's, and the storage limits |
| [`counts.rs`](counts.rs), [`jobs.rs`](jobs.rs) | Numbers that stay cheap |

Everything here is for owners. Changing a variable also needs a recent confirmation.

## Use it from another feature

| Who | What |
| --- | --- |
| files | They ask `limits(state, db)` for the largest upload and `hold_quota(db)` for the quota. |
| people | They read `push_relay(&environment(state, db).await?, origin)` for every wake, and tell clients its `server`. |
| calls | They read `TURN_URLS`, `TURN_TTL_SECONDS` and `AULORA_CALL_ALONE_TIMEOUT_SECONDS` from `environment(state, db)`. |
| any | `changed(ctx, "overview")` after something that the overview shows. |

Read `environment` for each use and don't keep it. That is what makes a change work at once and on every
server process.

## Decisions

- **The overview asks nobody.** The checkup looks at mail, storage, calls and push, with the checks of
  `aulora doctor`. The overview reads its last findings and says when they are old.
  Backups, jobs and encryption keys are read live.
- **A regular look is gentle.** The mail relay only has to answer. The server signs in there once a day, after
  its settings changed, after a failure until it works, and when an owner asks. Of LiveKit it asks only the
  list of rooms. The call relay is really tried, through an empty room, when an owner asks or with
  `auloractl check`, and that result stays until its settings change.
- **A check asks what the other side can answer.** The push relay has no address for a health check, so it gets a
  wake that isn't JSON: it checks the token first and then refuses the body. A test has a stand-in that answers
  as `infra/push-relay` does. Resend is never asked, and the finding says so.
- **One checkup for all servers.** The job has one row, and one worker holds it.
- **The largest file is no matter of the proxy.** Files arrive in parts of 4 MiB, so `AULORA_MAX_UPLOAD`, the
  limit for one request, doesn't bound them. Only a proxy that refuses even one part is an error, and the
  checkup says so. The most that an owner can allow is 16 GiB.
- **One quota for everything.** Whoever reserves bytes, an upload or a version of a file, first changes the row
  of `storage_limits` ([`room.rs`](../attachments/room.rs)). So two at once can't pass it together. Without a
  quota nobody waits.
- **Deleting makes room at once, and only so often.** Deleted bytes stay in the bucket for seven days. While
  they are more than the quota, nothing new is taken. So the bucket holds at most twice the quota. The
  overview shows both numbers, and without a quota the checkup warns when the deleted ones are the larger.
- **Jobs of a newer version aren't late.** After a rollback they wait for the next update, so they get a line of
  their own. `operations::Queue` reads the queue, also for `doctor`.
- **Counting stops at 5,000 rows.** Larger tables show the checkup's last number, and jobs stop at 10,000.
- **Owners hear about backups by mail:** at once when one fails or none was made for two days, then weekly
  until it works. The week begins once the relay has taken a letter, so an outage of it silences nothing. A letter that
  waited says what is wrong when it goes out, and not when it was written.
  "Last good" is the last one that lacks no files and no storage of Vault and failed no trial restore. If an owner has turned the nightly ones off, or the deployment has with
  `BACKUP_ENABLED=false`, it only shows a warning. The deployment's word is the last one:
  `operations.switch_nights` is refused then, and `backups.canSwitch` in the overview says so.
- **A restored copy leaves everyone alone.** It sends no such mail, and it tries the services that it depends
  on only when an owner asks.
- **A list of what may change.** `CATALOG` has every variable that an owner may set here. Whatever could
  lock people out, make data unreadable or weaken the license stays with the deployment.
- **The relay's address and token come from one place,** so the deployment's token never goes to an address
  that an owner typed.
- **Values are sealed** as in 1.x, with the same context, so an import can move them as they are. The log
  has only their names, and a secret or a value of the deployment is never shown.

## Scheduled work of 1.x

| 1.x | 2.0 |
| --- | --- |
| Counters for the overview | `administration.checkup` |
| License validation and usage reports | `licensing` |
| Rate limits | `core.prune` |
| Native sign-in codes and transactions, expired sessions | `identity.prune` |
| Audit log | `access.sweep` |
| Nightly backup | The backup runner in `operations` |
| Key manager priming | Keys are loaded at the start, and a running server follows a change of the active one |
| Member roles, attachment scopes, member count, thread participants | The import. Nothing to repair later |
| Ownership reservations | Not needed: deleting an account is one transaction |
| Presence, stale presence and devices, delivery claims and leases | people |
| Typing | chat. Signals aren't stored |
| Calls, scheduled calls, guests, transcripts | calls and meetings |
| Bot events, MCP tokens | bots |

## Import

[`import.rs`](import.rs) moves the storage limits and four settings that an owner could change in 1.x and can
still change here. 1.x ignored saved values for other variables, so none of them may come alive now. The push
relay in the panel, `AULORA_ICE_SERVERS` and the list of old backups stay
behind, and the report says why. A value that this server can't use is rejected, and must be entered again.
