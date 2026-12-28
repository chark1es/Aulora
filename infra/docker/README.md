# Self-hosting Aulora

This directory holds the Docker Compose stack that runs one Aulora workspace:
Postgres, the self-hosted Convex backend and dashboard, MinIO object storage,
the web SPA, and a one-shot `setup` container for first-run provisioning.

There is **no TLS terminator here** on purpose. Put the stack behind your own
edge proxy (Coolify, Traefik, Caddy, nginx, a cloud LB) — see `proxy/`.

For [Coolify](https://coolify.io), deploy a release tag (for example `v1.9.1`) using
`docker-compose.coolify.yml` instead of `docker-compose.yml`, and follow [the Coolify guide](../../apps/docs/content/coolify.md). It
publishes no host ports beyond the streaming and TURN media ports, marks the one-shot services for Coolify's health
check, and keeps generated secrets in the `setup-state` named volume so a
redeploy never regenerates the encryption master key.

## First run

Clone Aulora and use a release tag (`git clone https://github.com/chark1es/Aulora.git`, then `git checkout vX.Y.Z`, or clone one directly with `git clone --branch vX.Y.Z`) and run these steps from its `infra/docker` directory. `./install.sh` does the checkout for you. `main` is for development: its images are built locally, tagged `local`.

```powershell
cd infra/docker

# 1. Create your config and edit the CHANGE ME values.
Copy-Item .env.example .env
#    Set at least: INSTANCE_NAME, WORKSPACE_NAME, SITE_URL and (for a public
#    deploy) the CONVEX_*_ORIGIN values. Owner credentials are NOT set here.

# 2. Pull and start the stack. The release's images come from
#    ghcr.io/chark1es (AULORA_IMAGE_TAG defaults to this checkout's version).
#    The one-shot `setup` service starts on its own once the backend is healthy;
#    it is idempotent, so this is safe on every up.
#    On a development checkout build instead:
#    $env:AULORA_IMAGE_TAG = "local"; docker compose up -d --build
docker compose pull
docker compose up -d --no-build

# 3. `up` returns after first-run setup, which wrote new secrets to .env. Hand
#    them to the services that started before that. Until then the mail gateway
#    refuses every mail.
docker compose up -d --no-deps --force-recreate smtp-gateway bot-runner transcriber

#    Then copy the one-time setup token from setup's logs. Re-run step 4 with
#    SETUP_TOKEN_ROTATE=true if you lost it.
docker compose logs --tail=100 setup | grep "setup token"

# 4. Optional: re-run setup explicitly at any time (idempotent). Before the
#    owner exists it reuses a live token; set SETUP_TOKEN_ROTATE=true to
#    replace and print a new one.
docker compose run --rm setup

# 5. Open the web app (or the desktop app pointed at it) and choose
#    "Set up your instance". Enter the token and create the owner account.
#    http://localhost:8080   (host WEB_PORT; default 8080)
```

`setup` mints the admin key, generates the missing secrets, deploys the Convex
functions, prints the one-time setup token, and writes the public
`/.well-known/aulora.json`. It also persists generated secrets
(`INSTANCE_SECRET`, `BETTER_AUTH_SECRET`, VAPID keys, the default encryption key
`AULORA_ENCRYPTION_KEY`) back into `infra/docker/.env`. The owner is created in
the app, not from `.env`; the token is stored server-side only as a hash,
expires after 24 hours, and is cleared once claimed. Existing deployments that
already have an owner never see the setup screen.

### Legacy environment-seeded owners

Automation that cannot use the first-run screen can still seed the owner from
the deployment environment: set both `OWNER_EMAIL` and `OWNER_PASSWORD` (and
optionally `OWNER_NAME`) in `.env` before the first `setup` run, or set a
`SETUP_TOKEN` override and complete the same claim from a script. These paths
remain supported for existing deployments; new installs should leave them
unset.

### Local URL map

| Service           | URL                     | Notes |
| ----------------- | ----------------------- | ----- |
| Web app           | http://localhost:8080   | Sign in here |
| Convex API / WS   | http://localhost:3210   | `CONVEX_CLOUD_ORIGIN` |
| Convex HTTP actions | http://localhost:3211 | `/api/auth`, `/setup/initialize` |
| Convex dashboard  | http://localhost:6791   | Paste the admin key; keep private |
| MinIO console     | http://localhost:9001   | `MINIO_ROOT_USER` / `MINIO_ROOT_PASSWORD` |
| Postgres          | localhost:5432          | `POSTGRES_USER` / `POSTGRES_PASSWORD` |

## Optional addons

Kanban and Notes are optional addons that ship in the web and setup images and use the existing backend and encrypted storage. Rebuild both images when upgrading, run `setup` to deploy the new functions, then recreate `web`. No additional container or GitHub environment secret is needed. Enable them in Workspace settings → Addons; they are off by default, and existing roles need explicit permissions for each addon.

- **Kanban** — boards, cards, work timers, attachments and GitHub links. See [the Kanban guide](../../apps/docs/content/kanban.md).
- **Notes** — Markdown notes with nested folders, tags, search and per-note history. See [the Notes guide](../../apps/docs/content/notes.md).

## Transcription (optional)

The `transcriber` container starts with the stack, without downloading any model.
Run `setup` (or set `TRANSCRIBER_TOKEN`) **before** starting it,
because the same token authenticates model downloads, segment ingest and the
heartbeat. The owner then downloads the allowlisted NVIDIA Parakeet TDT 0.6B v3 model
(`parakeet-tdt-0.6b-v3`, 25 European languages, with punctuation and
capitalization) into the `transcriber-models` volume from Workspace settings →
Addons; no model is baked into the image. The int8 download is about 650 MB and
the loaded model needs roughly 1-1.5 GB of RAM, so keep
`TRANSCRIBER_MEMORY_LIMIT` at 2g or more. Restarting the container reloads the
downloaded model from the volume, and removes the faster-whisper weights left by
earlier releases.

The image runs on CPU only (ONNX Runtime int8); `TRANSCRIBER_THREADS` optionally
caps its threads. The service is
non-root, read-only, and shares only the `transcription` network with Convex and
the web gateway. Trust model: the transcriber sees call audio; the configured
summary endpoint receives transcript text; audio is processed in memory and not
stored. See [the transcription guide](../../apps/docs/content/transcription.md).

The bundled web gateway caps concurrent `/transcribe/ws` connections per
**immediate peer address**. Behind Coolify/Traefik, Caddy, a cloud load balancer
or a NAT gateway that address is the proxy, not the participant, so the cap is
sized to the hard seat ceiling (`MAX_CALL_SEATS`, 64) and kept only as a coarse
backstop. The transcriber itself enforces the real limits: one live stream per
identity (a reconnect replaces the old socket), a bounded number per session,
and a separate cap for unauthenticated sockets. If you front the app with a
proxy that rewrites or hides client addresses, do not lower the connection cap
below the seat ceiling; tune the transcriber's limits instead.

## Why `setup` rather than manual steps

The self-hosted Convex backend image ships `/convex/generate_key`. The admin key
is an authorization token minted from the instance secret; each mint adds a
random nonce, so successive outputs differ but any minted key is valid for that
instance. The `setup` image copies that binary out of the exact backend image
digest we run, mints a key **without `docker exec`**, and uses it to deploy and
configure the deployment. Everything it does is idempotent:

- instance name/secret are resolved from the running backend;
- secrets are generated only when absent (`BETTER_AUTH_SECRET` and a VAPID
  P-256 key pair for Web Push);
- a one-time first-run setup token is generated inside Convex, printed once in
  these logs, and stored only as a SHA-256 hash; it is never written to `.env`;
- the admin key is minted with the backend's own `/convex/generate_key`, so the
  deployment is configured without `docker exec`;
- the deployment env is set with `convex env set` (overwrite-safe; built-in
  names like `CONVEX_SITE_URL` / `CONVEX_CLOUD_URL` are never overridden);
- a second `setup/initialize` is refused by Convex itself (no duplicate owner);
- the well-known document is rewritten each run from `server:publicConfig`.

## Pinned images

Reproducibility matters more than freshness here, so every image is pinned:

| Image | Pin | Why |
| --- | --- | --- |
| `ghcr.io/chark1es/aulora-web`, `-setup`, `-smtp-gateway`, `-bot-runner`, `-transcriber`, `-backup`, `-push-relay` | release tag `${AULORA_IMAGE_TAG}`, default this checkout's version | published for every release (amd64 and arm64); `build:` is kept for local builds |
| `ghcr.io/convex/convex-backend` | **digest** `sha256:b756b066…` | Convex publishes only `latest` + commit tags; the digest corresponds to revision `0cf49cbf` |
| `ghcr.io/convex/convex-dashboard` | **digest** `sha256:4ebaebfd…` | same |
| `postgres` | `postgres:17` | explicit major |
| `nginx` (web runtime) | `nginx:1.30.6-alpine` | explicit patch on the 1.30 stable line |
| `oven/bun` (build + setup) | `oven/bun:1.4.4` | matches `packageManager` |
| `sourcemation/minio` | `RELEASE.2025-10-15T17-29-55Z-20260920` | last AGPL MinIO release (see below) |
| `pgsty/mc` | digest `sha256:cfc831…` | MinIO client used for bucket init |
| `hashicorp/vault` | `1.21.4` | optional EKM for the `ekm` profile (see below) |
| `livekit/livekit-server` | `v1.13.10` | optional screen-streaming server for the `streaming` profile (Apache-2.0; see below) |
| `coturn/coturn` | `4.18.0-r0` | optional TURN relay for the `turn` profile; always on in the Coolify file |

### Pull or build

Every Aulora service in both Compose files names its published image,
`${AULORA_IMAGE_REGISTRY:-ghcr.io/chark1es}/aulora-<service>:${AULORA_IMAGE_TAG:-<version>}`,
and keeps its `build:` section. The default tag is the release in the checkout;
`bun run release:version` keeps it in step and `release:check` verifies it.

`./deploy.sh` (and the staged updater behind `update.sh`) choose the source:

- HEAD is exactly the tag `v<version>`, or `--pull-images`: pull the published
  images and build nothing. A failed pull is repeated twice, after 5 and 15 seconds.
  If it still fails, the script says so and builds locally. Both installers do the same.
- Anything else, or `--build`: build from source and tag the images `local`
  (`AULORA_IMAGE_TAG=local`), so a checkout of `main` never silently runs an
  older published release.

`--rollback` restores the previous web image under the reference it ran with.
A plain `docker compose up -d` outside these scripts resolves the release tag in
your checkout, so on a development checkout run it with `AULORA_IMAGE_TAG=local`.
Self-hosters on a mirror set `AULORA_IMAGE_REGISTRY` in `.env`. The images are
public once the maintainer makes the GHCR packages public; see
[GitHub Actions](../../docs/github-actions.md#container-images).

To bump the Convex digest:

```powershell
docker pull ghcr.io/convex/convex-backend:latest
docker inspect ghcr.io/convex/convex-backend:latest `
  --format '{{index .RepoDigests 0}} {{index .Config.Labels "org.opencontainers.image.revision"}}'
```

## Screen streaming (optional)

Calls are peer to peer, which is the right design for a small call but not for
streaming a desktop or an application to many people: the sharer would upload
one copy per viewer. The `streaming` profile adds a [LiveKit](https://livekit.io)
server (Apache-2.0) that relays only screen and window shares. The microphone,
camera and small calls still go peer to peer, and clients that cannot use the
server (the mobile apps today) keep receiving shares directly. Leave it off and
nothing changes.

Turn it on by adding the profile; there is nothing to configure:

```bash
docker compose --profile streaming up -d
```

A one-shot `livekit-init` creates the API key pair on first start and keeps it in
a Docker volume, `setup` hands it to Convex, and clients are pointed at
`<SITE_URL>/livekit`, which the `web` container proxies to the server. The key
never appears in `.env`. Then open `7881/tcp` and `7882/udp` to the internet (one
rule each; media uses no other ports), and re-run `setup` if you enabled the
profile on a stack that is already running:

```bash
docker compose run --rm setup
```

On Coolify nothing needs adding: `docker-compose.coolify.yml` runs the server
without a profile (Coolify does not start profiled services) and configures it
the same way. Open `7881/tcp` and `7882/udp` in the server's firewall; until you
do, shares still work, sent directly to each viewer.

To use a LiveKit server you run yourself (or LiveKit Cloud) instead, leave the
profile off and set `LIVEKIT_URL`, `LIVEKIT_API_KEY` and `LIVEKIT_API_SECRET` in
`.env`; explicit values always win. To turn streaming off again, drop the profile
and clear the three values on the deployment with `bunx convex env remove`
(clients that cannot reach the server fall back to direct shares meanwhile).

Tokens only grant the screen-share sources, one room per call, and expire after
an hour. Behind NAT, or on a LAN without a public address, set `rtc.node_ip` in
`livekit/livekit.yaml` to an address clients can reach. Budget roughly the stream
bitrate (1 to 3.5 Mbps) times the number of viewers in outbound bandwidth; a
1 Gbps host serves a few hundred viewers.

## Bots

Bots are small TypeScript or Python programs that act like members: they call
the same Convex functions with their own identity and can only do what an admin
granted them. Users with `ManageBots` create them in **Workspace settings →
Bots**. The `bot-runner` container starts with the stack:

```bash
docker compose up -d --build
docker compose logs -f bot-runner
```

With no bots, no `BOT_RUNNER_TOKEN`, or `BOT_RUNNER_ENABLED=false` it idles and
reports itself healthy, so it never crash-loops. To keep bots off, set
`BOT_RUNNER_ENABLED=false` in `.env` and recreate the runner
(`docker compose up -d --no-deps --force-recreate bot-runner`); set it back to
`true` (the default) to turn them on again.

The runner is a supervisor, not a sandbox daemon: it starts one process per
enabled bot inside the `bot-runner` container, writes each bot's files to a
tmpfs under `/work/<botId>`, gives it its own uid/gid and resource limits, and
streams its output back to Convex. Bots reach Convex over the dedicated `bots`
network, which only `convex-backend` also joins, so a bot has no route to
Postgres, MinIO or the web container.

> **Treat `ManageBots` like code execution on the server.** The isolation is
> container-level, not a VM: bots run as separate users in one container, share
> its kernel, and can use the network (that is how they call Convex). A kernel
> or runtime escape is in scope for a malicious bot. Grant `ManageBots` only to
> people you would let run code on the host.

All permissions start off. The runner only ever sees the same API a person
does; a bot's identity (`bot_<id>`) is a real member row, so mentions, threads
and permission checks work unchanged. The `bot-runner` container holds the
shared `BOT_RUNNER_TOKEN`, which is never passed to a bot process.

`install.sh` and `install.ps1` generate `BOT_RUNNER_TOKEN` into `.env` before
the first start, so the runner has it from the beginning. `setup` generates the
ES256 key pair, sets both on the deployment (the public key is read by
`auth.config.ts` at deploy time) and persists anything it generated to `.env`.
If you create `.env` yourself and leave the token blank, `setup` generates it,
but Compose reads `.env` when it creates a container, so the runner started
before `setup` has no token and idles until it is recreated:

```bash
docker compose run --rm setup                     # generates BOT_RUNNER_TOKEN + the JWT keys
docker compose up -d --no-deps --force-recreate bot-runner
```

The installers and `deploy.sh` do that recreate step automatically after
`setup`. Until the runner has the token, bots are dormant and the UI says the
runner is offline.

The runner container gets **only** `BOT_RUNNER_TOKEN` from the environment. It
deliberately has no `env_file` and no host mounts, because every bot shares that
container (as its own user) and could read anything mounted into it.

On Coolify the runner also starts by default. Coolify generates
`SERVICE_PASSWORD_64_BOTRUNNER` once and passes the same value to `setup` and
`bot-runner`, so no manual token is needed. Edit that variable in Coolify to use
your own (48 or more random characters). Set `BOT_RUNNER_ENABLED=false` to keep
bots off.

### Bot environment knobs

| Variable | Default | Purpose |
| --- | --- | --- |
| `BOT_RUNNER_ENABLED` | `true` | `false` keeps the container up but idle, so no bot runs |
| `BOT_RUNNER_MAX_BOTS` | `10` | Concurrent bot processes |
| `BOT_RUNNER_BOT_MEMORY_MB` | `256` | Per-bot memory cap: V8 heap for TypeScript, address space x4 for Python |
| `BOT_RUNNER_TOKEN` | generated | Shared runner secret |
| `BOT_JWT_PRIVATE_JWK_B64` / `BOT_JWT_PUBLIC_JWK_B64` | generated | ES256 key pair, base64url JWK |

The container's `mem_limit` (4g), `cpus` (4) and `pids_limit` (1024) are the
backstop; raise `mem_limit` if you raise `BOT_RUNNER_MAX_BOTS` much above the
default, since each bot's memory counts against it.

## Object storage (MinIO)

MinIO discontinued its community/open-source edition and removed its Docker Hub
images (`minio/minio`) in late 2025; the remaining `aistor` images require a
license. This stack therefore uses the last community build, repackaged by the
Sourcemation project. Acknowledge that supply-chain trade-off before a real
deployment, or **point at any external S3 instead**:

- set `S3_ENDPOINT_URL`, `MINIO_ROOT_USER`/`MINIO_ROOT_PASSWORD` (or `AWS_*`)
  and the five `S3_STORAGE_*_BUCKET` names in `.env`; or
- remove the `S3_*`/`AWS_*` block from the `convex-backend` service to fall back
  to the backend's local volume storage (fine for a single-node install).

MinIO and most S3-compatible stores need **path-style** addressing and do not
implement the AWS SDK's default payload checksums or SSE headers, so the backend
also gets `AWS_S3_FORCE_PATH_STYLE`, `AWS_S3_DISABLE_CHECKSUMS` and
`AWS_S3_DISABLE_SSE` (all default `true`). Set them to `false` only for real AWS
S3.

`minio-init` waits for MinIO and creates the buckets idempotently on every
`up`.

## Upload size limits

Two independent caps apply, and both must allow the size you want:

- **Convex** enforces the authoritative per-upload cap from the admin
  **Storage** setting (`instanceSettings.maxUploadBytes`, 25 MiB by default).
  When no setting has been saved it falls back to the `UPLOAD_MAX_BYTES`
  deployment env var, then to the 25 MiB default. Clients read the effective
  value from `server.publicConfig.uploads.maxBytes`.
- **nginx** (the `web` service) rejects request bodies larger than
  `NGINX_CLIENT_MAX_BODY_SIZE` (default `100m`) before they reach Convex. This
  matters when uploads go through the web origin, i.e. `CONVEX_CLOUD_ORIGIN`
  points at `SITE_URL` rather than the Convex API host directly.

If you raise the admin Storage max above `100m`, also set
`NGINX_CLIENT_MAX_BODY_SIZE` in `.env` to match (nginx size notation, e.g.
`250m`) and redeploy the `web` service.

## Encryption

Aulora encrypts content **server-side**: structured content and files are sealed
with AES-256-GCM envelope encryption, using a per-scope data key (DEK) derived
with HKDF-SHA256 from a single master key, the workspace salt and the record
scope. The scope, record id and key version are bound into the GCM additional
data, so a ciphertext cannot be moved to another record. Envelope headers name
the key version, so rotation does not require rewriting history in one pass.

The default is the **local** provider: the server derives the master key — the
**KEK** — from `AULORA_ENCRYPTION_KEY` (base64, 32 bytes). `setup` generates
that key on the first run and persists it to `.env`, so the default
`docker compose up` needs no extra services.

| Provider | Environment | Notes |
| --- | --- | --- |
| `local` (default) | `AULORA_ENCRYPTION_KEY` (fallback: `INSTANCE_SECRET`) | Key in `.env`, no extra service |

Setup persists the local key in `.env` and configures it in the Convex deployment environment. The server uses it to decrypt content for authorized clients. Protect the host file, backend state, and raw database backups as potentially secret-bearing. Losing the key makes encrypted content unreadable. Back up `AULORA_ENCRYPTION_KEY` separately and never commit it. For an external key manager, preserve the original KEK and credentials needed to recover it.

`INSTANCE_SECRET` is only a legacy fallback the `local` provider uses when
`AULORA_ENCRYPTION_KEY` is unset.

### Optional / advanced: external key manager (EKM)

To delegate custody of the KEK, set `AULORA_EKM_PROVIDER` to a remote provider
and supply its settings. The provider interface accepts them without code
changes, and the default `docker compose up` starts none of this. Remote
providers are **unwrap-only**: `AULORA_KEK_WRAPPED` is the master key encrypted
by that key manager, and the server asks it to unwrap the key on startup/cron.

| Provider | Environment | Notes |
| --- | --- | --- |
| `vault` | `VAULT_ADDR`, `VAULT_TOKEN`, `VAULT_TRANSIT_MOUNT`, `AULORA_KEK_WRAPPED` | Vault Transit unwrap |
| `aws-kms` | `AWS_REGION`, `AWS_KMS_KEY_ID`, `AULORA_KEK_WRAPPED` | AWS KMS unwrap |
| `gcp-kms` | `GCP_KMS_KEY_NAME`, `AULORA_KEK_WRAPPED` | GCP KMS unwrap |
| `http` | `EKM_PROXY_URL`, `EKM_PROXY_TOKEN`, `AULORA_KEK_WRAPPED` | Your own unwrap proxy |

Set `AULORA_EKM_PROVIDER` accordingly; `AULORA_EKM_KEY_ID` names the KEK and
`AULORA_ENCRYPTION_KEY_VERSION` bumps on rotation. See `.env.example` for every
variable and `packages/convex/convex/lib/ekm.ts` for the contract.

#### Bundled Vault (optional)

For a quick Vault-backed setup, start the `ekm` profile (the default
`docker compose up` does not start Vault):

```powershell
docker compose --profile ekm up -d
docker compose logs -f vault-init
```

This starts a HashiCorp Vault in **dev mode** plus a one-shot `vault-init` that
enables the transit secrets engine, creates the KEK, and (when a local key is
present) wraps `AULORA_ENCRYPTION_KEY` into `AULORA_KEK_WRAPPED` in `.env`. Set
`AULORA_EKM_PROVIDER=vault` and re-run `docker compose run --rm setup` to apply
it. Dev mode stores data in memory, so its KEK is lost on restart: use a
persistent Vault for production and back up the KEK separately.

## The auth proxy contract

The browser must see Better Auth as **same-origin** so the session cookie is
first-party. That means `<SITE_URL>/api/auth/*` is proxied to the Convex
HTTP-actions port (`convex-backend:3211`, never `3210`):

- locally, the `web` nginx container does it;
- in production, either the `web` container keeps doing it, or you move the
  route to your edge proxy (both examples are in `proxy/`);
- `CONVEX_SITE_ORIGIN` must be the **public web origin**, and the Convex backend
  must be able to resolve + fetch `<CONVEX_SITE_ORIGIN>/api/auth/convex/jwks`
  (it is the token issuer). Keep client and backend consistent.

Better Auth checks the browser `Origin` against `SITE_URL`, the built-in
`aulora://` scheme and the comma-separated `TRUSTED_ORIGINS`. If you reach the
web app on a LAN or Tailscale IP (e.g. `http://100.64.0.10:8080`), add that
origin to `TRUSTED_ORIGINS` in `.env` and re-run
`docker compose run --rm setup` to push it to the deployment.

## Environment overrides (admin panel)

The workspace owner can override a curated set of environment variables from
**Instance admin → Environment** instead of editing `.env`, including the OAuth
and OIDC credentials and a custom OIDC provider. Overrides live in the workspace
database, sealed with the server encryption key, and take precedence over the
deployment environment. Values supplied by the deployment are never returned to
the client, secret or not, and secrets saved in the panel are write-only.
Bootstrap values (`BETTER_AUTH_SECRET`, the encryption keys, `SITE_URL` and the
other read-only entries) cannot be overridden. Overriding one key of a
credential group (OIDC, or a social provider's id and secret) drops the group's
remaining deployment values, so a deployment secret is never sent to an endpoint
the owner chose.

The catalog lives in `packages/convex/convex/lib/envCatalog*.ts`; the
[bootstrap/deploy-time/overridable classification](../../docs/environment.md)
explains which values stay in `.env` and why. The shipped `.env.example`
contains only bootstrap values, so a fresh install configures OAuth, OIDC and
other overridable integrations in the panel. An environment value is still
supported as the fallback. To fall back to `.env` alone, set
`AULORA_ALLOW_UI_ENV_OVERRIDES=false` in `.env` and re-run
`docker compose run --rm setup`: the Environment tab then reports that overrides
are disabled by the deployment and every override mutation is refused. Overrides
apply on the next request, so a change does not need a restart.

## `/.well-known/aulora.json`

The web container proxies this endpoint to Convex HTTP actions on port 3211.
The backend returns current workspace settings, so discovery works at the main
web URL without a generated file and reflects branding and auth changes immediately.
Discovery through this gateway advertises `SITE_URL` as the Convex URL because
the gateway also proxies the client API and WebSocket. Direct backend discovery
retains the configured `CONVEX_CLOUD_ORIGIN` for deployments with separate hosts.
The response contains only public discovery data: name, versions, Convex URL,
site URL, icon seed, auth providers and the encryption descriptor.

`setup` also writes a static copy into `web-well-known` for deployments that
serve discovery as a file. That copy is gitignored and must not be committed.
Other documents, including `aulora-update.json`, still use the volume.

Compose starts a short root bootstrap to assign the discovery directory, setup
state directory and their existing output files to the image's `aulora` user,
UID/GID 10001. It then drops to that user, removes all capabilities and prevents
privilege escalation before running deployment or initialization. The image
defaults to `aulora` when run directly. The backup runner starts the same way to
take over its volume. After building the setup image, check volume access and
the worker's privileges:

```sh
bash infra/docker/setup/test/volume-permissions.sh aulora-setup:local
```

## Upgrade

```powershell
cd infra/docker
./deploy.sh --pull
```

`deploy.sh` always rebuilds the `web`, `setup`, `smtp-gateway` and `bot-runner`
images before recreating the web container and redeploying the Convex
functions, then recreates the runner so it gets the current token. Do not skip
the rebuild:
`docker compose run --rm setup` reuses whatever `aulora-setup` image already
exists, so a stale image would redeploy an **old API** against a new client.
`setup` self-checks after deploying and fails loudly if any module in
`packages/convex` is missing from the deployment.

The manual equivalent, if you prefer explicit commands:

```powershell
docker compose pull             # new upstream tags/digests
docker compose build web setup  # ALWAYS rebuild local images
docker compose up -d web        # recreate the web container with the new build
docker compose run --rm setup   # re-deploy functions, refresh well-known
```

`setup` re-runs are no-ops for data. Before switching database or storage
providers, migrate with `convex export` / `convex import` (see the Convex
self-hosting docs).

### HTTP caching

The web container sends cache headers that make a redeploy safe without a hard
refresh:

- `/assets/*` (vite content-hashed filenames) — `Cache-Control: max-age=31536000`.
  A new build ships new names, so cached files are never reused.
- `/index.html`, `/push-sw.js`, `/theme-boot.js` — `Cache-Control: no-cache`
  (revalidated with a 304 while unchanged). These unhashed shell files must
  never be served stale, or a service worker or the theme bootstrap would pin
  clients to an old build.
- `/.well-known/*` — `no-cache`, so workspace name, auth providers and the
  Convex URL refresh as soon as `setup` rewrites the document.

## Backup and restore

Follow the [current backup and restore guide](../../apps/docs/content/backups.md). It includes uploaded files, container mounts, and an isolated recovery procedure. Keep off-machine copies and the original encryption key.

## Teardown

```powershell
docker compose down          # stop, KEEP volumes (data + secrets persist)
docker compose down -v       # stop and WIPE volumes (irreversible)
```

Tearing down with `down` (no `-v`) is the safe default: the named volumes
`pgdata`, `convex-data`, `minio-data` and `web-well-known` survive, so a later
`up` resumes exactly where you left off.

## Updates

Desktop settings show the installed app version, check for signed releases, and
provide **Download update**, followed by **Restart to update**.

For the workspace instance, run the watcher on the Docker host from a clean
`release`-branch clone with Bun dependencies installed with
`bun install --frozen-lockfile`:

```sh
./update.sh --watch     # enables owner-only update controls in settings
./update.sh --check     # print the plan; exit 10 when a release is newer
./update.sh --download  # fetch the release and build images without downtime
./update.sh --restart   # install the prepared images and redeploy functions
./update.sh --apply     # immediate host update using deploy.sh
```

The workspace owner can then use **Workspace settings → Instance**. An available
workspace update adds a dot to the workspace settings icon, visible only to the
owner. Desktop app updates live separately in **Your settings → Updates** and
mark only the user settings icon. Downloading builds in an isolated git worktree while the current containers
keep running. Restart briefly interrupts the workspace. Messages, named volumes,
and `.env` are kept. A failed installation keeps the prepared release and the
previous `.deployed-version` stamp so the owner can retry.

The watcher polls owner requests every five seconds and checks the release feed
every six hours by default. `AULORA_AUTO_UPDATE=true` automatically prepares new
releases; installation still waits for **Restart to update**. A one-shot
`update.sh` with that flag retains its immediate-update behavior. Run the watcher
under your host's service manager for persistence, with this checkout as its
working directory and `bun` on PATH. After changing environment settings, restart
the watcher and re-run `setup`.

The watcher uses a locally minted Convex deployment key to call internal functions.
The browser can queue only check, download, or restart operations, and the server
rechecks workspace-owner authority for each request. No shell commands, release
URLs, or deployment keys are accepted from the browser. If the watcher is offline,
settings still show the version and can check releases, with installation disabled.

Coolify should redeploy a newer release tag from Coolify; do not point `update.sh` at
Coolify's source checkout. Its settings show the version and available releases,
with instructions to use the hosting provider's redeploy controls.

## Troubleshooting

- **The app shows "Set up your instance" and asks for a token** — this is the
  normal first run. Copy the token from `docker compose logs setup`. A plain
  re-run reuses a live token; set `SETUP_TOKEN_ROTATE=true` on the re-run to
  replace and print a new one.
- **"Invalid setup token" / "The setup token has expired"** — the token is
  one-time and expires after 24 hours. Re-run setup for a new one.
- **You set `OWNER_EMAIL` without `OWNER_PASSWORD`** — set both or neither.
- **Login redirects but the session does not stick** — the auth path is not
  same-origin. Check that `/api/auth/*` reaches `3211` and that cookies are not
  being stripped by your edge.
- **`/instance_name` unreachable** — the backend is not healthy; check
  `docker compose logs convex-backend` and that `POSTGRES_URL` has no database
  name.
- **Well-known 404** — rebuild `web` and `setup`, then redeploy the Convex
  functions. Verify the exact discovery route reaches HTTP actions on port
  3211. If your edge serves a static document, also verify setup completed.
- **Stuck on "Loading workspace"** — check the discovery document's `convexUrl`.
  That origin must serve the Convex API and WebSocket. If the main web URL works
  but a separate advertised API hostname does not, rebuild `web` and `setup`
  to use gateway discovery, then reconnect the client to replace its saved URL.

## Public release operations

The [public self-hosting guide](../../apps/docs/content/self-hosting.md) covers HTTPS, reachable URLs, and private administration ports. Default passwords are for local trials; replace database and MinIO credentials before a public deployment. The [updates guide](../../apps/docs/content/updates.md) distinguishes rebuilding source, updating from release tags, and Coolify redeploys.

## Deployment verification and historical backfills

`deploy.sh` and the host staged updater compare the existing Convex container's
immutable image ID to the configured engine image. They recreate a changed (or
missing) engine before setup and wait up to 120 seconds for engine health. The
staged download pulls and records the engine image alongside its built images,
so restart rejects substituted images. Matching engines are left in place.
After setup and frontend recreation, both paths wait up to 120 seconds for web
and engine health before writing `.deployed-version`. A failed staged restart
retains `.update-ready.json` and the old stamp for retry; it does not undo any
engine or backend changes already applied. A healthcheck is not a substitute
for checking discovery, sign-in, history and supported older clients.

Both Compose variants gate web startup on the one-shot setup service completing
successfully. The explicit update/deploy paths run setup first and recreate web
with `--no-deps`, so they do not launch a second setup through that dependency.
The regular stack now has the same nginx healthcheck as the Coolify stack.

The minute crons automatically run `maintenance:backfillMemberRoles {}` and
`maintenance:backfillAttachmentScopes {}`. Each tick processes up to 1000 members
or 500 messages and commits a cursor and counts in `migrationProgress` alongside
the page's writes. Interrupted runs resume the last committed cursor (including
legacy server cursors on upgrade). No setup invocation is required. Completion
sets `server.memberRolesBackfilled` or `server.attachmentScopesBackfilled` once;
subsequent ticks skip completed work after one server-row read. Intermediate
ticks do not patch the public-config singleton. Attachment repair requires the
uploader to match the legacy message author; ambiguous foreign-author references
remain private and are counted in `migrationProgress.skippedReferences`.
See [backfill limits and read measurements](../../docs/convex/README.md#automatic-chat-compatibility-backfills).

`maintenance:backfillThreadParticipants {}` remains a separate manually invoked
migration: it pages 200 messages and schedules further pages. Its upserts are
idempotent, but it has no durable completion marker, active-run guard or status
endpoint. A successful CLI invocation confirms the first page, not completion.
Before making that migration a setup prerequisite, add durable coordination and
completion verification with a documented timeout and visible failure. Test
interrupted retries, skipped-version upgrades, concurrent writes and a second
setup run after completion.

Docker Compose **>= 2.24** is required by the deployment and staged updater. Both
paths check the installed plugin version before Compose operations. To read the
image of one service, use `update/service-image.sh <service>`. `docker compose
config --images <service>` also lists the images of its dependencies.
CI runs both against the real Compose file with the oldest supported and newer
versions (`update/test/compose-versions.sh`), and installs a whole update
(`update/test/update-live.sh`).
