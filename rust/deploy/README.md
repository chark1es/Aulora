# Deploying a 2.0 server

`auloractl` installs, updates and looks after a server on one machine with Docker. It writes
`compose.yaml` and a private `.env`, and everything runs from those two files. There is no cloud
account, no Redis and no Convex.

```sh
sh install.sh                       # Linux and macOS. On Windows: pwsh ./install.ps1
auloractl install --yes --answers my.env   # without questions
auloractl install --dry-run         # what it would do
```

It asks for the public address, the first owner's address and a mail relay. It makes up every
password and key. It ends with a test mail, and until a relay has accepted one nobody but the owner
can join (exit code 3). Run it again to repair an installation or finish the setup: it keeps the
settings that are there. [SETTINGS.md](SETTINGS.md) lists every setting.

**Copy `AULORA_ENCRYPTION_KEY` from `.env` to another machine.** No backup can be read without it, and
backups don't contain it.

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

Images are pinned by digest. A signed release names those of our own.

**Database roles.** `aulora_owner` owns the tables and only `setup` and one-off commands use it.
`aulora_server` serves and can't change tables, triggers or the grants that protect second factors.
`aulora_backup` reads everything and writes only the history of backups. The server refuses to start
if it owns its tables, or if the database has other migrations than its own.

## TLS and addresses

- **The bundled proxy has the certificate:** `--cert chain.pem --key key.pem`. After a renewal, run
  `auloractl reload-certificate` with the same options, for example as certbot's deploy hook. The proxy
  and the relay take it over without ending a call. The key stays readable for you alone: each of the
  two gets a copy that only its own account can read, in a volume that only root can enter.
- **Another proxy has it** (Caddy, Traefik, a tunnel): send it to `127.0.0.1:8080` with WebSockets, and
  put its address into `AULORA_OUTER_PROXIES` as the bundled proxy sees it. That is usually the first
  address of the `front` network, `172.31.238.1`. Without it everyone shares one rate limit.
- **Coming from 1.x:** put the host names of the old Convex addresses into `AULORA_LEGACY_HOSTS` and the
  one that apps used for the API into `AULORA_LEGACY_ORIGIN`. Keep their DNS and certificates. They only
  tell old apps to update. If the old address had a port, such as `:3210`, publish it for the proxy in
  `compose.override.yaml`.

Calls need 7881/tcp and 7882/udp open, and a relay 3478 for both protocols. With a
certificate of the server's own, the relay also speaks TLS on 5349/tcp, which gets people out of the
strictest networks. Behind another proxy it has no certificate and doesn't offer that.

LiveKit tells the server who came and went at `/v2/calls/livekit`, inside the deployment's own network.
The proxy refuses that path to everyone. With a LiveKit elsewhere, the server therefore notices a crashed
app only when it looks by itself, up to 30 seconds later.

**In a private network** (at home, in an office, over a VPN), LiveKit can't find its address by asking
the Internet. Set `NODE_IP` to this machine's own address there, such as `192.168.1.20`, before
`auloractl install --relay`. The relay refuses every private address, so that nobody can use it to look
around the network. `NODE_IP` is the only exception, and never a range. `TURN_URLS` must name an address
that the apps can reach. `auloractl check` sends
data through the relay to LiveKit and back.

## Moving from Aulora 1

[The guide](../../docs/rust-redesign/import.md) says what to export, which old settings to bring, and
what changes for people. On the new machine:

```sh
auloractl install --no-start --answers my.env      # with the old secrets and sign-in settings
auloractl import /path/to/export --digest <sha256>
auloractl import /path/to/export --verify
auloractl install                                  # starts it. Look at it before you send anyone there
```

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
auloractl resume            # after a power cut in the middle
auloractl rollback
```

1. The release's signature and the images' digests are checked, and the images are fetched.
2. The proxy tells visitors to wait, the server stops, and a backup is made.
3. The new version migrates the database and starts. If it isn't ready within three minutes, the old
   version **and its database** come back by themselves. Nobody could write in between, so nothing is
   lost.
4. Then visitors get in again.

**Migrations only go forward.** `rollback` after an accepted update costs nothing if the version didn't
change the database. If it did, the only way back is the backup from step 2, and what people wrote
since is lost. It says so and needs `--restore-backup`.

`auloractl watch` carries out what owners ask for. It listens on nothing and takes only `check`,
`download` and `install`. `auloractl service install` keeps it running with launchd or systemd.

## Backups

Each backup is a dump of Postgres, then a copy of the whole bucket, then a manifest with the digest of
everything. Files are stored once and shared by all backups. The files are encrypted already, but the
dump holds names, addresses and password hashes, so treat it as private.

```sh
auloractl backup
auloractl restore <name>              # a trial: restores a copy, checks it, removes it
auloractl restore <name> --replace    # the real thing
auloractl go-live
```

- The trial compares every file that the database names with its recorded digest, and checks that each
  key version in use can be opened. Owners see its result. Run one now and then.
- By default all copies are on the disk that also holds the data, and `check` and `doctor` say so. Set
  `BACKUP_S3_ENDPOINT_URL` for a second copy somewhere else.
- A restored server sends **no mail, push, webhook or licence report** until `go-live`. The same is true
  of any copy of the database at another address. Jobs that were waiting stay put (`aulora jobs dead`),
  and everyone signs in again. Its backups stay on its own machine, so that it can't push the real
  server's backups out of the second store.
- The replaced database stays as `aulora_before_…` until
  `docker compose run --rm operator restore forget`.
- **On a new machine:** install with the old `.env`, then `auloractl backup fetch <name>` and restore.

## When something is wrong

`auloractl check` looks at this machine, the settings and the public address, and runs `aulora doctor`
in the server: database, roles, keys, jobs, storage, mail, push relay, LiveKit, relay and backups. Each
line says what to do. `docker compose exec server /aulora help` lists the rest, such as `jobs`,
`setup-token`, `recover-factor`, `rotate-key` and `keys`.

## Coolify

[compose.coolify.yaml](compose.coolify.yaml) says at its top what to set. Coolify makes the passwords.
With `AULORA_COOLIFY_URL`, `AULORA_COOLIFY_API_TOKEN` and `AULORA_COOLIFY_APPLICATION_UUID`, owners can
update from the app: it makes a backup, then sets the commit and image digests of the signed release and
deploys. Coolify itself doesn't stop the server before the backup or go back by itself.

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
`auloractl key remove 1` then says which backups still need the key, saves it to `old-key-1.json`, and takes
it out of `.env`. With Coolify, run `aulora remove-key 1` in the server and take it out of the variables by
hand.

> **Every backup from before still needs the old key.** Without it nobody can open them, and nobody can help.
> Keep `old-key-1.json` on another machine for as long as you keep one of those backups. To restore one, put
> the file's content into `AULORA_RETIRED_KEYS` first.

If some values can't be opened, the overview says how many, and the old key stays in use.

## The bundled Vault

`auloractl vault setup` makes a root key that only Vault can open, under a new key version. The old key
stays [until nothing needs it](#changing-the-root-key). Move `vault-unseal.json` to another machine, because whoever has it and `.env` has
the key. After a restart, Vault stays closed until `auloractl vault unseal`. The server waits for it: it
answers everything with 503, says why at `/health/ready` and in `doctor`, and serves within seconds once
Vault is open. The same goes for any key manager that can't be reached. If it refuses the token or
doesn't know the key, the server ends and says so. If only an older key version is missing, the server
serves what it can, keeps trying, and reads that version's data as soon as the key is there. Backups need
no key and go on.

## Publishing a release

```sh
auloractl release new-key                       # once. The public half goes into the build
docker build -f rust/deploy/Dockerfile --target server \
  --build-arg AULORA_VERSION=2.0.0 --build-arg AULORA_RELEASE_KEYS=<public key> rust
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
- **A new setting** goes into [settings.rs](../crates/operator/src/settings.rs), the Compose files and
  SETTINGS.md. Tests compare them with the server's source.

## Tests

[rust-deploy.yml](../../.github/workflows/rust-deploy.yml) builds two versions of the images once and
signs them with a key that ends with that job. Then three jobs run `test/` on the real stack, each
with an installation of its own: install, the guard of second factors, update, a broken version, an
interruption, rollback and the systemd service; backup, damage, restore and the bundled Vault; TLS, the old addresses and calls.
