# Backups and restore

A useful backup must include deployment data, uploaded files, and the original encryption key. Keep the key separately and securely. Test a restore before relying on a backup.

Message bodies and uploads are encrypted by default, but account and other metadata can remain readable. Treat every backup as sensitive. Raw Postgres dumps can also include backend deployment configuration; do not assume they exclude encryption credentials.

## Enable nightly backups

From `infra/docker`:

```sh
docker compose --profile backups up -d --build
docker compose logs --tail=100 backup
```

The runner exports the Convex deployment with `--include-file-storage`, takes a Postgres dump, writes a non-secret encryption manifest, and uploads the artifacts to `backups/<timestamp>/` in the configured bucket. It records the result in Instance admin.

The default bucket is in the same MinIO installation as the live data. That is a local copy, not disaster recovery. Copy backups to separate storage or configure an off-machine destination. Verify that the copy includes `convex.zip`, `postgres.dump`, and `encryption.json`.

For a one-off backup:

```sh
docker compose --profile backups run --rm -e BACKUP_RUN_ONCE=1 backup
```

Pass container settings with `-e`. Prefixing a Compose command with a shell variable does not automatically pass that variable to the container.

A one-off backup exits with an error when it fails.

## Request a backup from the app

**Instance admin → Backups → Request backup now** asks the running backup runner for one backup. It starts within about a minute, or after a backup that is already running. The list shows the request as **Waiting**, **Running**, **Succeeded** or **Failed** with the reason. Clicking again while one is open doesn't add another.

The button is off, with the reason next to it, when nobody would answer the request:

- No runner takes requests. Start or update it with `docker compose --profile backups up -d --no-deps backup`. An older runner still makes the nightly backups, but it doesn't look for requests.
- The runner hasn't reported for 15 minutes. Check `docker compose logs --tail=100 backup`.
- The server is frozen for the move to Aulora 2.0.

If the runner disappears after a request, the request ends as failed after 15 to 30 minutes. The runner doesn't take requests with `BACKUP_ENABLED=false`.

Backups on the same `backup-data` volume never run at the same time. A second one, for example from a one-off container, waits for the first.

## Turn nightly backups off

**Instance admin → Backups → Disable nightly backups** tells the runner to skip them. It asks before every nightly backup, so turning them on again takes effect the next night, without a restart. A requested backup still works. The page and the runner's log say that they are off, and the page says since when.

Up to release 1.9.1 the runner ignored this setting and went on making backups. If you turned them off back then, the page warns you until you choose **Enable nightly backups** or **Keep them off**.

If the runner can't read the setting, because the server is older or can't be reached, it makes the backup. To stop the runner itself, set `BACKUP_ENABLED=false`, which also stops requested backups, or stop the container.

## If a backup fails

The workspace owner sees failed backups in **Instance admin → Backups**, with the reason. The panel also shows an error when a whole night passes without any result, for example because the runner is stopped or keeps restarting. For details, run `docker compose logs --tail=100 backup`.

**No result from the runner after an update.** Releases 1.1.0 to 1.9.1 can't make a backup on most Linux servers, because the runner can't read `.env`. Newer releases can, and they also take over a `backup-data` volume that an older release left to root or to another user. Update Aulora, then check that the runner was updated too:

- `./update.sh --apply` and `./deploy.sh` update a runner that is running. So does Coolify.
- **Restart** in the instance settings, or `./update.sh --restart`, starts with the previous release's updater, which doesn't know about the runner. If it stops with ["Expected one engine image"](updates.md#expected-one-engine-image), do it again: the second attempt uses the new updater and includes the runner. If it finishes the first time, run `docker compose --profile backups up -d --no-deps backup` once. Later updates include the runner.

Until you can update, make backups by hand as root:

```sh
docker compose --profile backups run --rm --no-deps --user 0 \
  -e HOST_ENV_FILE=/dev/null -e BACKUP_RUN_ONCE=1 backup
```

**"cannot write to /backup"** appears if the disk is full, or if you use your own Compose file without `user: "0:0"` in the `backup` service. Add that line as in the shipped file: the container then starts as root for a moment, gives the volume to the runner, and drops all privileges. Or give the volume to the runner by hand:

```sh
docker compose --profile backups run --rm --no-deps --user 0 \
  --entrypoint chown backup -R aulora:aulora /backup
```

Afterwards, make a one-off backup and check that its files exist.

## Configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `BACKUP_HOUR_UTC` | `3` | Nightly start hour, 0 through 23 UTC |
| `BACKUP_ENABLED` | `true` | Set false to idle the runner |
| `BACKUP_BUCKET` | `aulora-backups` | Destination bucket |
| `BACKUP_RETENTION` | `7` | Number of local run directories to retain |
| `BACKUP_TOKEN` | Generated by runner | Authenticates result recording |
| `BACKUP_RUN_ONCE` | Unset | Pass 1 to run once and exit |
| `BACKUP_SKIP_UPLOAD` | Unset | Pass 1 for a local-only test |

Local pruning does not delete remote objects. Configure remote bucket lifecycle rules separately. A failed result-recording request does not mean the backup itself failed; inspect the runner log and actual artifacts.

Set an object-lifecycle rule on the backup prefix so remote objects are not kept forever. On the default MinIO instance those objects share the disk with uploads and search indexes, so an unmanaged `backups/` prefix grows without bound. A conservative window of 30 days is a reasonable starting point:

```sh
mc ilm rule add --expire-days 30 local/aulora-backups
```

Adjust the alias, bucket and day count to the deployment, and keep the window longer than the restore-drill cadence because expiring objects removes recovery points. If the backups share a bucket with live data, scope the rule to the `backups/` prefix. `BACKUP_RETENTION` counts local run directories only; it does not affect the bucket.

Securely back up `infra/docker/.env` separately. It includes `INSTANCE_SECRET`, `AULORA_ENCRYPTION_KEY`, and authentication/storage configuration. For an external key manager, also preserve access to the original KEK and all key versions needed by historical content. `encryption.json` contains no key material.

## Restore a Convex snapshot to an isolated stack

Use a separate machine or a Compose project with its own ports and volumes. Never test by overwriting the live workspace. Start from the same Aulora revision and pinned backend images as the backup, then upgrade after recovery.

Restore the private `.env` before starting the new stack. Preserve the original encryption key, instance identity, and secret. Adjust public origins, project name, and ports for the isolated environment. Start the stack and allow setup to finish.

Download the backup's `convex.zip` into an `infra/docker/restore` directory on the recovery host. From `infra/docker`, run:

```sh
docker compose run --rm \
  -v "$PWD/restore:/restore:ro" \
  --entrypoint bash setup -lc '
    set -euo pipefail
    cd /app/packages/convex
    export CONVEX_SELF_HOSTED_ADMIN_KEY="$(generate_key "$INSTANCE_NAME" "$INSTANCE_SECRET")"
    bunx convex import --replace-all --yes /restore/convex.zip
  '
docker compose run --rm setup
```

The snapshot filename is a positional argument, not `--path`. The mount makes it available inside the container. `--replace-all` replaces deployment data, so use it only on the recovery instance. On Windows, use PowerShell's multiline syntax and an absolute host path for the mount, or run these shell commands in WSL.

Do not also apply `postgres.dump` after importing the logical snapshot. They are alternative recovery methods. Raw Postgres recovery additionally requires the matching backend files/object-storage state and service shutdown coordination; it is an advanced infrastructure recovery procedure rather than this portable snapshot restore.

## Verify recovery

Sign in with an account from the backup. Read old channel and direct messages, check memberships and permissions, and download attachments uploaded before the backup. Confirm the original encryption key is still configured.

Record the snapshot time, successful restore time, and data you checked. Rotate access credentials as appropriate after recovery without destroying the content-encryption key. Resume backup scheduling only after verification.
