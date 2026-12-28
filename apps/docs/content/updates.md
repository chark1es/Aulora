# Updates

Back up the database, uploaded files, and encryption key before updating a server. Read the release notes for migrations. Server restarts briefly interrupt active clients and calls.

## Desktop app

Open Your settings, Updates, or Check for updates in the app menu. Download the update and restart when ready. The desktop updater verifies its signature using the embedded public key.

Linux AppImage supports the updater. Debian packages require manual installation of a newer package. Mobile clients update through their store or other installation channel.

## Docker server from a Git clone

Run the updater from a git clone. It checks the release feed, refuses dirty checkouts, and moves the checkout to the published release tag (a detached HEAD at `vX.Y.Z`, which is expected). It then pulls that release's images from `ghcr.io/chark1es`, redeploys, and keeps `.env` and volumes. A checkout that is not exactly at its release tag builds the images locally instead, so `main` never runs an older published image:

```sh
cd infra/docker
./update.sh --check
./update.sh --download
./update.sh --restart
```

`--check` returns exit code 10 when a newer release is available. A wrapper using `set -e` must handle that expected code. `--apply` downloads and applies an update directly.

Run `./update.sh --watch` under a host service manager to enable owner-only download/restart controls in Workspace settings, Instance. The watcher needs Bun and installed checkout dependencies. `AULORA_AUTO_UPDATE=true` allows the watcher to prepare downloads automatically; the owner still chooses Restart. The default automatic mode without `--watch` can apply an update, so choose the invocation intentionally.

On macOS with Docker Desktop, run `./update.sh --install-service` from the checkout that owns the running stack. This installs a user LaunchAgent, starts the watcher immediately, and starts it again at login. It keeps your current PATH so the watcher can find Docker and Bun. Logs are in `~/Library/Logs/Aulora/update-*.log`. Use `./update.sh --remove-service` to stop and remove it. A gray Download or Restart button means the watcher is offline; Check for updates still works without it.

Restart the watcher and re-run setup after changing its environment settings. Without it, update checks can still show version information, but installation uses host or hosting-provider controls.

### "Expected one engine image"

The updaters of releases 1.5.0 to 1.9.1 stop with this message. They read the engine's image with a Docker Compose command that also lists the images of other services. The server keeps running the old release.

| You ran | What to do |
| --- | --- |
| `./update.sh --apply` | Run it again when a release after 1.9.1 is available. The new release brings its own, corrected `deploy.sh` |
| **Restart** in the instance settings, or `./update.sh --restart` | Do it again. The first attempt has already moved the checkout to the new release, so the second one uses its corrected updater. Until then the server runs the old release unchanged |
| `./deploy.sh` in a checkout of 1.5.0 to 1.9.1 | Check out a later release and run it there |

The app only says that the host updater failed. The message itself is in the updater's log and in `infra/docker/.update-status.json`.

Don't run `docker compose up` between the two attempts: the checkout already names the new images, but the backend functions are still the old ones.

If you use `./deploy.sh --rollback` and it says that the pinned image is not a web image, a previous updater noted the wrong one. Check out the release you want and run `./deploy.sh` there.

## Coolify

Configure the Coolify API integration described in [Deploy on Coolify](coolify.md#upgrade) to enable **Install update** in the instance settings. Coolify builds and deploys the release in one step, so there is no separate Download button and no host watcher. The owner starts installation explicitly; automatic host updates do not trigger Coolify deployments.

You can also deploy a chosen release tag, or a commit, through Coolify manually by setting the resource's Branch field. Preserve the existing named volumes, especially `setup-state`, which holds generated secrets. Do not switch to fresh volumes or regenerate the master key during an upgrade.

## Updating a checkout manually

After reviewing the intended commit and confirming your backup, update the checkout without discarding local changes. Then:

```sh
cd infra/docker
./deploy.sh
# A backup runner that is running is updated too. Add --profile backups to start one.
```

Running setup alone reuses its current image and can deploy old code. `deploy.sh` rebuilds the source-containing images, deploys the backend first, and recreates the web container only after `setup` succeeds. The release's schema and functions must accept the previous web build during that window.

`deploy.sh` pins the serving web image before rebuilding. If a new frontend is broken while the backend is still compatible, restore the previous web build:

```sh
cd infra/docker
./deploy.sh --rollback
```

Rollback restores only the web container. It does not undo function, schema, engine, or migration changes; use a compatible backup and the [restore guide](backups.md) for those.

## Client compatibility and kill switches

A server can advertise a minimum and recommended client version. Older clients show an update screen or a dismissible notice instead of continuing into the workspace. The values are optional environment settings and are unset by default; see the release guide in the repository for the operator procedure.

Workspace managers can also turn off a new call, picture-in-picture, or auto-degrade path through the server's `disableNewCallTransport`, `disablePipVideo`, and `disableAutoDegrade` settings. They default to off (features enabled) and take effect on the client's next configuration read.

Desktop updates can be staged: the release manifest may carry a rollout percentage, and each installation deterministically receives or defers the update. A published release cannot be re-gated without publishing a new version, and the static download artifacts remain public.

## Verify and recover

Check service health, discovery, sign-in, old messages, uploads, and permissions after every update. Verify from another client's network too.

Do not assume that checking out an older version reverses a schema migration. Recover using the previous deployment configuration and a compatible backup in an isolated stack. See [backups and restore](backups.md).
