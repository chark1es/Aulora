# Operations

Backups, restores, updates and what an operator asks at the machine. The
[deployment guide](../../../deploy/README.md) says how to use them.

| File | What |
| --- | --- |
| [`cli.rs`](cli.rs) | `aulora <command>` |
| [`database.rs`](database.rs) | Roles, database and rights, before each start |
| [`backup.rs`](backup.rs), [`archive.rs`](archive.rs), [`store.rs`](store.rs) | Making, keeping and copying backups |
| [`off_site.rs`](off_site.rs) | The second copy, in a store that several servers may share |
| [`vault.rs`](vault.rs) | The bundled Vault's storage in each backup |
| [`restore.rs`](restore.rs) | A copy next to the live database, its checks, and the exchange |
| [`doctor.rs`](doctor.rs), [`jobs.rs`](jobs.rs) | What replaces the Convex dashboard |
| [`host.rs`](host.rs), [`coolify.rs`](coolify.rs) | Updates that an owner asks for |

## Decisions

- **Postgres first, then the whole bucket,** referenced or not. A file that is uploaded meanwhile is
  extra and harmless. The other order could miss one that the dump names.
- **A restore never writes into the live database.** It fills a new one, checks it, and exchanges the
  names. If anything fails before that, nothing has changed.
- **Restored copies are held.** `installation.held_since` gives the server an HTTP client that reaches
  nothing and stops the mail module. Only the file storage can be read, through `Outbound::files`, so that an
  operator can check the files. Writing and deleting there is refused, because it can be the real server's. The address of the server is recorded too, so a copy that someone
  made by hand is also held when it starts at another address.
- **A held copy and a server without an owner never write off site.** They have the real server's settings.
  A manifest names the workspace that it belongs to, and retention removes only runs of its own.
- **Off site each server has a place of its own,** by its workspace and address. The names of runs are only seconds, and
  files of a run arrive before its manifest. So in one place, two servers could overwrite each other, or one could
  remove what the other is just sending. At the top of the store, where the first previews wrote, only files go that a
  removed run of this server named, and no other.
- **Vault's storage is copied while it is in use.** Its file storage writes each entry to a new file and renames it
  (`sdk/physical/file` in 1.21.4). So if every digest is the same before and after the copy, it is the storage of one
  moment. The runner takes one from after the dump, or it could miss a key that the dump names.
- **A backup that waits becomes the backup of an update** if one asks for it. Only those are pinned.
- **Retention counts whole backups** (`surplus` in `archive.rs`). Runs with lost files never push out a whole
  one, and those without the bundled Vault's storage, which nobody could open elsewhere, push out neither. `auloractl`
  pins the one that its way back needs. With Coolify the runner does it: the one from before the last update that
  proved itself (`accepted_at`), and those of the attempts since, because a deployment can
  land long after the next attempt has made its backup. Whether one did is also looked up before the next
  update (`update_to`), because a deployment can end without a word. A file that the bucket lost goes from the
  manifest of an earlier run into the new one, or retention would delete its last copy.
- **The services don't say alone whether Vault belongs into a backup** (`Copies::within` in `vault.rs`). Somebody can have
  written a list without it, and then each backup would pass for whole and push out the last one that opens
  elsewhere. So the address of the server's Vault counts too, and that there is a copy from before.
- **`--rewind` takes only the backup of the update that is on trial** (`leads_back` in `restore.rs`), because it compares
  no owner, file or older key and keeps every session. The old version asks a database that the new one has migrated. So
  `installation.trial_since`, `workspace.id` and the columns `trigger`, `name` and `requested_at` of `backup_runs` may
  never get other names or meanings.
- **Each restore has a database of its own,** `<live>_restore_<time>`, and holds an advisory lock for it. So several can
  run at once, and whoever cleans up removes only what nobody works on. A comment on the database says whose it is. One
  without that comment is named and stays. Names are cut to the 63 bytes of Postgres in one place, `beside` in
  `replaced.rs`.
- **The history of a restored server says of its backup what the manifest says** (`end_own_run`): how old it is and what
  it lacks. In the dump that run is still going on. A restore isn't a passed trial if Vault's storage isn't in the
  backup: only this machine has the key then.
- **The doctor says about backups what the administration says** (`administration::backup_checks`).
- **An owner approves one version.** The request has its name, the server drops it if another one is offered by the time
  the host asks, and the host compares it once more with what it has.
- **Whether two databases have the same migrations says a digest of all of them** (`installation::fingerprint`), and never
  the highest number: a version can bring one with a lower number.
- **Two databases change places in one transaction,** with the comment that says which of them is kept. So a power cut leaves both names or neither, and
  `setup-database` creates no empty database while one from before a restore is there.
- **After a restore every stream begins behind the current time.** A client keeps its cursors, and an old
  number would fit events that it never saw. The same goes for the events of bots and the versions of files.
- **Requests are rows that the runner claims,** with a beat. A silent one counts as failed after two
  minutes, and a missed night is made up for.
- **Nobody deletes an object while a replaced database is kept,** or on a held copy. Both databases use one
  bucket, and going back would find the object missing. `NoBackup::hold` asks `may_delete_objects`, and every
  cleanup needs that lock. It only looks which databases exist, so it ends by itself with `restore forget`.
- **Before a database takes its place, it is made to fit the bucket** (`settle` in `restore.rs`), after a
  restore as after `undo`. After `undo` its keys come first, because one can have been removed since, and nothing in it
  changes before they are there. Every
  file is read whole, because damage can keep its length. What is lost is named and stops it, and `--force`
  gives it up for good. Objects that the database doesn't know become deleted ones with their size. So the
  quota counts them, and they go with the next cleanup after `restore forget`. The way back from a failed
  update needs none of this, because nobody wrote since its backup.
- **A restore writes over an object only if its database has the digest of the backup's bytes** (`is_better` in
  `restore.rs`), and never over one that it doesn't know. The kept database can be the only one that does.
- **No total of the quota is stored.** It is added up from the rows each time. Only the overview keeps
  counts of large tables, and a restore counts those again.
- **A new version is on trial** until `auloractl` accepts it (`installation.trial_since`). The server
  itself refuses people and starts no workers, so it doesn't matter if the proxy forgets to. Coolify
  can't accept anything, so it has no trial.
- **An older root key goes only after a search.** [`reseal.rs`](../reseal.rs) knows the sealed columns from
  the modules. Whether a key is still needed doesn't come from that list, but from a look at every text,
  JSON and binary column of the database, and at the version of each uploaded file. So a column that nobody
  has named keeps its key. A restore and `undo` ask the same search which older keys a database needs (`reseal::needed`),
  so receipts count there too. `aulora remove-key` looks once more. The row in `encryption_keys` stays, so that
  a version never means two keys, and the serving role can't delete one. `aulora prove-key` opens that row's proof with
  an exported key and nothing else, before `auloractl` lets go of its own.
- **The server never migrates in a deployment.** It checks the list of migrations and refuses a
  database that is behind or ahead.
