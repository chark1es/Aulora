# Bridge rehearsal

Takes a populated 1.9.1 server through the whole move on the real Compose stack: upgrade,
freeze, export, import into 2.0, restore and rollback. It covers most of what the bridge's own tests can't,
because they use a stand-in for the engine. The [final export guide](bridge-export.md) explains
what each command does.

| Date | Bridge | 2.0 | Result |
| --- | --- | --- | --- |
| 28 December 2026 | `10b5794e` | not yet a part of it | **Passed:** [run 52233304937][first] |
| 28 December 2026 | `38dc3859` | `1b04b540` | Every step passed but 12, which stopped halfway because of a mistake in the rehearsal itself: [run 52246742236][second] |
| 28 December 2026 | `0fd174fe` | `c88d4db8` | **All 14 steps passed:** [run 52249118019][third] |

**What the last run has proven,** with an export of the real engine and the real Compose stacks:

- A 1.9.1 server gets to the bridge, freezes under load and exports. Of 220 requests around the freeze 99
  were refused, 9 crossed it, and none was lost or cut short.
- 2.0 takes that export. No row was rejected, nothing differed, and nobody's access or sign-in changed.
- People sign in with their old password and second factor, and find 633 messages, 4 files, their boards,
  notes, calls, rights and settings. Bans and private places hold.
- 1.9.2 says "waiting" while the old server is frozen, and "ready" once its address leads to the new one.
  Webhooks and guest links work at the old address.
- Both ways back work: a new 1.x server from the export had the same 85 tables, and the old server went on
  after it had been frozen and replaced.

**What no run has shown** is [at the end](#what-no-run-has-shown). Before a server that people use moves, go
through [the first real move](first-move.md).

[first]: https://github.com/chark1es/Aulora/actions/runs/52233304937
[second]: https://github.com/chark1es/Aulora/actions/runs/52246742236
[third]: https://github.com/chark1es/Aulora/actions/runs/52249118019

## Run it

**On GitHub.** Actions → Bridge rehearsal → Run workflow. Choose the branch with the bridge, and
under "2.0" the branch, tag or commit to import into. The large channel gets 50,000 messages unless you choose
another number. The workflow has to be on `main` before GitHub shows it. The `bridge-rehearsal` artifact holds a
log for each step, the manifest, the [report of the import](import.md#the-report) as `import-report.json`, and the
container logs.

A second job builds 2.0 beside steps 1 to 9, and step 10 waits for it. If that or a step into 2.0
fails, steps 13 and 14 still run, because the way back must work then too.

**On a machine.** You need root, Docker with Compose 2.24, Git, Node.js 22.18 or newer, `openssl`,
`curl`, 8 GB of free memory and 40 GB of disk. The commits you test must be on GitHub.

```sh
sudo scripts/ci/bridge-rehearsal.sh start     # one step at a time, in the order below
sudo scripts/ci/bridge-rehearsal.sh all       # or every step, stopping at the first failure
sudo scripts/ci/bridge-rehearsal.sh clean     # delete the rehearsal's containers and files
```

`REHEARSAL_NEXT_REF` chooses another 2.0 than the one on `main`, and `REHEARSAL_LARGE` another number of messages
for the large channel, at least 1000. Writing them takes most of the time.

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
| `setup` says "unknown option '-" three times | 1.9.1 stops when a token that it generates starts with a dash, about once in 21 installs. The step tries again by itself, up to three times. Run `clean`, then `start` |
| A port is in use | Stop whatever holds 13210, 13211, 15432, 18080, 19000 or 19001 |
| `docker compose` can't read `.env` | You aren't root. `setup` takes ownership of that file. This also holds for a real server |

## 2. `seed` — synthetic people

Forty people sign up. They write 600 messages, a thread, quotes, an edit, a pin and a reaction.
There are five files, one of them with 2.5 MB, a private channel, a direct message, a permanent and
a temporary ban, a webhook and a call scheduled three days ahead. Also:

- one channel with 50,000 messages. Every hundredth begins a thread with two replies, and is quoted once.
  Somebody has read half of it
- a JPEG and a PNG that say where they were taken, as files, and the JPEG also as a profile picture. The apps of
  1.x take that out before they send a picture, but bots and old files still have it
- a role with rights of its own, and overrides for it and for one person in a channel
- a profile picture and a logo, both as SVG
- a board with labels, a limit, a card with everything on it, a comment and a file, an archived card,
  and a private board
- notes in folders, with a tag, two revisions and one in the archive, and a personal note
- one person's read mark, notification level and muted channel
- a bot with code, a variable, a token and one channel, which the runner starts
- a guest link for the call, and one that was withdrawn

**True afterwards:** everything reads back through the web address. An outsider can't read the
private channel or board, and a banned person can't write.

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
Signing in with the authenticator code works. The runner has started the bot, so that the import has
one to name.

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

**True afterwards:** every backfill says `finished`. If `attachmentScopes` wasn't before, the step also checks that
each message was read exactly once.

The server itself reads 500 messages a minute, so that nobody notices it. `prepare` runs the same pages one after the
other, and the cron may go on beside it.

| If not | Do this |
| --- | --- |
| "the server is frozen, so this can't be finished now" | Run `bridge unfreeze`, then `bridge prepare` again |
| "nothing has moved" with `memberRoles` or `attachmentScopes` | Read the engine's log, then run it again. It goes on where it was |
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
| "jobs did not finish in time" | One of the named jobs was already due when `freeze` began and is stuck. Read the engine's log for it. New jobs can't cause this. After "nobody can write any more" it names a job that still runs. Then run it again |
| "running jobs did not finish in time" | An action, such as a transcript summary, is still running. Repeat `bridge freeze`: it goes on waiting |
| "WARNING: new jobs keep coming" | The freeze went on. The named cleanup is held, so the export may contain rows that were being deleted. Note the names and report them |
| It takes much longer than a minute | It reads the list of finished jobs, which grows with each message of the last week. Note how many messages there were. See "A busy server" in the [export guide](bridge-export.md) |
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

## 10. `build` — 2.0

```sh
docker build -f rust/deploy/Dockerfile --target server --build-arg AULORA_VERSION=2.0.0-rehearsal.1 \
  -t aulora-server:2.0.0-rehearsal.1 rust      # and the same for tools and proxy
cargo build -p aulora-operator --locked        # auloractl, in the container of the compiler
```

On GitHub another job does this, and `pack` and `unpack` bring the result to this machine.
A real move downloads signed images and `auloractl` instead.

**True afterwards:** `next-commit.txt` in the report names the commit of 2.0.

| If not | Do this |
| --- | --- |
| It doesn't compile | The branch is the problem, not the move. Choose another commit |

## 11. `import` — into an empty 2.0 server

On the machine of the old server, as [the guide to the import](import.md#procedure) describes it. The new server
gets a name and a port of its own, and the public address of the old one.

```sh
auloractl install --yes --no-start --local-images 2.0.0-rehearsal.1 --answers answers
auloractl import --old-env old.env
auloractl import <export> --digest <sha256> --rehearsal
auloractl import <export> --verify
```

**True afterwards:** the encryption key, the secret for second factors, the keys for browser
notifications and the limits of the old server came along. The import is verified: no row was rejected,
nothing differs, and nobody's access or sign-in changed. The report names the bot and both SVG pictures.

The log lists each table with what was stored, and everything that stayed behind with the reason.
What to know when you read it:

- **A small number under "stored" is no loss by itself.** Several parts can read one table, and each counts
  all of its rows. Of 115 members, the part for profiles stored the one with a text about themselves. The rest is
  under "nothing to do", which our log calls "not for this part".
- **After the first command it says "Imported, but not verified".** That is as it should be. Run the second.
- **An SVG logo with words in it** is drawn with another font. Compare it with the old one.
- **A bot that the old server ran stands still,** also if it was switched on.
- **The audit log is kept for good** until an owner chooses a time. 1.x deleted entries after 180 days.

| If not | Do this |
| --- | --- |
| "doesn't know the table" | The bridge exports a table with rows that 2.0 has no plan for. Add it to `import/tables.rs`. **This blocks the release** |
| A setting wasn't taken over | Compare the names in both `.env` files. Without the old key nothing opens |
| Rows were rejected, or something differs | **This blocks the release.** Find the row by its ID in `convex.zip` |
| "nobody learns that" | The import worked, but its report doesn't tell the operator |

## 12. `moved` — 2.0 as the same people

```sh
echo AULORA_OPEN_REHEARSAL=1 >> .env
auloractl install --yes --local-images 2.0.0-rehearsal.1
```

It says that it leaves out the test mail because this is a rehearsal, and ends with success.

People look for what they had, each through their own account.

**True afterwards:**

- They sign in with the password of 1.x, one of them with one that was changed, and one with the
  second factor. A wrong password and a wrong code are refused.
- Every message is there, also those that were accepted just before the freeze. The thread, quote,
  reaction, edit and pin are at their messages, and the files have the same bytes. So have
  the pictures with a place in them: the move changes nothing in a file.
- The large channel has every message in the same order, with its threads, quotes and the read mark.
- Both bans hold. An outsider reaches neither the private channel nor the private board, and the
  conversation has its two people. Roles and overrides give and take the same rights.
- The call has its time and people, and the guest link leads to it. The withdrawn one doesn't.
- Boards, notes, read marks, notification settings and the bot are the same. The bot stands still.
  The SVG pictures are PNGs, and the one from a phone is the same.
- The webhook works with its old path and secret, and a new message can be written.
- The code of the released app says "waiting" for the old server and "ready" for the new one.

Then the old server stops, and the ports of its site and its API lead to the new proxy, as on the
evening of a move. A 1.x app now hears "ready" at both, and the webhook and the guest link work at their old address.
Afterwards the old server gets its ports back.

| If not | Do this |
| --- | --- |
| The address answers 404 | The proxy takes the name of the site for an old address. See `AULORA_LEGACY_HOSTS` in its log |
| `auloractl` doesn't end with 0 | Read its last lines. After 1 the server didn't start. After 3 it runs, but the installer didn't see that this is a rehearsal |
| Something is missing or different | **This blocks the release.** The verification of step 11 missed it, so it needs a test there too |
| Somebody sees what they mustn't | **This blocks the release** |
| "waiting" at the new server | It reports a version below 2. Apps would never lead people on |

## 13. `restore` — into an empty 1.x server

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

## 14. `unfreeze` — roll the original back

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

## What no run has shown

- **Real devices and the 2.0 apps.** Step 12 speaks to the server as they do, but shows no screen. The way
  from a 1.9.2 app to the 2.0 app is only decided there, not taken.
- Real Google, GitHub or Apple sign-in, email, push, calls and streaming.
- The published bridge images, which don't exist yet. Repeat it with them at M10, without
  `BRIDGE_ALLOW_UNRELEASED`.
- **Large servers.** No run has had more than 640 messages yet. The next one has a channel with 50,000. For
  millions there is only [a measurement of the import alone](import.md#if-something-goes-wrong), and none of
  the freeze and the export. Many or very large files are missing too.
- Remote key managers, Coolify and storage outside MinIO.
- **Signed 2.0 images, TLS and separate host names.** `rust/deploy/test` covers those, but not in a move.
- Folder names and board columns, which only the import compares, and the live updates of an open app.

After a run, write the date, commit, result and link at the top, and correct whatever this page got
wrong.
