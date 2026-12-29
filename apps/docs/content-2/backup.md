# Backups, and restoring one

Aulora makes a backup every night at 3 o'clock UTC and keeps the last seven. A backup has the database and all files. The files in it are encrypted, but it also holds names, addresses and password hashes, so treat it as private.

## Three things to do once

- **Copy the settings.** `aulora/.env` has the key, `AULORA_ENCRYPTION_KEY`. It isn't in any backup, and no backup can be read without it. Keep the whole file on another machine. If you use the bundled Vault, keep `vault-unseal.json` too, in another place than `.env`.
- **Set up a second place.** All backups are on the same disk as the server at first. If the disk breaks, they are gone too.
- **Try a backup.** See below. Only then you know that it works.

## A second place

You need a storage that speaks S3, at another provider or in another building. Put these lines into `aulora/.env`, and run `auloractl install`:

```sh
BACKUP_S3_ENDPOINT_URL=https://s3.example.com
BACKUP_BUCKET=aulora-backups
BACKUP_S3_ACCESS_KEY=...
BACKUP_S3_SECRET_KEY=...
```

Each new backup then goes there too, and Aulora checks a part of what is there every night.

## Make one now

```sh
auloractl backup
auloractl backup list
```

Owners can do it in the settings of the server too, under **Backups**, with **Make a backup now**.

## Try one

```sh
auloractl restore <name>
```

This restores a copy beside your server, compares every file, and removes the copy again. Nothing on your server changes. Do it every few months.

## Restore one for real

```sh
auloractl restore <name> --replace
```

**Everything that was written after that backup is gone from the server then.** So look at what you have:

- Everybody has to sign in again.
- The server sends no mail and no notifications yet, so that nothing goes out twice.
- People who were removed or banned since the backup are back, and so are old tokens of bots and webhooks. The report names them. Remove them again.

If all is well, let it send again:

```sh
auloractl go-live
```

If it was the wrong backup, `auloractl restore --undo` brings back what was there before. Once you are sure, `auloractl restore --forget` gives that way back up. Until then no deleted file leaves the disk, so don't wait for weeks.

## On a new machine

1. Put the old `.env` into a new folder `aulora`, with the bundled Vault also `vault-unseal.json`. Then run the installer, and make no account.
2. `auloractl backup list` shows what is in the second place, and `auloractl backup fetch <name>` gets one.
3. `auloractl restore <name> --replace`, look at it, and then `auloractl go-live`.

## If it doesn't work

| What happens | What to do |
| --- | --- |
| `auloractl check` warns that all backups are on one disk | Set up a second place |
| `auloractl check`, the server settings or a mail warn about Vault in backups | The newest backup couldn't be read on another machine. Run `auloractl backup`. If it still warns, `docker compose logs vault-copy` says why |
| There was no backup last night | Look into **Backups** in the settings of the server, and run `auloractl check`. Often the disk is full |
| A restore stops and names lost files | Your server keeps the data that it had. Try another backup. `--force` goes on without those files, for good |
| After a restore nobody gets mail | Run `auloractl go-live` |
| After a restore nobody can upload | Deleted files still count until `auloractl restore --forget`. An owner can also raise the limit for storage |
| The key is lost | As long as the server runs, it is in `aulora/.env`. Without that file too, nobody can open the backups |
