# M5: what installing, updating, backups and restores have to prove

Written 28 December 2026 from [the architecture](architecture.md#m5-work-breakdown), the
[audit](feature-audit.md#installation-operations-and-releases) (I01 to I14) and the
[release matrix](feature-audit.md#platform-release-matrix). It covers the server and its operator. The apps, bots,
licences and the administration in the clients have other owners.

**How to read it.** "Proved" names the test that fails without it. "By code" means that somebody read it and no test
would notice a mistake. "Nothing" means that. "Stack" tests are the scripts in [`rust/deploy/test`](../../rust/deploy/test/lib.sh),
with the real images on a Linux machine of GitHub. "Crate" tests run without containers, those of the server against a
real Postgres.

**State.** Tests marked ◆ came with the fixes after the council's review of 29 December 2026 and haven't run yet either.
Tests marked ◦ were written with the [fixes after the reviews](https://github.com/chark1es/Aulora/pull/365), the
first installation or this page. **They haven't passed yet**, so "Proved ◦" means "will be, once they are green".

## Installing (I01, I02, I04)

| What | State |
| --- | --- |
| A clean installation on Linux with Compose, with and without mail | Proved: stack `install`, "with mail it is" |
| Setup isn't finished before a relay has accepted a letter (D7) | Proved: stack `install`, "without mail the setup is not complete" |
| Questions answered by hand | Proved: stack `owner` |
| Nothing is asked in vain: ports, data left behind, wrong mail settings | Proved ◦: stack `install`, "what is wrong is said before anything is downloaded"; crate `install.rs` |
| Too little memory, space or processors | Proved ◦ for the words: crate `check.rs`. **Nothing** on a machine that is really small |
| `--dry-run` changes nothing, and other commands refuse it | Proved: stack `install`; crate `main.rs` ◦ |
| A second run keeps every setting | Proved: stack `install` and `owner` |
| `install.sh` takes only the released bytes, and says so if a download fails | Proved ◦: `release/test_release.py`, `Script` |
| `install.ps1` the same on Windows | Proved ◦: job `host`, "Let it fetch the program, whole and altered" |
| The program on macOS and Windows | Its crate tests and its start: job `host`. **Nothing** installs a server there, because GitHub's machines have no Docker for Linux containers |
| arm64 | The release workflow builds the images for it and starts each `auloractl`. **Nothing** runs a whole server on it |
| A small server's memory | Measured by hand: [the table](../../rust/deploy/README.md#memory-and-processor) |
| Images that somebody brought to the machine, without a registry | Proved ◦: stack `install`; crate `install.rs` |
| No Redis, no cloud account, no Convex | Proved: the stack tests have none |

## Coming in from outside (I05)

| What | State |
| --- | --- |
| TLS, HTTP/2, strict transport, a renewed and a broken certificate | Proved: stack `tls`, with an authority of the job |
| WebSockets, uploads, unknown addresses, no secret of a webhook in a log | Proved: stack `install`, the last one ◦ |
| Every address of the server is known to the proxy | Proved: crate `settings.rs`, `the_proxy_knows_every_address_of_the_server` |
| Calls and the relay, also over TLS only | Proved: stack `tls` |
| **A real name, a real certificate, Caddy in front** | **Nothing.** A person: [part A](first-server-checks.md) |

## Updating and going back (I10, I11, I12)

| What | State |
| --- | --- |
| A changed release is refused, a broken download is repeated | Proved: stack `update` |
| A version that doesn't start, or fails on trial, is undone with its migration. Nobody got in, and nothing was sent | Proved: stack `update` |
| A version whose proxy answers nobody is undone too | Proved ◆: stack `update`; crate `update.rs` |
| Only the version that an owner approved is installed, also if a newer one is found right then | Proved ◆: crate `watch.rs` and `operations/tests.rs`; stack `update` |
| A disk that can't promise to keep a journal is refused before anything begins | Proved ◆: crate `env_file.rs`. **Nothing** on a real network disk |
| A download counts only as long as the key that signed it | Proved ◆: crate `update.rs` and `watch.rs` |
| A power cut at any step of an update or a rollback, and a second one while resuming | Proved ◦: crate `update.rs`, `a_power_cut_at_any_step_loses_nothing`; stack `update` kills both once |
| Going back later says what it costs, and its backup is still there | Proved ◦: stack `update`, also with one backup to keep |
| Between two versions that were written at different times | Proved: stack `upgrade`, from the newest `main` before the change. **Nothing** from a published version, because there is none yet, and nothing with the old version's real web client |
| An owner updates from the app | Proved: stack `update`, "an owner updates from the app" |
| The service on Linux: starts, comes back after a crash, goes away | Proved: stack `service` |
| The service on macOS (launchd), and after a real restart of a machine | **Nothing.** A person: [part C](first-server-checks.md) |
| An interrupted update is resumed by the service | Proved ◦ for the program: crate `watch.rs`. **Nothing** with a machine that really loses its power |

## Backups and restores (I07, I08, I09)

| What | State |
| --- | --- |
| An owner asks and the runner answers, by the ID of the request | Proved: stack `backup` |
| The nightly one, and one that was missed | Proved: crate `archive.rs`, `a_missed_night_is_still_due`, and `operations/tests.rs`. **Nothing** waits for a real night |
| Postgres before the bucket, and every file by its digest | Proved: stack `backup`, "damage is found" |
| A trial restore touches nothing, and names what is wrong | Proved: stack `backup` |
| A real restore, the way back from it, and that it sends nothing | Proved: stack `backup` |
| Two databases change places together or not at all | Proved ◦: crate, `two_databases_change_places_together_or_not_at_all` |
| Retention keeps the last whole backup, the one for the way back, and other servers' | Proved ◦: crate `archive.rs`; stack `update` and `backup` |
| Files that the storage lost come from an earlier backup, and owners hear of it | Proved ◦: stack `backup`; crate `administration/backups.rs` for the words |
| A second copy elsewhere, damage in it, and a machine that is lost | Proved ◦: stack `backup`, against MinIO. **Nothing** against a real provider such as AWS or Backblaze |
| A disk that is full | Proved ◦: stack `backup` |
| Many files | Proved ◦: 300,000 in the crate, for the memory. **Nothing** for the time |
| Another root key, an older one, and Vault | Proved: stack `vault` |
| Several changes of the root key, then Vault, an old key removed, no copies of Vault's storage with one backup to keep, and a machine that is lost | Proved ◆: stack `keys` |
| An old key is saved only after it has opened something of its version | Proved ◆: crate `key.rs` and `keys.rs`; stack `keys` |
| A file that was repaired in the storage gets into the next backup | Proved ◆: crate `backup.rs`; stack `backup` |
| Owners read about a restored backup how old it is and what it lacks | Proved ◆: crate `operations/tests.rs`; stack `backup` for the time |
| Two restores at once, and a fetched backup with the name of another one | Proved ◆: crate `operations/tests.rs` and `off_site.rs`; stack `backup` |
| Damage that keeps the length of a file stops the way back | Proved ◆: stack `backup` |
| A copy of Vault's storage that went bad never gets into a backup | Proved ◆: crate `vault.rs`; stack `keys` |
| A restore never puts bytes that were given up, or that its database doesn't know, over a file that was repaired | Proved ◆: crate `restore.rs`; stack `backup` |
| The database from before a restore is named before an old key goes, and nobody goes back to it without that key, also not with `--force` | Proved ◆: crate `key.rs` and `operations/tests.rs`; stack `keys` |
| A backup needs `--force` if nobody can tell whose data is here, or if its server had no owner yet | Proved ◆: crate `operations/tests.rs` |
| Installing again with the same answers keeps every key, also where an answer is empty | Proved ◆: crate `install.rs`; stack `install` |
| `--undo` and `--forget` touch no database that only has a fitting name | Proved ◆: crate `operations/tests.rs`; stack `backup` |
| A database and a storage on another machine | Proved ◆: stack `outside` |
| Deleted files stay while somebody can still go back | Proved: stack `backup` |

## Coolify (I06)

| What | State |
| --- | --- |
| The Compose file with the real images: start, first owner, mail, backup, new version | Proved ◦: stack `coolify`. **Until now nothing had ever started that file** |
| Going back by hand, as the guide has it | Proved ◦: stack `coolify`, also that the older version does no harm if it is deployed too early |
| An owner's update: backup, commit, images, one deployment, also after an interruption | Proved ◦: crate, `an_update_through_coolify_ends_with_the_new_server_and_one_deployment`, with a pretended Coolify written after the source of 4.7.13 |
| A deployment that lands while the next attempt makes its backup keeps the older backup as the way back, also if its migration has a lower number | Proved ◆: crate `operations/tests.rs` |
| The way back stays until the next version has proved itself, and an update stops for a file that is lost anew | Proved ◆: crate `operations/tests.rs`; stack `coolify` |
| **Coolify itself:** what it makes of the file, its passwords, its proxy, its API | **Nothing.** A person: [part B](first-server-checks.md) |

## Moving from 1.x (M2, repeated in M5)

| What | State |
| --- | --- |
| Import, interruption, comparison, rehearsal | Proved: stack `import`; the crate's `tests/import` |
| Millions of messages | Measured: `rust-import-scale.yml` |
| A real move, between published versions | Not planned. 1.9.2 won't be published, and 2.0 begins empty |

## What is left, and for whom

1. **The owner, or somebody with a rented server:** [parts A to C](first-server-checks.md). Part A comes first. Most of A
   and B works [before anything is published](first-server-checks.md#before-anything-is-published), with the files of a
   dry run.
2. **#365 and this branch have to be green.** Until then half of this page is a promise.
3. **After the first preview:** `upgrade.sh` should start from the images of that published version instead of a build of
   an older `main`. **With them comes back what is missing until then:** an old proxy that starts with its real client.
   The build of an older `main` has a stand-in in its place, so that a client that can't be built stops no test of an
   update.
4. **Not planned:** a whole server on arm64, macOS and Windows in GitHub's machines. The guide calls the last two a trial.
