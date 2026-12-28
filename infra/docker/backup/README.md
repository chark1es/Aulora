# Aulora backup runner

The optional `backups` Compose profile creates a Postgres dump, a Convex snapshot including uploaded files, and an encryption manifest, then uploads them to S3/MinIO. The manifest has no encryption key.

The current operator procedure is [backups and restore](../../../apps/docs/content/backups.md). Use that guide for recovery commands. Logical Convex import and raw Postgres recovery are alternative strategies; do not apply both to the same deployment.

From `infra/docker`:

```sh
docker compose --profile backups up -d --build
docker compose --profile backups run --rm -e BACKUP_RUN_ONCE=1 backup
docker compose logs --tail=100 backup
```

The default backup bucket is on the live MinIO instance. Keep an off-machine copy and a separately secured backup of `.env` and the encryption key. Backups contain sensitive account metadata even when content is encrypted.

The runner waits for setup, generates its result-recording token if absent, and schedules work at `BACKUP_HOUR_UTC`. Pass one-off container settings with Compose `-e`. Local retention does not configure remote retention.

## Requests from Instance admin

`runner.mjs` is the loop. Every 30 seconds it asks `backups:poll` over Convex's HTTP API whether a request waits, and takes it with `backups:claim`. `backup.sh` reports on the same row with `requestId`. Every 5 minutes, also during a backup, `backups:checkIn` tells the server that the runner is alive and which request it works on. All of them need `BACKUP_TOKEN`. The rules for requests are in [`backupRequests.ts`](../../../packages/convex/convex/lib/backupRequests.ts).

`backups:poll` also says whether nightly backups are on. The runner asks again before each nightly backup and makes it unless the answer is a clear no.

`backup.sh` locks the backup directory, so a one-off container and the loop never run a backup at the same time. `bridge export` takes the same lock.

## Privileges

Compose starts the container as root. `bootstrap.sh` gives `/backup` to `aulora` (10001) if it, or something directly in it, has another owner. It then drops to `aulora` without capabilities, sharing `drop-root.sh` with setup. A container started as another user skips this. `docker compose exec backup` opens a root shell; add `--user aulora` to work as the runner.

## Remote retention

`BACKUP_RETENTION` prunes only the local staging volume; it never deletes objects in `BACKUP_BUCKET`. With the default bucket on the live MinIO instance those objects share the disk with uploads and search indexes, so a deployment that never sets a lifecycle rule grows the object store silently until it fills. Apply an object-lifecycle rule to the backup prefix (a conservative window such as 30 days is a reasonable default) with `mc`, in addition to copying backups off-machine:

```sh
mc ilm rule add --expire-days 30 local/aulora-backups
```

Adjust the alias, bucket and day count to the deployment. Pruning remote objects removes recovery points, so keep the window longer than the restore drill cadence; prefer a separate bucket or off-machine destination for real disaster recovery.

## Move to Aulora 2.0

`bridge` freezes the server and writes the final export that the 2.0 importer reads:

```sh
docker compose --profile backups run --rm --no-deps backup bridge status
```

The [export guide](../../../docs/rust-redesign/bridge-export.md) has the full procedure, the checks and the manifest format. Don't use `bridge` for ordinary backups.

Run planning and shell-invocation tests without Docker:

```sh
node --test infra/docker/backup/test/*.test.mjs
```

`test/runner-image.sh <registry> <tag>` checks a built image on real volumes, next to release 1.9.1. CI runs it on every pull request that changes an image. So does `test/request-live.sh <registry> <tag>`, which starts a real Convex backend with Postgres and MinIO and follows one request to the finished files.
