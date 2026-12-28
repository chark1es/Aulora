# Install a server

This page takes you from an empty machine to a server that your team can use. It takes about half an hour.

## What you need

| What | More about it |
| --- | --- |
| A machine | Linux with two processors, 4 GB of memory and 10 GB of free space. Add twice what your files will take, because backups are on it too |
| Docker | With Compose 2.24 or newer. `docker info` has to work without an error |
| A name | Such as `team.example.com`, with a DNS entry that leads to the machine. Without one, people can't sign in safely |
| A certificate | Usually from a proxy such as Caddy, which gets one by itself |
| An account for mail | Any provider with SMTP, or Resend. Without it, nobody but you can join |

To only try it on your own computer, use `http://localhost:8080` as the address. Docker Desktop on a Mac or on Windows is enough for that.

## Run the installer

Get `install.sh` from [the newest release for servers](https://github.com/chark1es/Aulora/releases/tag/server-stable), on Windows `install.ps1`. Then run it:

```sh
sh install.sh
```

On Windows, run this instead:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

It looks at the machine first, and then asks for the public address, your email address, a password for your account, and your mail provider. If you leave the password empty, you get a token instead, and make your account in the browser. The token works for a day.

Everything is in the folder `aulora` afterwards. Run all later commands from the place where that folder is.

## Keep the key somewhere else

The file `aulora/.env` has a line that begins with `AULORA_ENCRYPTION_KEY`. Copy it to another machine now, for example into a password manager.

> Without this key nobody can read a backup, and nobody can help you.

## Let people reach it

Aulora listens on `127.0.0.1:8080`, which only the machine itself can see. Something with a certificate has to stand in front of it. With Caddy, this is the whole `Caddyfile`:

```
team.example.com
reverse_proxy 127.0.0.1:8080
```

Then tell Aulora about the proxy. Otherwise all people count as one when somebody types a wrong password too often:

```sh
auloractl install --set AULORA_OUTER_PROXIES=172.31.238.1
```

Do you have a certificate of your own? Then you need no other proxy:

```sh
auloractl install --cert chain.pem --key key.pem
```

## Look whether all is well

```sh
auloractl check
```

Each line says `ok`, `warning` or `BROKEN`, and what to do about it. Then open your address in a browser, sign in, and invite the others.

## What else you may want

- **Calls:** `auloractl install --calls`. Open the ports 7881/tcp and 7882/udp for them. If the machine is behind a router, the installer asks for your public address.
- **Calls from strict networks:** add `--relay`, and open 3478 for tcp and udp.
- **Transcripts of calls:** `auloractl transcriber on`. An owner then switches them on in Aulora. They need up to 2 GB more memory.
- **A second place for backups:** see [Backups](backup.md).
- **Updates from inside Aulora:** see [Update, and go back](update.md).
- **Google, GitHub and phones:** see [Google and GitHub](connect.md) and [Notifications for phones](push.md).

You can run `auloractl install` as often as you like. It keeps your settings and all data. Every setting is in [the list of settings](https://github.com/chark1es/Aulora/blob/main/rust/deploy/SETTINGS.md), and [the guide for operators](https://github.com/chark1es/Aulora/blob/main/rust/deploy/README.md) has the details, also for Coolify.

## If it doesn't work

| What it says | What to do |
| --- | --- |
| "you may not use Docker" | Run it with `sudo`, or add yourself to the group `docker` and sign in again. Whoever is in that group can do everything on the machine |
| "another program listens at" | Often another web server. Stop it, or take another port with the option in the message |
| "can't send mail" | The server runs, but nobody can join yet. Correct the mail settings in `aulora/.env`, and run `auloractl install` again |
| "nobody gets to it yet" | The name doesn't lead to the machine, or no proxy stands in front of it |
| "there is no installation in" | You are in another folder. Go to where `aulora` is, or name it with `--dir` |
| "was interrupted" | Run `auloractl resume`. It finishes what was begun, or undoes it |
| Calls don't connect | Look whether the ports are open, and what `auloractl check` says about the address of calls |
