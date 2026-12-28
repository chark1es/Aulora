# Operations

Backups, restores, updates and what an operator asks at the machine. The
[deployment guide](../../../deploy/README.md) says how to use them.

| File | What |
| --- | --- |
| [`cli.rs`](cli.rs) | `aulora <command>` |
| [`database.rs`](database.rs) | Roles, database and rights, before each start |
| [`backup.rs`](backup.rs), [`archive.rs`](archive.rs), [`store.rs`](store.rs) | Making, keeping and copying backups |
| [`restore.rs`](restore.rs) | A copy next to the live database, its checks, and the exchange |
| [`doctor.rs`](doctor.rs), [`jobs.rs`](jobs.rs) | What replaces the Convex dashboard |
| [`host.rs`](host.rs), [`coolify.rs`](coolify.rs) | Updates that an owner asks for |

## Decisions

- **Postgres first, then the whole bucket,** referenced or not. A file that is uploaded meanwhile is
  extra and harmless. The other order could miss one that the dump names.
- **A restore never writes into the live database.** It fills a new one, checks it, and exchanges the
  names. If anything fails before that, nothing has changed.
- **Restored copies are held.** `installation.held_since` gives the server an HTTP client that reaches
  nothing and stops the mail module. The address of the server is recorded too, so a copy that someone
  made by hand is also held when it starts at another address.
- **A held copy never writes off site.** It has the real server's settings, and pruning would push that
  server's backups out.
- **Requests are rows that the runner claims,** with a beat. A silent one counts as failed after two
  minutes, and a missed night is made up for.
- **An older root key goes only after a search.** [`reseal.rs`](../reseal.rs) knows the sealed columns from
  the modules. Whether a key is still needed doesn't come from that list, but from a look at every text,
  JSON and binary column of the database, and at the version of each uploaded file. So a column that nobody
  has named keeps its key. `aulora remove-key` looks once more. The row in `encryption_keys` stays, so that
  a version never means two keys, and the serving role can't delete one.
- **The server never migrates in a deployment.** It checks the list of migrations and refuses a
  database that is behind or ahead.
