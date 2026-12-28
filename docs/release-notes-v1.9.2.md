## Aulora 1.9.2

This release prepares servers and apps for Aulora 2. Nothing moves by itself, and nothing has to move soon. **If you run a server, read the first three sections before you update.**

### 1. Check your backups first

**On most Linux servers, releases 1.1.0 to 1.9.1 never made the nightly backup.** The backup runner stopped before it began, and the app didn't say so.

Open **Workspace settings → Instance → Backups** and look at the list:

| It says | Meaning |
| --- | --- |
| **Succeeded · cron** for last night, with a size | That backup was made |
| Only **Requested**, even one for each night | **Nothing was saved.** This is only the reminder to make one |
| **Failed** | Nothing complete was saved |
| No backup runs yet | None was made, or nightly backups were never set up |

"Backup runner token is configured" and "Enabled" don't mean that backups work. **Request backup now** did nothing in these releases.

If last night's didn't succeed, make one by hand before you update. In `infra/docker` on the server:

```sh
docker compose --profile backups run --rm --no-deps --user 0 \
  -e HOST_ENV_FILE=/dev/null -e BACKUP_RUN_ONCE=1 backup
```

It worked if the last line says `complete` with a number of bytes, and a new **Succeeded · manual** is in the list. Copy the backup and `infra/docker/.env` to another machine. Without the encryption key in `.env`, nobody can read a backup.

**After the update** the runner works, and a runner that you already use starts again by itself. The page now says when a night passes without a backup, and why. **Request backup now** makes one.

**If you once turned nightly backups off:** older releases ignored that, and this one follows it. The page warns you until you choose **Enable nightly backups** or **Keep them off**.

[More about backups](https://github.com/chark1es/Aulora/blob/main/apps/docs/content/backups.md)

### 2. The first "Restart" usually stops with an error

That is a fault in the updater of 1.5.0 to 1.9.1, and depends on your version of Docker Compose. Your server goes on running the old release.

- **Restart** in the app, or `./update.sh --restart`: do it a second time. The second one works.
- `./update.sh --apply`: run it again if it stops with "Expected one engine image".
- **Don't run `docker compose up` in between.**
- If the first Restart goes through, the old updater did it, and it doesn't know the backup runner. Run `docker compose --profile backups up -d --no-deps backup` once.
- **Coolify** isn't affected. Set the Branch field to `v1.9.2`.

[More about updates](https://github.com/chark1es/Aulora/blob/main/apps/docs/content/updates.md#expected-one-engine-image)

### 3. If you run your own relays

Skip this if you never set one up. The second Restart updates them too. If the first one went through, or if you aren't sure, run the command for each relay that you use, in `infra/docker`:

```sh
docker compose --profile push-relay up -d --no-deps push-relay
docker compose --profile turn up -d --no-deps coturn
```

- **Push relay:** the new one also understands servers of Aulora 2. Phones with today's app get the same notifications as before.
- **UnifiedPush at home:** the relay now sends only to public `https` addresses. If your push server is in your own network, add its host to `UNIFIEDPUSH_ALLOWED_HOSTS`. Until then its phones get no notifications.
- **Call relay:** a direct call failed if both people needed the relay. It works now.

### Ready for Aulora 2

- Once a server has moved, this app leads people to the new one. While a server is moving, it says so and offers nothing yet.
- **A computer or phone that is too old for Aulora 2 keeps this app.** It says what the new one needs and opens the workspace in a browser.
- The app leaves your workspaces, unsent messages and settings such as volume and theme for Aulora 2. The chosen microphone, speaker and camera have to be chosen again there.
- **Export unsent messages** saves what you haven't sent as a file.
- **If your server came from 1.4.1 or older only recently,** it still reads through its old messages, 500 a minute. For a million messages that is 33 hours. You notice nothing of it, and nothing is missing. If you want to move before it is done, `bridge prepare` does the rest right away and says how long it takes.
- Owners can freeze and export their server for the move. [How to move](https://github.com/chark1es/Aulora/blob/main/docs/moving-to-2.md)
- Updates of 1.x never lead to Aulora 2 by themselves.

### Other fixes

- The desktop app on Debian and Ubuntu gets updates that it can install.
- Web and desktop load less at the start.
- The installers for Linux and Windows handle a slow database, failed downloads and generated passwords that start with a dash.

### Going back

`./deploy.sh --rollback` brings back the web client of the release before, and nothing else. For everything else, restore your backup. What was written since then is lost.

Windows installers are unsigned and may show an unknown publisher warning.
