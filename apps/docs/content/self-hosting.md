# Self-hosting

One Aulora server runs one workspace. The whole stack is a Docker Compose
project under `infra/docker`: Postgres, the self-hosted Convex backend and
dashboard, MinIO object storage, the web SPA, and a one-shot `setup` container
that provisions everything on first run.

There is deliberately no TLS terminator in the stack. Put it behind your own
edge proxy (Coolify, Traefik, Caddy, nginx or a cloud load balancer). For a
guided deploy on [Coolify](https://coolify.io) see
[Deploy on Coolify](coolify.md), which uses the ready-made
`infra/docker/docker-compose.coolify.yml`.

## The installer

Installs and upgrades follow [GitHub Releases](https://github.com/chark1es/Aulora/releases).
Every release publishes the Aulora images (`aulora-web`, `aulora-setup`,
`aulora-smtp-gateway`, `aulora-bot-runner`, `aulora-transcriber`,
`aulora-backup` and `aulora-push-relay`, for amd64 and arm64) to
`ghcr.io/chark1es`, tagged with the version (`1.9.1`, `1.9`, `1`, `latest`).
Run the installer from a checkout of a release tag. On any other ref with a
clean tree it checks out the newest release first, then pulls that release's
images. `main` tracks development and is not an install target; pass
`--allow-any-branch` to install it as is, which builds the images locally. To
pin a version, clone it directly with `git clone --branch vX.Y.Z`.

```sh
git clone https://github.com/chark1es/Aulora.git
cd Aulora
./install.sh            # macOS / Linux
pwsh ./install.ps1      # Windows
```

Useful flags and environment variables:

| Flag | Environment | Meaning |
| --- | --- | --- |
| `--name` / `-Name` | `AULORA_WORKSPACE_NAME` | workspace name |
| `--email` / `-Email` | `AULORA_OWNER_EMAIL` | the first owner's email; the installer asks for it otherwise |
| `--password` / `-Password` | `AULORA_OWNER_PASSWORD` | the first owner's password (16+ chars); the installer asks for it otherwise |
| `--port` / `-Port` | `AULORA_WEB_PORT` | host web port (default 8080) |
| `--site-url` / `-SiteUrl` | `AULORA_SITE_URL` | public origin for a real domain |
| `--backups` / `-Backups` | — | also start the nightly backup runner |
| `--no-start` / `-NoStart` | — | write `.env` and stop before `docker compose` |
| `--dry-run` / `-DryRun` | — | print the plan without changing anything |
| `--allow-any-branch` / `-AllowAnyBranch` | `AULORA_ALLOW_ANY_BRANCH` | install this checkout as is instead of the newest release; images are built locally |

The installer is idempotent: re-running it reuses the existing `.env` and is a
no-op for data. It keeps the owner, so an email or password given then is not used.

The installer writes the owner's password into `infra/docker/.env`, which only the
server's own user can read. Once you can sign in, you may delete the
`OWNER_PASSWORD` line.

**Installers up to 1.9.1 asked for an owner, but never passed it on.** If you can't
sign in on such a server with the email and password you gave, it has no owner yet.
Open the app, choose **Set up your instance** and enter the setup token:

```sh
cd infra/docker
docker compose logs setup | grep "setup token"
```

If the token has expired or is gone from the log, print a new one with
`docker compose run --rm -e SETUP_TOKEN_ROTATE=true setup`.

In a hand-written `.env`, put a value with spaces, `#`, `$`, quotes or backslashes in
double quotes, and write `\\` for a backslash, `\"` for a quote and `$$` for a dollar sign.

## Manual first run

```sh
cd infra/docker
cp .env.example .env      # edit INSTANCE_NAME, WORKSPACE_NAME and origins
docker compose pull       # a release checkout; on `main` use AULORA_IMAGE_TAG=local ... up -d --build
docker compose up -d --no-build
# Hands these three the secrets that setup has just written to .env.
docker compose up -d --no-deps --force-recreate smtp-gateway bot-runner transcriber
docker compose logs setup
```

Without the third command the mail gateway has no token and refuses every mail.

`setup` mints the admin key with the Convex backend's own `generate_key`,
generates the missing secrets (`INSTANCE_SECRET`, `BETTER_AUTH_SECRET`, VAPID
keys, the default local master key `AULORA_ENCRYPTION_KEY`),
deploys `packages/convex`, prints a one-time setup token, and writes
`/.well-known/aulora.json`. It is safe to re-run.

Open the web or desktop app and choose **Set up your instance**. Enter the setup
token from the logs and create the owner account (name, email, password). The
token is stored server-side only as a hash, expires after 24 hours, and is
cleared once claimed. Re-running setup reuses a live token; it only replaces it
when `SETUP_TOKEN_ROTATE=true` is set, so a routine redeploy never invalidates a
token you already printed. Before an owner exists, public account creation is
denied so nobody can pre-register the operator's address; the setup screen uses
its own claim path. Claim attempts are limited per attempted token (eight per
15 minutes) plus a high global ceiling, because the bundled proxy presents one
peer address for every caller; wrong guesses at one token cannot lock out an
operator holding another.

The older environment-seeded path still works for automation: set both
`OWNER_EMAIL` and `OWNER_PASSWORD` in `.env` before the first run. A
`SETUP_TOKEN` override is also supported for deployments that cannot read the
setup logs. Existing instances that already have an owner never see the setup
screen.

## Local URL map

| Service | URL | Notes |
| --- | --- | --- |
| Web app | http://localhost:8080 | sign in here |
| Convex API / WebSocket | http://localhost:3210 | `CONVEX_CLOUD_ORIGIN` |
| Convex HTTP actions | http://localhost:3211 | `/api/auth`, `/setup/initialize` |
| Convex dashboard | http://localhost:6791 | paste the admin key; keep private |
| MinIO console | http://localhost:9001 | `MINIO_ROOT_USER` / password |
| Postgres | localhost:5432 | `POSTGRES_USER` / password |

## Auth is same-origin on purpose

The browser must see Better Auth as first-party, so `<SITE_URL>/api/auth/*` is
proxied to the Convex HTTP-actions port. Locally the web nginx container does
it; in production either keep that route or move it to your edge proxy. The
Convex backend must be able to resolve and fetch
`<CONVEX_SITE_ORIGIN>/api/auth/convex/jwks`, because it is the token issuer.

## Environment overrides from the admin panel

The workspace owner can override a curated set of variables from **Instance
admin → Environment** instead of editing `.env`, including the OAuth/OIDC
providers and a custom OIDC provider. Overrides live in the workspace database,
sealed with the server encryption key, and win over the deployment environment.
Deployment values are never shown, and secrets saved in the panel are
write-only: the panel reports only source, set/not-set and last-updated time.
Anyone with owner access can change them, and a database restore carries them
with it, so keep credentials that should never change in `.env`. Bootstrap
settings such as `BETTER_AUTH_SECRET`, the encryption keys and `SITE_URL` are
read-only.

The shipped `infra/docker/.env.example` therefore contains only the bootstrap
values. OAuth/OIDC credentials, local-auth switches and client-side ICE/TURN
settings are absent or commented; the panel is the default way to configure
them, and a first-run prompt appears until an OAuth or OIDC provider is set up.
An environment value is still fully supported as the fallback, and the
[environment variables reference](environment-variables.md) marks every variable
bootstrap, deploy-time or overridable.

Overrides take effect on the next request, with no restart. The switch is read
from the deployment environment, so set `AULORA_ALLOW_UI_ENV_OVERRIDES=false` in
`.env` and re-run `docker compose run --rm setup` to disable the section and
fall back to `.env` alone. The
[environment variables reference](environment-variables.md) lists every variable
the stack reads: what it does, its type, whether it is a secret, and whether the
owner can override it.

## Disabling email & password sign-in

An instance can require SSO and refuse local email/password sign-in. Set the
gate either at deploy time or at runtime:

- **Deployment:** set `AUTH_LOCAL_ENABLED=false` in `.env` and re-run
  `docker compose run --rm setup` (or save it under **Instance admin →
  Environment**, which takes effect on the next request).
- **Runtime:** open **Instance admin → Auth providers** and switch off
  **Email & password sign-in**. This is stored with the instance settings, wins
  over the environment variable, and needs no redeploy.

When it is off, the server refuses Better Auth's email/password **sign-in and
sign-up** endpoints, not just the UI: the form is hidden on the web and mobile
clients and only the configured provider buttons are shown. Existing sessions
and already-created password accounts are unaffected — they simply cannot start
a new password sign-in until the gate is turned back on (for example to help a
user recover access).

**Lock-out protection.** Turning local sign-in off is refused while no other
sign-in method — GitHub, Google, Microsoft, Apple or OIDC — is both configured
and enabled. The admin panel shows an error instead of saving, and at config-read
time the server falls back to enabled rather than advertise a sign-in method
nobody could use. Configure and enable an SSO provider first. First-run owner
creation is never blocked by this gate: the setup container can always create
the operator credential.

## Same account across sign-in methods

If someone creates an account with email/password and later signs in with
Google, GitHub, Microsoft or Apple using the same address, the OAuth identity is
linked to the existing account instead of failing with `account not linked`.
Local addresses are never verified, so the link only happens when the provider
asserts that the address is verified, and sessions created before the link are
revoked. That way an address someone registered first, without owning it, cannot
keep access after the real owner signs in.

The generic OIDC provider is not trusted by default because many IdPs omit or
misreport `email_verified`. An OIDC sign-in therefore creates a separate account
unless you set `OIDC_TRUST_EMAIL=true` in the deployment environment (`.env`
plus `docker compose run --rm setup`, or the Coolify environment). Enable it
only when the IdP verifies addresses and you control who it issues them to.

## Encryption

Encryption is on by default and runs **server-side**: content and files are
sealed with AES-256-GCM envelope encryption. Setup saves the master key (the KEK) in `.env` and configures it
in the backend deployment environment. The default is the `local` provider: `setup`
generates a base64 32-byte `AULORA_ENCRYPTION_KEY` and persists it to `.env`, so
the default stack needs no extra services.

The KEK is the root of data confidentiality: back up `AULORA_ENCRYPTION_KEY`
separately from the database and never commit it. Encrypted content stays ciphertext in the database and exports. Account and other metadata may remain readable; losing the KEK makes that data
unreadable. `INSTANCE_SECRET` is only a legacy fallback the `local` provider uses
when `AULORA_ENCRYPTION_KEY` is unset.

### Optional / advanced: external key manager (EKM)

To delegate custody of the KEK, set `AULORA_EKM_PROVIDER` to `vault`,
`aws-kms`, `gcp-kms` or `http` and supply the matching settings (see
`.env.example`). The provider interface accepts them without code changes; the
default `docker compose up` starts none of this. For the optional bundled Vault,
start the `ekm` profile:

```sh
docker compose --profile ekm up -d
docker compose logs -f vault-init
```

It is dev mode and in-memory, so for production use a persistent Vault.

## Upgrade and teardown

From a git clone, the host updater fast-forwards to the published release tag
and redeploys. It refuses a dirty tree and does not touch `.env` or volumes.

```sh
cd infra/docker
./update.sh --check          # exit 10 when a release is newer
./update.sh --apply          # fast-forward and redeploy
./update.sh --watch          # enable download/restart controls in settings
./update.sh --download       # prepare a release without downtime
./update.sh --restart        # install the prepared release
```

The workspace owner can see the running version and check releases in
**Workspace settings → Instance**. Workspace update status and its settings dot
are visible only to the owner. Desktop app updates live in **Your settings →
Updates** and mark the user settings icon separately. While `--watch` runs
on the host, **Download update** prepares images in a separate checkout and
**Restart to update** installs them. Restart briefly interrupts the workspace;
messages, volumes, and `.env` are kept. A dot on settings indicates an available
update. Keep the watcher running under your host's service manager, with Bun and
the checkout dependencies installed.

Set `AULORA_AUTO_UPDATE=true` to prepare releases automatically. The watcher still
waits for the owner to restart. Restart the watcher and re-run `setup` after
changing update settings. Without the watcher, version information and release
checks remain available; use host or hosting-provider controls to install.

The update path deploys backend functions before recreating the web container,
so a failed backend step leaves the previous frontend serving. `deploy.sh` also
pins the previous web image; restore it after a bad frontend deploy with:

```sh
cd infra/docker
./deploy.sh --rollback
```

Rollback is web-only. It does not reverse a function, schema, engine, or
migration change; restore a compatible backup when the backend change is
irreversible.

A checkout that is not a git clone, such as a downloaded release archive, updates
by replacing it with the newer release's source and pulling that release's
images, then restarting. Coolify instead redeploys a newer release tag; see
[Deploy on Coolify](coolify.md#upgrade).

```sh
cd infra/docker
docker compose pull
docker compose up -d --no-build
docker compose run --rm setup
```

Compose reads the image tag from `AULORA_IMAGE_TAG`, which defaults to the
release in the checkout. Set `AULORA_IMAGE_REGISTRY` to pull from a mirror.

`docker compose down` stops the stack but keeps the named volumes
(`pgdata`, `convex-data`, `minio-data`, `web-well-known`, `backup-data`).
`docker compose down -v` wipes them, irreversibly.

Keep `infra/docker/.env` safe: it holds `INSTANCE_SECRET`, the default
`AULORA_ENCRYPTION_KEY` and any external EKM settings, and the KEK it holds is
what makes the existing data readable. Losing the KEK makes the data unreadable.

## Public deployment checklist

Before exposing a server, replace `POSTGRES_PASSWORD` and the matching password in `POSTGRES_URL`, and replace `MINIO_ROOT_PASSWORD`. Configure DNS and valid HTTPS, reachable `SITE_URL`, `CONVEX_URL`, `CONVEX_CLOUD_ORIGIN`, and `CONVEX_SITE_ORIGIN`. Keep the auth route on the web origin and allow WebSocket upgrades. The origin settings are explained in the [proxy guide](https://github.com/chark1es/Aulora/blob/main/infra/docker/proxy/README.md).

The standard Compose file publishes database and administration ports for local use. Bind them to localhost or remove their published ports before public deployment. Keep the Convex dashboard, Postgres, and MinIO administration private. Coolify's file keeps services internal by default.

Start with a small test team and measure CPU, memory, storage, and upload growth on your host. There is no published capacity guarantee. Container builds need more resources than an idle server. Configure a TURN server if calls must work across restrictive networks.

## TURN relay (optional)

Calls connect peer to peer, which fails when both sides sit behind symmetric NAT or a firewall that blocks outbound media. A TURN server relays those calls. The stack ships coturn as an optional profile; it is off by default and a deployment without it behaves exactly as before, using public STUN. On Coolify the relay always runs; see [Coolify → TURN relay](coolify.md#turn-relay).

1. Generate a shared secret with `openssl rand -hex 32` and set `TURN_SECRET` in `infra/docker/.env`.
2. Set `TURN_URLS` to the addresses clients can reach, for example `turn:chat.example.com:3478?transport=udp,turn:chat.example.com:3478?transport=tcp`. Add a `turns:` URL when TLS is configured.
3. Open `3478/udp`, `3478/tcp`, `5349/tcp` and the relay range `49160-49200/udp` on the host. Widen the range in `docker-compose.yml` if many calls run at once.
4. Start the relay with `docker compose --profile turn up -d`, then re-run `docker compose run --rm setup` so Convex receives `TURN_SECRET`, `TURN_URLS` and `TURN_TTL_SECONDS`.
5. Behind 1:1 NAT, set `TURN_EXTERNAL_IP` to the public address so the relay advertises it. For TURN over TLS, place `cert.pem` and `key.pem` in `infra/docker/coturn/certs`.

The backend never stores a user password. `turn.credentials` mints a member-only, time-limited username (`<expiry>:<user id>`) and its HMAC-SHA1 credential from `TURN_SECRET`; clients refresh it before it expires and merge it with any `AULORA_ICE_SERVERS` override. Credentials are valid for `TURN_TTL_SECONDS` (default one hour), so a leaked credential stops working on its own. Keep `TURN_REALM` identical to the realm coturn serves (default `aulora`).

## Screen streaming server (optional)

Calls are peer to peer, which suits small calls. To stream a desktop or application to many people, enable the optional LiveKit streaming server: open `7881/tcp` and `7882/udp` on the host and run `docker compose --profile streaming up -d`. It creates its own keys and is served from your existing web address, so there is nothing to configure. Under Coolify it is already running and only needs those two ports opened. Screen and window shares always use it when it is available. Calls with more than four participants also send microphone and camera through it, but only when every participant supports that path; a phone or an older client keeps the whole call peer to peer, and a member who cannot connect to the server stays on the mesh. LiveKit is Apache-2.0 software run as a separate container. Details are in [infra/docker/README.md](https://github.com/chark1es/Aulora/blob/main/infra/docker/README.md#screen-streaming-optional) and [apps/web/src/lib/voice/README.md](https://github.com/chark1es/Aulora/blob/main/apps/web/src/lib/voice/README.md).

Set signup/invitation policy, verify backups and a restore, and check the server from another network before inviting users. See [updates](updates.md), [backups](backups.md), and [troubleshooting](troubleshooting.md). Business use requires a [paid commercial agreement](licensing.md).
