# Update, and go back

An update makes a backup first, and a new version has to show that it works before anybody can use it.

## Update

```sh
auloractl update
```

The server is away meanwhile, and visitors are told to wait. This is what happens:

1. The new version is downloaded, and its signature is checked.
2. The server stops, and a backup is made.
3. The new version starts on trial. It lets nobody in and sends nothing yet.
4. If it is well, it opens. If it isn't within three minutes, the version from before comes back by itself, with its data. Nothing is lost then.

## Update from inside Aulora

Run this once on the machine:

```sh
auloractl service install
```

On Linux it asks for one more command:

```sh
sudo loginctl enable-linger <your user>
```

Without that, updates from the app stop as soon as you sign out of the machine, also in the middle of one. The server then stays away until you run `auloractl resume`.

From then on, owners find **Updates** in the settings of the server. **Look for a new version** asks for one, **Download it** gets it ready, and **Install…** does the rest. It installs the version that the page shows. If a newer one comes out in between, download that one first. Nothing is ever installed without an owner. To have new versions downloaded by themselves, set `AULORA_AUTO_UPDATE=true` in `aulora/.env` and run `auloractl install`.

## Update auloractl itself

An update brings a new server, and `auloractl` stays as it is. When it is older than the server, it says so after the update, and `auloractl check` does too. Then take `install.sh` from that release, on Windows `install.ps1`, and run it the way the message says. It keeps every setting and all data.

## Go back

```sh
auloractl rollback
```

If the new version didn't change the database, that costs nothing. If it did, the only way back is the backup from before the update, and everything that people wrote since then is lost. The command says so and stops. To go on all the same, add `--restore-backup`.

So look at a new version soon after the update, before much is written.

## After a power cut

```sh
auloractl resume
```

It finishes what was interrupted, or undoes it. Nothing else begins before that. If you have installed the service, it does this by itself.

## On Coolify

`auloractl` can't look after a server on Coolify, and there is no trial: a new version lets people in at once. [The guide for operators](https://github.com/chark1es/Aulora/blob/main/rust/deploy/README.md#coolify) says how to update there, and how to go back.

## If it doesn't work

| What happens | What to do |
| --- | --- |
| "Nothing on this server carries out updates" | Run `auloractl service install` on the machine. If you did, you have probably signed out since: see `enable-linger` above |
| "there is no installation in …" | You are in another folder. Go to where the folder `aulora` is |
| The old version is back after an update | The new one wasn't well. Your data is as before. Read what `auloractl update` said, then try again or wait for the next version |
| The update stops because files are missing | The storage has lost files since the last backup. Look for them first. If you start the update again, it goes on without them |
| "was interrupted" | Run `auloractl resume` |
| Apps say "Update needed" | People need the newer app. In a browser it is enough to reload |
| Something else is wrong | `auloractl check` says what, and what to do |
