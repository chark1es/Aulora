# Bridge rehearsal

Takes a populated 1.9.1 server through the whole move on the real Compose stack: upgrade,
freeze, export, restore and rollback. It covers most of what the bridge's own tests can't,
because they use a stand-in for the engine. The [final export guide](bridge-export.md) explains
what each command does.

**Status, 28 December 2026: never run.** The steps come from reading the code. Expect the first
run to correct some of them.

## Run it

**On GitHub.** Actions → Bridge rehearsal → Run workflow, and choose the branch to test. The
workflow has to be on `main` before GitHub shows it. Expect about 30 to 45 minutes. The
`bridge-rehearsal` artifact holds a log for each step, the manifest and the container logs.

**On a machine.** You need root, Docker with Compose 2.24, Git, Node.js 22, `openssl`, 8 GB of
free memory and 20 GB of disk. The commit you test must be on GitHub.

```sh
sudo scripts/ci/bridge-rehearsal.sh start     # one step at a time, in the order below
sudo scripts/ci/bridge-rehearsal.sh all       # or every step, stopping at the first failure
sudo scripts/ci/bridge-rehearsal.sh clean     # delete the rehearsal's containers and files
```

It uses its own directory (`/srv/aulora-bridge-rehearsal`), project names and ports, so it
doesn't touch another Aulora server on the machine. Everyone in it is synthetic. Never point it
at real data.

If a step fails, read its message first, then the table for that step. Run `logs` to collect the
container logs before `clean`. A step can be repeated unless its table says otherwise.

Commands below run from `infra/docker` of the stack, and `bridge` is short for:

```sh
bridge() { docker compose --profile backups run --rm --no-deps \
  -e BRIDGE_ALLOW_UNRELEASED=1 backup bridge "$@"; }
```

`BRIDGE_ALLOW_UNRELEASED=1` is for rehearsals only. A real move uses the published bridge
images and never sets it.

## 1. `start` — the published 1.9.1

```sh
git checkout v1.9.1 && docker compose pull && docker compose up -d --no-build
```

The `deploy.sh` of 1.9.1 stops with "Expected one engine image", so this installs as
`install.sh` does.

**True afterwards:** the server answers, runs the published 1.9.1 images and has one owner.

| If not | Do this |
| --- | --- |
| The images can't be pulled | The step stops. Check the network and run `clean`, then `start` |
| A port is in use | Stop whatever holds 13210, 13211, 15432, 18080, 19000 or 19001 |
| `docker compose` can't read `.env` | You aren't root. `setup` takes ownership of that file. This also holds for a real server |

## 2. `seed` — synthetic people

Forty people sign up. They write 600 messages, a thread, quotes, an edit, a pin and a reaction.
There are three files, a private channel, a direct message, a role, a permanent and a temporary
ban, a webhook and a call scheduled three days ahead.

**True afterwards:** everything reads back through the web address. An outsider can't read the
private channel and a banned person can't write.

| If not | Do this |
| --- | --- |
| A sign-up or a message is refused | The 1.9.1 server is the problem, not the bridge. Read its log. Repeat from `clean` |
| It fails halfway | It can't be repeated on the same server. Run `clean`, then `start` |

## 3. `upgrade` — 1.9.1 to the bridge

```sh
git checkout <bridge commit> && ./deploy.sh --build
docker compose --profile backups build backup
bridge status
```

A real move pulls the published images instead of building.

**True afterwards:** `bridge status` answers with phase `open`, and every message, file, ban and
private channel from step 2 is unchanged.

| If not | Do this |
| --- | --- |
| `setup` fails while deploying | A stored row doesn't fit the new schema. **This blocks the release.** Keep the row's table and error |
| `bridge` can't run a function | `setup` didn't deploy this commit. Build it again |
| Something reads back differently | **This blocks the release.** Compare that row in Postgres with `state.json` |

## 4. `accounts` — sign-in on the live engine

One person signs in, one signs up, one changes a password and one turns on two-factor
sign-in. Every one of these writes goes through `authWrites.ts`.

**True afterwards:** all four work. The old password is refused with 401 and the new one works.
Signing in with the authenticator code works.

| If not | Do this |
| --- | --- |
| An "ArgumentValidationError", or status 422 or 500 | **This blocks the release:** nobody could sign in after the upgrade. Read the engine's log for the argument it refused, and compare `authWrites.ts` with the component |
| Status 503 | The server is frozen. Run `bridge unfreeze` and find out why |
| Only two-factor sign-in fails | Check the `twoFactor` patch in `patches/`. The export needs these rows |

## 5. `prepare` — backfills

```sh
bridge prepare
bridge status
```

**True afterwards:** every backfill says `finished`.

| If not | Do this |
| --- | --- |
| It times out on `memberRoles` or `attachmentScopes` | They advance once a minute. Large servers need longer: set `BRIDGE_DRAIN_TIMEOUT` in seconds. If the count stands still, read the engine's log for the cron |
| `setupMigrations` or `encryptionKey` is unfinished | Run `docker compose run --rm setup` and repeat |

## 6. `freeze` — drain and freeze under load

People keep signing up four times a second, and one message is sent each second, through the
whole step.

```sh
bridge drain
bridge freeze
docker compose stop bot-runner transcriber
bridge gate 2.0.0
```

**True afterwards:** while draining, messages were accepted and calls were refused. The phase is
`frozen` and clients see minimum version 2.0.0.

| If not | Do this |
| --- | --- |
| "jobs did not finish in time" | One of the named jobs was already due when `freeze` began and is stuck. Read the engine's log for it. New jobs can't cause this |
| "running jobs did not finish in time" | An action, such as a transcript summary, is still running. Repeat `bridge freeze`: it goes on waiting |
| "WARNING: new jobs keep coming" | The freeze went on. The named cleanup is held, so the export may contain rows that were being deleted. Note the names and report them |
| "End every call before freezing" | Someone joined a call that was already running. Run the step again |
| The freeze is on, but the step failed later | `bridge freeze` is safe to repeat. It continues with holding jobs |

## 7. `frozen` — a write during the freeze

**True afterwards:** a message, sign-up, sign-in and password change are all refused with
"temporarily unavailable". The webhook answers 503 with `Retry-After`. A person who was signed
in still passes the session check, reads the history and downloads the files.

| If not | Do this |
| --- | --- |
| A write was accepted | **This blocks the release.** Find how it got in, and add it to `freeze-coverage.test.ts` |
| It was refused with other words | Released clients could drop the text instead of keeping it. Fix the message |
| A read fails | People lose access during the move. Read the engine's log for the refused function |

## 8. `export`

```sh
docker compose --profile backups run --rm --no-deps backup bridge export   # must refuse
bridge export
```

**True afterwards:** without the rehearsal setting, the unreleased image is refused. With it:

- Every sign-up and message that was accepted in step 6 is in the export, and no refused sign-up
  is there complete. No user is newer than the freeze.
- The scheduled call's job is held, no job was refused and lost, no file is missing, and there
  is one second factor.

The step also prints how many requests were running when the freeze began. If it's 0, repeat the
rehearsal: the race wasn't tested this time.

| If not | Do this |
| --- | --- |
| "EACCES" or "permission denied" on `/backup` | An older release made the volume. The [export guide](bridge-export.md#operator-procedure) has the command that fixes it |
| "was lost", "refused but stored" or "newer than the freeze" | **This blocks the release.** Keep `load.json` and the export |
| A Better Auth row "written after the freeze" | It may have finished in the same instant. Unfreeze, drain and freeze again. If it returns, it blocks the release |
| A stored file is missing or damaged | Check the object store. `BRIDGE_ACCEPT_MISSING=1` is only for files that were lost long ago |

## 9. `verify` — a copy

```sh
bridge verify <copy>
```

**True afterwards:** the copy outside the volume is accepted, and the same copy with one extra
byte is refused.

| If not | Do this |
| --- | --- |
| The untouched copy is refused | Copy it again and compare the digests. If they match, the check is wrong |
| The changed copy is accepted | **This blocks the release** |

## 10. `restore` — into an empty 1.x server

A second, empty stack gets the same secrets and other ports.

```sh
docker compose run --rm -v "$PWD/export:/restore:ro" --entrypoint bash setup -lc '
  cd /app/packages/convex
  export CONVEX_SELF_HOSTED_ADMIN_KEY="$(generate_key "$INSTANCE_NAME" "$INSTANCE_SECRET")"
  bunx convex import --replace-all --yes /restore/convex.zip'
bridge status      # phase frozen: the snapshot carries the freeze
bridge export      # compared with the first export
bridge unfreeze
```

**True afterwards:** the restored server starts frozen. An export from it has the same rows in
every table, apart from sessions, signing keys and the engine's own table list. After
`unfreeze`, everyone can sign in, two-factor sign-in included, and all history and files are
intact.

| If not | Do this |
| --- | --- |
| The import refuses the `_components` tables | Better Auth data can't return this way. **This blocks the release,** because the operator would have no tested way back. Test `postgres.dump` instead |
| A table differs | The message names it. Look at one row in both archives. A loss blocks the release |
| Messages can't be read | The stack has another `AULORA_ENCRYPTION_KEY`. Copy the secrets again |
| Nobody can sign in | Check `BETTER_AUTH_SECRET`, and that `bridge unfreeze` ran |

## 11. `unfreeze` — roll the original back

```sh
bridge gate off
bridge unfreeze
docker compose up -d
```

**True afterwards:** messages and sign-ups work, clients see no minimum version, the history is
unchanged, and the scheduled call has its job again.

| If not | Do this |
| --- | --- |
| Writes are still refused | Run `bridge unfreeze` again: it continues where it stopped |
| Clients are still told to update | The owner saved a minimum version in Instance settings, or `.env` sets one |
| The scheduled job is gone | A rollback would lose jobs. **This blocks the release** |

## What it doesn't cover

- Real devices, real Google, GitHub or Apple sign-in, email, push, calls and streaming.
- The published bridge images, which don't exist yet. Repeat it with them at M10, without
  `BRIDGE_ALLOW_UNRELEASED`.
- Large servers. Forty people and 600 messages say nothing about how long a big export takes.
- Remote key managers, Coolify and storage outside MinIO.
- The 2.0 importer. It can use this rehearsal's export as its first real input.

After a run, write the date, commit, result and link here, and correct whatever this page got
wrong.
