# Moving your server from Aulora 1 to 2.0

> **Nobody can do this today, and 2.0 doesn't wait for it.** A real move needs an export that only release 1.9.2 can make,
> and 1.9.2 won't be published (decided on 28 December 2026). 2.0 is a new product, and a server begins empty. This page
> stays for the code that is there and for rehearsals.

For whoever runs an Aulora server. Do the steps in this order. Everything before step 8 can be thrown
away, and until then the old server is the real one.

**2.0 is a new server and not an update.** Accounts, messages, files and settings move into it once. A 1.x
server never becomes 2.0 by itself, and its update page doesn't offer it.

Plan two evenings: one to rehearse while everybody works on (steps 1 to 4), and one for the move, when
nobody can write (steps 5 to 9).

## Before you begin

- **A machine** with Docker, Compose 2.24 or newer, two processors, 4 GB of memory, and three times the space that
  your files take: for the export, the storage and the first backup. For transcripts of calls add 2 GB of memory.
  All services together took about 1.7 GB under load in [our measurement](../rust/deploy/README.md#memory-and-processor).
- **Room for the messages:** 2 GB of space, and 3 GB more for each million of them. Stored files come on top.
- **Time for the messages:** importing and comparing took 3 minutes for one million and 18 minutes for five million, on
  a machine with 4 processors and 16 GB of memory. More messages aren't measured, and with more of them each one takes
  longer. Files and everything else come on top, so [go by your rehearsal](#4-rehearse).
- **A mail relay.** 2.0 doesn't let anybody join before it could send a letter.
- **The same public address** as now. Links of guests, invites and sign-in providers contain it. The address
  that 1.x had for its API must go on existing too.
- **Read [what changes](rust-redesign/changes-from-1x.md)** for people, bots and scripts. The first tables of
  each section can break something.
- **Bots that run inside the server stand still after the move.** 2.0 has no runner, and whether it will get
  one isn't decided. Run their programs elsewhere, or wait.
- **iPhones and phones with Google's services are woken only by a push relay.** 2.0 starts none by itself. If yours
  ran next to the old server (`--profile push-relay`), it goes away with it, and phones get no notifications while
  they sleep. Step 3 takes it along together with its keys. A relay on another machine goes on, and needs nothing.
- **Phones without Google's services** got no notifications while the app of 1.x was closed. The one of 2.0 can be woken
  by another app through UnifiedPush, such as ntfy, and needs no relay for that. A push server at home has to be in
  `UNIFIEDPUSH_ALLOWED_HOSTS`.
- **Everybody needs the new app, but only after the move.** Then 1.x apps say so and lead there by themselves. In a
  browser it is enough to reload. Don't send links before: the new app can't open your server until step 8. Tell
  people beforehand:
  - **Update the app now, to 1.9.2 or newer.** Older ones need two steps after the move.
  - **Computers and phones that are too old** go on in a browser. The new app needs macOS 12, Windows 10 version
    1809, iOS 18 or Android 10. From 1.9.2 on, the old app says so and stays.
    The browser needs updating first: Safari 16, Chrome or Edge 108, or Firefox 102. Safari on macOS 10.15 is too
    old, so people need Firefox there. Browsers that have ended for a system get no more security fixes.
  - **Send what is unsent.** Drafts and waiting messages don't move to the server. 1.9.2 can export them and hands them
    over to the new app. An older one can do neither.
  - **Whoever has a workspace on another 1.x server** opens that one in a browser until it has moved too. The new app
    can't.
  - **Know your password.** Everybody signs in again after the move.
- **All of them sign in on the same evening, and one address has a limit:** 30 sign-ins at once, then 20 a minute.
  An office usually has one address, so let a large one come in groups. If another proxy stands in front of the
  new server, name it in `AULORA_OUTER_PROXIES`. Otherwise all people together count as one address.
  [How to find its address](../rust/deploy/README.md#tls-and-addresses).

## 1. Bring the old server to the last 1.x release

Only its export can become a real server. Make a backup, update as always, and see that it runs.

## 2. Install 2.0 next to it, without starting it

On the new machine, download `install.sh` (or `install.ps1`) from [the newest release for servers][servers] and run it. What
GitHub calls the latest release is always one of 1.x, so don't take it from there.

```sh
sh install.sh --no-start
```

It asks for the public address and your mail relay. Enter the address that people use today, although it
still leads to the old server. It takes no traffic yet.

On the *same* machine, the new server needs a name of its own. Add
`--set COMPOSE_PROJECT_NAME=aulora2`, and with `--set AULORA_HTTP_BIND=127.0.0.1:8090` another port than
the old one. Otherwise the installer refuses, because the two would remove each other's containers.

## 3. Take over the old settings

Copy the old `infra/docker/.env` to the new machine, readable for you alone:

```sh
auloractl import --old-env old.env
```

It lists by name what is missing or different, never shows a value, and asks before it changes anything.
Say yes to encryption, push notifications, sign-in and moving from 1.x. Otherwise content can't be opened,
browsers get no notifications, and people can't sign in. [This table][settings] says why each matters.

**Limits of your own count only if you take them over.** If the old server had `SEND_RATE_LIMIT` and
`SEND_RATE_WINDOW_MS`, say yes to them too. Otherwise nobody can send more than 30 messages in 10 seconds,
which bots notice first. Uploads have a limit too, `UPLOAD_RATE_LIMIT` with `UPLOAD_RATE_WINDOW_MS`. 2.0 lets everybody
begin 300 at once and then 10 a second, and 1.x let them begin 30 a minute. "Good to know" names such differences, and what 2.0 no longer has.

Then delete the copy.

## 4. Rehearse

**Never start a copy of the old server for this.** It has the real mail and push settings, and would write to
your people. Freeze the real one for a short time at night instead:

1. Do step 5, but **leave out `bridge gate`**. Otherwise every app says that the server is moving.
2. Open the old server again with `bridge unfreeze` and `docker compose up -d`. People can write again, and
   what was planned meanwhile goes on.
3. Do step 6 without any hurry, and **add `--rehearsal` to the first import**.

Then set `AULORA_OPEN_REHEARSAL=1` and start it with
`auloractl install`. Such a server sends nothing and can never become the real one. The installer therefore
leaves out the test mail, says so, and ends with success. Exit code 3 still means that mail doesn't work
on a server that should send it.

Write down how long the export and the import took. Look at the report, sign in with your password, and open
old messages and files. Signing in with a provider doesn't work here, because the rehearsal reaches nobody. **Compare the logo and profile pictures** if some were SVG files. They are PNG now, and one with text in
it may have been drawn with a replacement font. The report names each. If you don't like one, upload it as
PNG to the old server before the move.

Afterwards remove its data, in the folder `aulora` of the new server:

```sh
docker compose --profile '*' down --volumes
```

Take `AULORA_OPEN_REHEARSAL` out of `.env` again, or the real import refuses to begin. The other settings stay, so
go on with step 5.

## 5. Freeze the old server and export

Two things must not get in the way of a frozen server:

- **Updates.** Set `AULORA_AUTO_UPDATE=false` in its `.env`, and stop `update.sh --watch` if it runs. Don't run
  `deploy.sh` or `setup` either.
- **The nightly backup.** It starts at 03:00 UTC, or at your `BACKUP_HOUR_UTC`. Be done before, or begin after it.

Tell people when it starts. In `infra/docker` of the old server:

```sh
bridge() { docker compose --profile backups run --rm --no-deps backup bridge "$@"; }
bridge status
bridge prepare       # everybody can still work. It says how long it takes
bridge drain         # no new calls. Messages still work
bridge freeze        # from here on nobody can write
docker compose stop bot-runner transcriber livekit
bridge gate 2.0.0    # apps say that this server is moving, and offer nothing yet
bridge export        # note the digest that it prints
bridge verify /backup/bridge/<time>
```

The export is in a Docker volume, readable for the backup's own account alone. Take both files out like this, so that
they belong to you:

```sh
umask 077
mkdir ~/export
for file in manifest.json convex.zip; do
  docker compose --profile backups run --rm --no-deps -T --entrypoint cat backup \
    "/backup/bridge/<time>/$file" > ~/export/$file
done
```

Copy them to the new machine, for example with `scp -r ~/export new-machine:`. They hold private data and password
hashes, so keep them off shared storage. The digest in step 6 shows whether they arrived whole. [The details](rust-redesign/bridge-export.md#operator-procedure).

## 6. Import and compare

```sh
auloractl import /path/to/export --digest <sha256>
auloractl import /path/to/export --verify
```

If it stops, run the same command again. It goes on where it was. The second command reads everything
again and compares it. **No server starts before that has passed.** [The report][report] names bots that
stand still, damaged rows and people for whom something changes.

## 7. Start it where only you can reach it

```sh
auloractl install
auloractl check
```

**From this start on the new server is a real one.** It sends mail, and reminds people of planned calls, also
while its address still leads to the old server. So look quickly, write nothing, and go on to step 8 or back on
the same evening.

The public address still leads to the old server, so `check` complains about that and nothing else should
be broken. To look at it, add a line to the `hosts` file of your own computer (`/etc/hosts`, on Windows
`C:\Windows\System32\drivers\etc\hosts`): the new machine's IP address, a space, and the host name of the public
address. **Any other address doesn't work,** because a browser may sign in only at the public one. Take the line out
again afterwards. Look for:

- old messages in a private channel, and an old file
- sign-in with a second factor, and with each provider that you use
- the test mail, which has to arrive
- a notification on a sleeping phone, if you have a push relay
- a call, if you use them: `auloractl install --calls`, or `--relay`

**If something is wrong, go back now.** [Nothing is lost yet](#the-ways-back).

## 8. Send traffic to the new server

A day before, let your DNS entries expire after 5 minutes, so that this takes effect at once.

Let the public address lead to the new proxy, and the address that 1.x had for its API too. Put that one
into `AULORA_LEGACY_ORIGIN` and `AULORA_LEGACY_HOSTS` if step 3 hasn't. It only tells old apps to update.
**From now on 1.x apps lead people to the new one**, because this server says that it is a 2.x.

**If the old API had the same name and another port**, such as `:3210`, that port has to lead to the new proxy too.
`AULORA_LEGACY_HOSTS` stays empty then. [How to add the port](../rust/deploy/README.md#tls-and-addresses).

`auloractl check` has to be free of `BROKEN` now.

**Once people write here, there is only forward.** The old server misses all of that. If something goes wrong
then, repair the new one.

### The ways back

| Until | How | What is lost |
| --- | --- | --- |
| Traffic goes to the new server | Stop the new one with `docker compose stop` in its folder `aulora`. On the old one run `bridge gate off`, `bridge unfreeze` and `docker compose up -d` | Nothing |
| Somebody writes on the new server | Lead both addresses back to the old one first, then the same | Nothing. Whoever has the new app already needs 1.9.2 again |
| Later | Don't. Repair the new server, or restore its backup | Everything that was written since the move |

Mail and reminders that the new server has sent can't be taken back.

## 9. On the same evening

- Tell people that they can go on: open the app, get the new one there, and sign in again. If an app doesn't manage
  that, [all apps are here][apps].
- `auloractl service install`, so that owners can update from the app.
- `auloractl backup`, then `auloractl restore <name>`, which only tries it. Set `BACKUP_S3_ENDPOINT_URL` for a
  second copy somewhere else.
- Copy `AULORA_ENCRYPTION_KEY` from `.env` to another machine. No backup can be read without it.
- Turn on what you use: `auloractl transcriber on` for transcripts, and `auloractl push-relay on` if step 3 couldn't
  take the relay along.
- **Look at the page for bots in the app.** It marks those that stand still since the move. Run their programs
  elsewhere, or tell people that they will be silent.
- Point bots and scripts to the new addresses.
- Revoke typed invite codes that are still open, such as `welcome-team`, and make new ones. Old backups hold
  hashes that confirm a guess.
- Remove `BETTER_AUTH_SECRET` from `.env` and run `auloractl install`. Only the import needed it.

## 10. After some weeks

Keep the old server switched off and its machine as it is until nobody misses anything. Then delete the
export, the old volumes and the old backups. Leave the old API address in place for as long as 1.x apps
may still be around.

[apps]: https://github.com/chark1es/Aulora/releases/tag/apps-stable
[servers]: https://github.com/chark1es/Aulora/releases/tag/server-stable
[settings]: rust-redesign/import.md#settings-that-have-to-come-along
[report]: rust-redesign/import.md#the-report
