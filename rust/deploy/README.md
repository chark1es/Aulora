# Deploying a 2.0 server

`auloractl` installs, updates and looks after a server on one machine with Docker. It writes
`compose.yaml` and a private `.env`, and everything runs from those two files. There is no cloud
account, no Redis and no Convex. **For the first time, follow [Installing 2.0](../../docs/installing-2.md).**

```sh
sh install.sh                       # Linux and macOS. On Windows: pwsh ./install.ps1
auloractl install --yes --answers my.env   # without questions
auloractl install --dry-run         # what it would do
```

It looks at Docker, the ports, the space and the memory first. A port that is taken, or data of an earlier
installation, stops it before the download. Then it asks for the public address, the first owner's address and a mail relay. Whoever types a password
there gets the owner's account at once. Without one, the installer prints a token, and the account is made
in the app. It makes up every other password and key. It ends with a test mail, and until a relay has accepted one nobody but the owner
can join (exit code 3). A restored copy and a rehearsal send nothing on purpose: there it skips the
letter and says what comes next. Run it again to repair an installation or finish the setup: it keeps the
settings and the version that are there, and takes `compose.yaml` from that version's image. The same answers do no harm
then: a line of the file that is empty changes nothing, and another root key is refused. `--set NAME=` empties a setting,
but never a secret. Remove those from `.env` by hand. No repair changes `COMPOSE_PROJECT_NAME`, and it refuses to begin if
the containers with that name belong to another folder, because it would give the other installation's database a new password.
[SETTINGS.md](SETTINGS.md) lists every setting.

Every value arrives as it was given, also with `$`, `#`, quotes and spaces. In a file for `--answers`, put
one with spaces or `#` into single quotes. A variable that your shell has exported is no answer: only
`.env` counts.

**Copy `.env` to another machine.** Its `AULORA_ENCRYPTION_KEY` is the root key: no backup can be read without it, and
backups don't contain it. With [the bundled Vault](#the-bundled-vault), copy `vault-unseal.json` too, to another place
than `.env`.

## What runs

| Service | What it is |
| --- | --- |
| `proxy` | nginx, the only entrance. TLS, WebSockets, upload limit, headers, and the old addresses of 1.x |
| `server` | The Rust server. Not root, read-only, no shell |
| `postgres`, `minio` | Data and files, in a network that nothing outside can reach |
| `setup` | Runs before each start: roles, database, migrations, rights, bucket. Then it ends |
| `certificate` | Runs before each start and at a renewal: gives the proxy and the relay their own copies |
| `backup` | Makes the nightly backup and those that owners ask for |
| `livekit`, `coturn`, `vault` | Optional: `--calls`, `--relay` and `auloractl vault setup` |
| `transcriber` | Optional: `auloractl transcriber on` |
| `push-relay` | Optional: `auloractl push-relay on` |

Images are pinned by digest. A signed release names those of our own.

**Database roles.** `aulora_owner` owns the tables and only `setup` and one-off commands use it.
`aulora_server` serves and can't change tables, triggers or the grants that protect second factors.
`aulora_backup` reads everything and writes only the history of backups and
which lost files are there again. The server refuses to start
if it owns its tables, or if the database has other migrations than its own.

## TLS and addresses

- **The bundled proxy has the certificate:** `--cert chain.pem --key key.pem`. After a renewal, run
  `auloractl reload-certificate` with the same options, for example as certbot's deploy hook. The proxy
  and the relay take it over without ending a call. The key stays readable for you alone: each of the
  two gets a copy that only its own account can read, in a volume that only root can enter.
  `auloractl` never makes a certificate. With an authority of your own, let yours be valid for
  825 days at most, because iPhones refuse a longer one.
- **Another proxy has it** (Caddy, Traefik, a tunnel): send it to `127.0.0.1:8080` with WebSockets, and
  put its address into `AULORA_OUTER_PROXIES` as the bundled proxy sees it. That is usually the first
  address of the `front` network, `172.31.238.1`. Without it everyone shares one rate limit.
- **Coming from 1.x:** put the host names of the old Convex addresses into `AULORA_LEGACY_HOSTS` and the
  one that apps used for the API into `AULORA_LEGACY_ORIGIN`. Keep their DNS and certificates. They only
  tell old apps to update. **Never put the server's own name there.** If both had one name and the API
  another port, as 1.x has it by default, `AULORA_LEGACY_HOSTS` stays empty. A port of the old address, such as
  `:3210`, has to lead to the proxy. Publish it in `compose.override.yaml`, with `8443` instead of `8080` if
  the bundled proxy has the certificate:

  ```yaml
  services:
    proxy:
      ports: ["3210:8080"]
  ```

  Also copy `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY` and `VAPID_SUBJECT` from the old server's `.env`.
  Browsers know the server by that key, and with another one everyone's browser notifications end
  without a word. The installer refuses to go on without the pair. If the old server had none, add
  `--new-push-keys`.

Calls need 7881/tcp and 7882/udp open, and a relay 3478 for both protocols. With a
certificate of the server's own, the relay also speaks TLS on 5349/tcp, which gets people out of the
strictest networks. Behind another proxy it has no certificate and doesn't offer that.

LiveKit tells the server who came and went at `/v2/calls/livekit`, inside the deployment's own network.
The proxy refuses that path to everyone. With a LiveKit elsewhere, the server therefore notices a crashed
app only when it looks by itself, up to 30 seconds later.

**The address of calls.** Apps send sound and pictures to `NODE_IP`, so LiveKit has to know it. By itself it
would ask STUN servers of Twilio and Google, and send every app there too. Ours asks nobody. Instead,
`auloractl install --calls` sets `NODE_IP` where it is certain:

| This server | `NODE_IP` |
| --- | --- |
| has a public address of its own, as most rented ones | That one, by itself |
| is in a private network, and its name leads to it there (at home, in an office, over a VPN) | Its own address there, by itself |
| is behind a router, or the NAT of a cloud | **The public address, and only you can say it.** The installer asks. The router has to pass 7881/tcp and 7882/udp on to this machine |
| runs on Coolify, or with Compose by hand | Set it yourself. Nothing looks for it |

- **Without an address there are no calls**, instead of silent ones. LiveKit then doesn't start, and its log has
  the line to add. Apps offer no calls, and owners see the reason in the overview of the administration.
- The server also asks LiveKit at each start which address it gives to apps. As long as that is one that only
  containers reach, it refuses calls, and says so in the same places.
- If the address changes, set the new one and run `auloractl install`.
- If your public address changes often, name a STUN server that you trust in `LIVEKIT_STUN_SERVERS` and leave
  `NODE_IP` empty. LiveKit then asks it at each start. Every app in a call asks it too, so whoever runs it
  learns the addresses of your people.
- `auloractl check` joins an empty call and says what apps hear: the address, and every STUN server.

The relay refuses every private address, so that nobody can use it to look around the network. A private
`NODE_IP` is the only exception, and never a range. It asks nobody for its address either. `TURN_URLS` must name
an address that the apps can reach. `auloractl check` sends data through the relay to LiveKit and back.
The addresses that it gives to apps, 49152 to 65535, stay in its container. Open 3478 and 5349 for it, and no range.

**Codecs.** Cameras use VP8, and shares may use VP9 or AV1. H.264 is left out, because not every app can
show it. `auloractl install --set LIVEKIT_VIDEO_CODECS=vp8,vp9` changes the list, and `aulora doctor` asks
LiveKit what it really allows, also one of your own.

## Notifications on phones

A sleeping phone can only be woken by Apple or Google, and they take that only from whoever published the
app. So the server asks a **push relay**, which holds those keys. It gets no content and no names. Without a
relay, these phones get no notifications while they sleep, and `auloractl check` says so.

| Whose app | What to do |
| --- | --- |
| Someone else's, such as ours from a store | Set `PUSH_RELAY_URL` and `PUSH_RELAY_TOKEN` to the relay of whoever published it |
| Your own | Set `APNS_KEY_ID`, `APNS_TEAM_ID`, `APNS_KEY_P8` and `APNS_TOPIC` for iPhones, `FCM_PROJECT_ID` and `FCM_SERVICE_ACCOUNT_JSON` for Android, or only one of the two. Then run `auloractl push-relay on` |

- Only the server reaches the bundled relay, inside the deployment.
- **Phones without Apple and Google need no relay.** The server asks the push server that such a phone names
  through [UnifiedPush](https://unifiedpush.org), and there is nothing to set up. That server hears which server
  sends something and when, and can't read it. It must have a public https address. For one in your own network, such
  as ntfy at home, name its host in `UNIFIEDPUSH_ALLOWED_HOSTS`. `UNIFIEDPUSH_ENABLED=false` turns all of it off.
- `auloractl push-relay off` removes it. The keys stay in `.env`.
- On Coolify, `AULORA_PUSH_RELAY=1` starts it, with `PUSH_RELAY_URL=http://push-relay:8790` and a token.

## Transcripts of calls

`auloractl transcriber on` starts the program that turns voices into text, and `auloractl transcriber off`
removes it again. It is off by default. An owner then turns transcripts on in the app and downloads the
model there, about 650 MB. It needs up to 2 GB of memory, which `TRANSCRIBER_MEMORY_LIMIT` limits, and no
graphics card.

- Clients send each voice to `/transcribe/ws`. Nothing else of the program can be reached from outside,
  and what it hears it tells the server inside the deployment, where the proxy refuses `/transcription/`.
- Sound is never stored. Transcripts stay readable after `off`, and the model stays in the volume
  `transcriber`.
- `doctor` asks it how it is while the addon is on, and says if its reports don't arrive.
- **Summaries** are written by a service that an owner enters in the app. One in your own network has to be
  in `SUMMARY_ALLOWED_HOSTS`, as `host:port`. One on this machine is `host.docker.internal:<port>`, and has to
  listen on more than `127.0.0.1`. Nobody can allow the addresses where clouds keep their credentials.
- It is [a program in Python](../../infra/transcriber/README.md). Only the service `transcriber` in the Compose
  files knows it, so another one is exchanged there. `AULORA_SPEECH_IMAGE` takes another image that speaks the same
  protocol.
- On Coolify, setting `TRANSCRIBER_TOKEN` turns it on.

## Bots

This server runs no bots itself, and there is no bot runner in this deployment. Whether 2.0 will have one
isn't decided. Bots that run elsewhere work with their token. **Bots that ran inside a 1.x server move
with their code and settings, and stand still.** The report of the import names each of them. To go on,
run the program elsewhere. `AULORA_HOSTED_BOTS` and `BOT_RUNNER_TOKEN` are for tests with a runner of your
own.

## Moving from Aulora 1

**Only rehearsals work, and nothing else is planned:** a real move needs release 1.9.2, which won't be published.
[Its guide](../../docs/moving-to-2.md) stays for the code that is there. What the commands do:

- `import --old-env` compares the push keys, addresses, mail, sign-in, encryption keys, limits, the nightly
  backup, a storage or LiveKit somewhere else, and the clients for GitHub and Google. It lists by name what
  is missing here or different, never shows a value, and copies nothing without a question. Encryption keys
  can only change before anything has run here. Settings that an owner saved in the old app aren't in that
  file, and the import brings those by itself. A value with a `$` it leaves to you, because Compose may
  have replaced it.
- `import` keeps the server and the backups stopped and shows the export to the importer read-only. If it
  is interrupted, run the same command again.
- No server starts on an import that isn't finished and verified. `install`, `check` and `update` say so
  at once.
- A server from 1.x without `AULORA_ENCRYPTION_KEY` was sealed with `INSTANCE_SECRET`. Set that, and the
  installer makes no other key.
- `--rehearsal` tries the move with any 1.x build. With `AULORA_OPEN_REHEARSAL=1` a server starts on it. It
  runs no jobs and reaches nobody, and the database can never become the real server.

## Updates

```sh
auloractl update            # or an owner in the app, if `auloractl service install` was run
auloractl resume            # after a power cut in the middle, also of a rollback or a restore
auloractl rollback
```

The installation's folder has to be on a disk of this machine. Some network disks can't promise to keep what is written
if the power fails, and there no update, restore or rollback begins. One that was interrupted isn't taken up again
there either.

1. The release's signature and the images' digests are checked, and the images are fetched.
2. The proxy tells visitors to wait, the server stops, and a backup is made.
3. The new version migrates the database and starts **on trial**: it answers only health checks, runs
   no jobs and sends nothing. Then the new proxy starts, and has to give out the page and reach the server. If the
   server isn't well within three minutes, and stays so for some seconds, or the proxy within one, the
   old version **and its database** come back by themselves. Nobody could write in between, so nothing
   is lost, and nothing was sent twice.
4. Then it is accepted: it starts its work and lets people in, without a restart. From here on
   `auloractl resume` only finishes the update and never goes back.

**Migrations only go forward.** `rollback` after an accepted update costs nothing if the version didn't
change the database. If it did, the only way back is the backup from step 2, and what people wrote
since is lost. It says so and needs `--restore-backup`. That backup stays for as long as this way back
is open, whatever `BACKUP_RETENTION` says.

`auloractl rollback` needs only what is on this machine, so a second store that can't be reached doesn't stop it.

If the storage has lost files since the backup before, the update stops before it changes anything, and
says so. Look for them, or start it again to go on without them.

**After a power cut nothing else begins until `auloractl resume` has finished or undone** what was
interrupted. `auloractl watch` does that by itself when the machine is back, and `check` says it.

`auloractl watch` carries out what owners ask for. It listens on nothing and takes only `check`,
`download` and `install`. `auloractl service install` keeps it running with launchd or systemd. What it installs is
the version that the owner saw and approved, or nothing: a newer offer, another channel or another release key makes a download void,
and it has to be downloaded again. It goes on looking while one waits.

**On Linux the service ends when you sign out,** also in the middle of an update, unless you allow it to go on once:
`sudo loginctl enable-linger <your user>`. `service install` and `check` warn as long as that is missing.

**An update doesn't replace `auloractl`.** If it is older than the server, `update` and `check` say so. Then take
`install.sh` of that release, on Windows `install.ps1`, and run it as they say. It keeps every setting and all data.
The program doesn't exchange itself, because if that went wrong, the tool for repairs would be what is broken.

## Backups

Each backup is a dump of Postgres, then a copy of the whole bucket, with the bundled Vault also its closed storage,
and then a manifest with the digest of
everything. Files are stored once and shared by all backups. The files are encrypted already, but the
dump holds names, addresses and password hashes, so treat it as private.

```sh
auloractl backup
auloractl restore <name>              # a trial: restores a copy, checks it, removes it
auloractl restore <name> --replace    # the real thing
auloractl restore --undo              # back to the data from before it
auloractl restore --forget            # give that up, so that deleted files go
auloractl go-live
```

- The trial compares every file that the database names with its recorded digest, and checks that each
  key version in use can be opened. Owners see its result. Run one now and then. Several can run at once.
- **`BACKUP_RETENTION` never deletes the last whole backup.** It counts only backups without lost files and, with the
  bundled Vault, only those that have its storage. It
  keeps the last one of each day for itself, so that many on one day don't push out the days before. A
  file that the storage lost is taken over from an earlier backup into each new one. Owners get mail then, unless the nightly backups are off,
  and restoring the newest backup puts it back. **A file that no backup has** makes every later backup
  incomplete, and owners read that in the overview, until somebody gives it up: `auloractl restore
  <the last backup> --replace --force` and then `auloractl go-live`. Backups after that are whole again. If the file
  turns up later, the next backup notices it, and it counts like any other.
- **The backup service lists every stored file in memory.** Its 512 MB are enough for about 480,000 files.
  With more, a backup says how much it needs before it begins, and `BACKUP_MEMORY_LIMIT` gives it that.
- By default all copies are on the disk that also holds the data, and `check` and `doctor` say so. Set
  `BACKUP_S3_ENDPOINT_URL` for a second copy somewhere else. It needs a bucket of its own: a backup copies the whole
  bucket with the files, so in the same one each would contain all the ones before. `auloractl`, `setup` and the backup
  itself refuse that. Each backup compares the sizes there and reads
  a thirtieth of the files back, so that damage is found within a month and repaired. Some providers
  charge for that.
- A restored server sends **no mail, push, webhook or licence report** until `go-live`. The same is true
  of any copy of the database at another address. Jobs that were waiting stay put (`aulora jobs dead`),
  and everyone signs in again. It shows files, and stores and deletes none. Its backups stay on its own machine, so that it can't push the real
  server's backups out of the second store.
- **A restore brings back what was taken away since:** members who were removed or banned, roles, and the
  tokens of bots and webhooks, also those that were replaced because somebody else knew them. **Invites and links for
  guests that were revoked since are open again, and old passwords and second factors hold again.** The report
  and `go-live` say all of this, with the names of the bots and webhooks and the number of open invites and links.
  The tokens of AI clients (MCP) are deleted.
- **The replaced database is kept** as the way back. `auloractl restore --undo` exchanges the two again,
  and `auloractl restore --forget` gives it up. Both databases use the same storage, so **until then no
  file is deleted from it, also not after the usual 30 days**. `doctor` and the owners' overview say so
  from the first day, and owners get a mail after 14 days and then each week. What a failed update left
  behind holds up nothing, and `--forget` removes it too. A restore works in a database `aulora_restore_<time>`, with a
  comment that says so, and one that is kept has another. What only has such a name is never removed, and `--undo` never
  goes back to it. If the first previews kept it, both commands say how to tell Aulora so.
- **Files that are lost are named, and stop a restore.** The server keeps the data that it had. `--force`
  goes on without them, for good: their versions then say that they are lost, and older ones can be
  brought back. The same goes for `--undo` and for `auloractl rollback --restore-backup`. Both read every file whole,
  so with many files they take a while. `--undo` also stops if a root key isn't here that the old database needs.
  `--force` goes on without an older key. Without the active one it doesn't, because then no server would start. An older
  key is also needed for the receipts of commands, which last a month: without it, a device that sends one of those
  once more is refused.
- **Over a file that is there, a restore writes only what its database knows as the right one.** Others stay as they
  are, because the replaced database may need them, and the report says how many.
- **The backup of another server** needs `--force`, because its data would take the place of yours. So does any backup
  if the data that is here can't be read, because then nobody can tell whose it is, and one from before its server had
  an owner.
- **A storage limit counts right after a restore.** Files from after the backup take up space without
  belonging to anyone, so they count as deleted ones. If those are more than the limit, nobody can upload
  until `--forget`, or until an owner raises the limit.
- **On a new machine:** put the old `.env` into the folder `aulora`, with the bundled Vault also `vault-unseal.json`, and
  run `auloractl install`. `auloractl backup list` shows what is in the second
  store. Then `auloractl backup fetch <name>`, `auloractl restore <name> --replace` and `auloractl go-live`.
  Don't claim the empty server: while it has no owner, it makes no nightly backups and touches nothing in
  the second store.
- **Several servers can share a second store.** Each has a place of its own there, `servers/<its host>-<a number>/`, and
  writes and removes nothing outside of it. `auloractl backup list` marks those of others, and `backup fetch` takes
  them by the name that it prints. Names are only times, so two servers can have the same one. A fetched backup never
  takes the place of another one here: set `BACKUP_PATH` to an empty folder first. The place belongs to the workspace and the public address. So a copy that goes
  live at another address doesn't touch the backups of the real server. After a change of the address, the old place
  stays until you delete it. The first previews wrote `runs/` and `objects/` at the top of the store. Those can still
  be fetched, and each server removes its own there in their time. The first backup after such a preview sends every
  file once more.
- **If the database is gone and one from before a restore is still there,** the server doesn't start with an
  empty one. `auloractl restore --undo` brings it back.

## What stays of somebody who was banned

Whoever deletes their account takes their name, address and ways to sign in with them. **If they are banned at
that moment, the ban keeps a digest** of the address and of each account at a provider that they signed in with
(table `ban_marks`). Without it they could register again right away, and the ban would mean nothing. Somebody who
is banned and only disconnects a provider leaves the digest of that one.

- **What:** HMAC-SHA256 under a secret of this server, which is sealed with the root key. A copy of the database
  shows no address and can't confirm a guess. Whoever has the database and the root key can check whether a
  certain address is in there, so it still counts as personal data. The reason that a moderator wrote stays in the
  list of bans too, so it shouldn't name anybody.
- **Why:** only to refuse whoever proves that same address or account again. They read what everybody reads who is
  banned. Whoever only types the address learns nothing.
- **Until when:** as long as the ban. When somebody lifts it, the digests go at once, and when it ends by itself,
  within an hour. A ban for good keeps them for good, so lift the ones that you no longer need: the list of
  bans shows "A deleted account". Nothing is kept of anybody who wasn't banned.
- **Backups** hold them like everything else, and a restored server has the bans of that day. Changing the root key
  carries them over. If the root key is lost, nobody can make an account or connect a provider while such a ban is
  in force, because the server can't tell who it is about. Lifting those bans helps.

## One server process, or several

The Compose files run one `server`, and one is enough for what has been measured. Whoever runs several on one database,
with a load balancer of their own in front, has to know what is counted where:

| What | Where it is counted | With several |
| --- | --- | --- |
| Tries to sign in, guesses of codes, how fast somebody sends messages, uploads or rings | In the database | The same as with one |
| What one account may use at once: 6 database connections, 64 open connections, 5,000 subscriptions, and 1,000 changes with 30 more each second. All guests together have 6 database connections too | In each process | As many times as there are processes. With three, one account can use 18 database connections |
| Wakes for somebody whose connection died without a word, for two minutes | In each process, in memory | Works only if the process that delivered the notice also has the connection. With one it always does |
| Workers for background jobs: 22 | In each process | As many times. No job runs twice |
| Database connections: 32, of which two always listen for news, and one more at times for the health check | In each process | As many times. Postgres has to allow the sum, and some more for backups and `auloractl`. The bundled one allows 100, which is enough for two |

So a limit gets looser with each process and never stricter. If one account must not use more than now, give the load
balancer a rule that always sends the same person to the same process.

## When something is wrong

`auloractl check` looks at this machine, the settings and the public address, names services that still run
with older settings, and runs `aulora doctor`
in the server: database, roles, keys, jobs, storage, mail, push relay, LiveKit, relay and backups. Each
line says what to do. `docker compose exec server /aulora help` lists the rest, such as `jobs`,
`setup-token`, `recover-factor`, `rotate-key` and `keys`.

**Mail.** `auloractl install` ends with a real letter, and so does `auloractl test-mail <address>`. `doctor`,
and the owners' overview once a day and after each change, sign in at the relay and name the sender, and
send nothing. They also say if real letters fail. Only a letter shows whether it arrives.

## Coolify

[compose.coolify.yaml](compose.coolify.yaml) says at its top what to set. Coolify makes the passwords.
With `AULORA_COOLIFY_URL`, `AULORA_COOLIFY_API_TOKEN` and `AULORA_COOLIFY_APPLICATION_UUID`, owners can
update from the app: it makes a backup, then sets the commit and image digests of the signed release and
deploys. Coolify doesn't stop the server before the backup. It has no trial either: a new version
starts its work and lets people in at once, and nothing brings the old one back by itself.

**`auloractl` can't look after a server on Coolify.** Its commands run on the machine that has the containers, as
`root`, in the folder where Coolify keeps the application. This finds it:

```sh
docker ps -a --filter label=com.docker.compose.service=server \
  --format '{{.Label "com.docker.compose.project"}}  {{.Image}}'
```

Take the first word of the line with `aulora-server`, and put it in here:

```sh
export COMPOSE_PROJECT_NAME=<that word>
find / -path "*/$COMPOSE_PROJECT_NAME/docker-compose.yaml" -not -path "/proc/*" 2>/dev/null
cd <the folder that it prints, without the name of the file>
docker compose run --rm operator backup list
```

**The last command has to list your backups.** If it doesn't, or if nothing was found, this is the wrong folder: stop here
and change nothing. Don't use the label for the folder that the containers have, because with Coolify it leads into a
container that is gone. In 4.7.13 the folder is `/data/coolify/applications/<that word>`.

```sh
docker compose exec server /aulora doctor              # what is wrong, and help lists the rest
docker compose exec server /aulora setup-token         # for the first owner, if SETUP_TOKEN isn't set
docker compose run --rm operator restore <name>        # a trial, as above
```

Coolify's own terminal doesn't open in `server`, because that image has no shell.

**To restore a backup for real,** stop the server first, so that nobody writes meanwhile:

```sh
docker compose stop server backup
docker compose run --rm operator restore <name> --replace
docker compose start server backup
docker compose exec server /aulora go-live             # once you have looked at it
docker compose restart server
```

**To go back after an update** that changed the database, restore with the older version, **and deploy only then:**

1. `docker compose stop server backup`
2. Restore the backup from before the update. The image is the `tools` one that the older release names:

   ```sh
   AULORA_TOOLS_IMAGE=<older image> docker compose run --rm operator restore <name> --replace
   ```
3. In Coolify, set the older `AULORA_VERSION`, its five images and its commit, and deploy.
4. `go-live` and `restart` as above.

Everything that people wrote since that backup is lost. If you deploy the older version first, `setup` says that the
database is newer and nothing starts. That does no harm: go on with step 1. If the update didn't change the database, step 3
alone is enough. If the app made the update, retention doesn't remove the backup from before it until the next update
from the app has succeeded. Before an update by hand, make one, and remember its name.

## Changing the root key

1. Put the old key into `AULORA_RETIRED_KEYS`, for example `{"1":{"AULORA_ENCRYPTION_KEY":"<old key>"}}`.
   Then set the new one in `AULORA_ENCRYPTION_KEY`, and `AULORA_ENCRYPTION_KEY_VERSION` to a number that
   was never used. `auloractl vault setup` does all of this for Vault.
2. `docker compose up -d`, on every machine that runs a server. Nothing changes yet.
3. `docker compose exec server /aulora rotate-key`. New data has the new key within a minute.

From then on the server seals everything again in the background, while people work: every sealed column
and every uploaded file. Owners see the progress in the overview, and `auloractl key status` prints it. A
restart or another server goes on where it stopped. Two things take time:

- **A month** for the receipts of commands, which name the key that made them.
- **Uploaded files** are stored again, and the old objects stay for seven days like deleted ones. The server
  goes on in portions, so that these take at most half of the storage limit. Without a limit it is 5 GiB, or
  half of what is stored if that is more. Expect weeks for a large bucket.

**The old key can go** once the server has looked through the whole database and found nothing of it.
`auloractl key remove 1` then says which backups still need the key. If the public address changed since, it also names
those under the earlier one, which it can't tell from the backups of another server. Then it saves the key to `old-key-1.json`, and takes
it out of `.env`. Before that the server tries whether the key in `.env` is really the one that this version sealed
with. The file has that key in it and no other secret, unless the old key was in a key manager: then it
also has what opens that. If a file with this name is there and has something else in it, nothing is changed. With Coolify, run `aulora remove-key 1` in the server and take it out of the variables by
hand.

> **Every backup from before still needs the old key, and so can a database that a restore has replaced.** Without it
> nobody can open them, and nobody can help. `auloractl key remove` names both. Keep `old-key-1.json` on another machine
> for as long as you keep one of them.

**To go back to one of them,** add the one entry in `old-key-1.json` to the JSON object in `AULORA_RETIRED_KEYS`, and run
`docker compose up -d`. **Don't put the file in the place of the setting:** it has one version only, and the others that
are there are still needed. With keys 2 and 3 there, this is right:

```sh
# before
AULORA_RETIRED_KEYS='{"2":{"AULORA_ENCRYPTION_KEY":"<key 2>"},"3":{"AULORA_ENCRYPTION_KEY":"<key 3>"}}'
# old-key-1.json has {"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"<key 1>"}}
# after
AULORA_RETIRED_KEYS='{"1":{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"<key 1>"},"2":{"AULORA_ENCRYPTION_KEY":"<key 2>"},"3":{"AULORA_ENCRYPTION_KEY":"<key 3>"}}'
```

If the setting has an entry for that version already, and it is another one, stop: one of the two keys is wrong, and only
the right one opens the data. A trial, `auloractl restore <name>`, says whether all keys are there.

If some values can't be opened, the overview says how many, and the old key stays in use.

## The bundled Vault

`auloractl vault setup` makes a root key that only Vault can open, under a new key version, and lets the
server use it. The server has to run, because it says which older keys it still needs. All of them stay readable, and
the old key stays [until nothing needs it](#changing-the-root-key). Move
`vault-unseal.json` to another machine, because whoever has it and `.env` has
the key.

**What a new machine needs, if this one is lost:** `.env`, `vault-unseal.json`, and a backup from the second store. `.env` has the root key only wrapped, and what unwraps it is in Vault's storage alone. So every backup has a copy of
that storage, closed as it is on the disk. The service `vault-copy` makes it, and it is always from after the dump. It
unpacks each new copy once and compares it with the storage, and makes a new one if the copy changed since.
Backups from before `vault setup`, and those of the first previews, don't have it. So run `auloractl backup` after the setup. `auloractl check` warns if the newest backup lacks it. If one from after the setup does, owners also read so in the server settings and get mail.
Such a backup pushes no other out, and the last ones that have the storage stay. That also holds if `COMPOSE_PROFILES`
doesn't name `vault` any more: as long as `VAULT_ADDR` is the bundled one, or the volume `vault-copy` has a copy, a backup
with a key from a Vault counts as one without the storage. `auloractl install` puts `vault` back while a key is in it,
whatever the answers say. Whoever has moved to a Vault elsewhere, and has removed every key that was in the bundled one,
removes the volumes `vault` and `vault-copy`.
`auloractl restore <name> --replace` puts it back first, opens Vault, and only then goes on with the data. It never
touches a Vault that has a key already.

After a restart, Vault stays closed until `auloractl vault unseal`. The server waits for it: it
answers everything with 503, says why at `/health/ready` and in `doctor`, and serves within seconds once
Vault is open. The same goes for any key manager that can't be reached. If it refuses the token or
doesn't know the key, the server ends and says so. If only an older key version is missing, the server
serves what it can, keeps trying, and reads that version's data as soon as the key is there. Backups need
no key and go on.

## Memory and processor

Each service has a limit for memory, which is where one that went wrong stops. It isn't what a service
needs, so together they may be more than the machine has. [SETTINGS.md](SETTINGS.md#memory-and-processor) has
a setting for each.

| Service | Memory | Measured | Why |
| --- | --- | ---: | --- |
| `server` | 2 GB | 1,033 MB | Half is for the processes that read documents, which look at this limit. The rest is 300 MB when nothing happens, twice the size of each file that is being saved, at most four at once, and 51 MB for each of at most four password checks. More of them wait in line. A download takes about 2 MB, however large its file is. Four files of 100 MB with four password checks are 1,300 MB, so 2 GB isn't enough if large documents are read in the same moment. Where that happens, set 4 GB |
| `postgres` | 1 GB | 175 MB | 128 MB of shared buffers, 36 connections with some megabytes each, 256 MB of shared memory. What is left is its cache |
| `minio` | 1 GB | 380 MB | It takes its own share from this limit |
| `livekit` | 1 GB | 36 MB, without a call | It forwards and doesn't encode. Large calls need a processor before they need memory |
| `backup` | 512 MB | not at work | The nightly ones. It copies in pieces of 1 MB, beside one `pg_dump` |
| `operator`, `setup` | 2 GB | 25 MB for a backup | A restore reads files of 100 MB, and the import whole tables. `auloractl backup` runs here too |
| `proxy`, `coturn` | 256 MB | 33 MB for the proxy | They pass everything on as it comes |
| `vault` | 512 MB | | |
| `transcriber` | 2 GB | | Its model takes up to 1.5 GB |
| `push-relay` | 256 MB | | Node, and 64 wakes at once |

**Processors** are shared by weight, and only when there aren't enough: calls first (2048), then people
(1024), storage (512), transcripts (256) and backups (128). A fixed limit would leave processors idle, so
there is none for the server, Postgres, the storage and LiveKit. The small services get one processor, because
Docker refuses more than a machine has.

**What was measured** is the most that each service needed in CI on 28 December 2026: 50 first visits, 40
sign-ins, four uploads and four saves of 90 MB, sixteen downloads of 90 MB, twelve small documents, and a backup.
The server needed the most during the saves. Large documents, calls, a restore, the import and transcripts weren't
part of it, so what the table says of those is calculated. It is what the kernel can't give back by itself. The
bundled storage also had 623 MB of files in memory, which it may lose at any time.

`test/limits.sh` does this again when [the workflow](../../.github/workflows/rust-deploy.yml) is started by hand.
Its table also names the step in which each service needed the most.

`aulora doctor` and the owners' overview say when the server came close to its limit, lost a process to it, or
waited for a processor. `auloractl check` says the same of every other service, and names those that ended and
were started again. The kernel counts from the start of a container.

## Publishing a release

[Releasing 2.0](../../docs/rust-redesign/releasing-2.md) explains the workflow. Whoever builds images of
their own signs a manifest with a key of their own, and gives servers its public half in
`AULORA_RELEASE_PUBLIC_KEY`:

```sh
auloractl release new-key
docker build -f rust/deploy/Dockerfile --target server --build-arg AULORA_VERSION=2.0.0 rust
AULORA_RELEASE_PRIVATE_KEY=… auloractl release sign aulora-server.json
```

`aulora-server.json` has `format`, `version`, `commit`, `publishedAt`, `notes` and `images` with the
digests of `server`, `tools` and `proxy`. A release also fills in `@VERSION@` and `@DIGESTS@` in
[install.sh](install.sh) and [install.ps1](install.ps1). Unfilled copies refuse to download anything.

## For features

- **A feature that stores files** creates a view `stored_objects_<feature>` with `key text`,
  `sha256 bytea` of the stored bytes and `bytes bigint`. Backups and restores find it by its name.
- **Whoever deletes stored files** waits at least as long as backups are kept and holds the advisory
  lock `hashtextextended('aulora.backup', 0)` meanwhile. Never write a key twice.
- **Everything that leaves the server** goes through `state.outbound()` or the mail module, or checks
  `state.held()`.
- **A new address** needs a place in [site.conf](proxy/site.conf) unless it begins with `/v2/` or `/api/`.
  Otherwise visitors get the client's page there. A test compares it with every route of the server.
- **The web client** is built by the Dockerfile with `rust/web/build.sh aulora-web web parts`, as in
  `rust-web.yml`: change the tools in both. It is in `/srv/aulora` of the proxy's image, with a copy of each
  asset in Brotli and one in gzip, and its licences are at `/licences.html` and in `/licenses/web-client.txt`. A client that isn't
  whole, isn't cut into parts or is over its budget stops the build. `/call/guest` always shows `guest.html`,
  with a stricter policy, no referrer and no copy in any cache. If `headers.json` of the bundle changes, change
  `page.conf`, `files.conf` or `site.conf` too: `test/web.py` compares them, also after a change of the bundler
  alone.
- **After an update**, files with a digest in their name are other files. An open tab has its own ones from the
  service worker until somebody switches to the new version. A first visit or a private window has no worker, so
  the proxy keeps the files of the three versions before in the volume `web`. It holds nothing else, needs no
  backup and can be lost. A tab that is older still gets a 404 that nothing remembers, and the client then
  offers to reload the page.
- **A new setting** goes into [settings.rs](../crates/operator/src/settings.rs), the Compose files and
  SETTINGS.md. Tests compare them with the server's source.

## Tests

[rust-deploy.yml](../../.github/workflows/rust-deploy.yml) builds two versions of the images once and
signs them with a key that ends with that job. Then six jobs run `test/` on the real stack, each
with an installation of its own: install, the guard of second factors, update, a broken version, an
interruption, rollback and the systemd service; backup, damage, restore and the bundled Vault; several changes of the
root key, a move to Vault and a machine that is lost; a database and a storage somewhere else; an owner with
an awkward password, a rehearsed move from 1.x, TLS, the old addresses, calls, the transcriber and the
push relay; the web client in Chromium, with a guest's link and an update while a page is open. The second
version has a client with next to nothing in it, so that all files of the first are gone from it.
