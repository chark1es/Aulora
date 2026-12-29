# Installing Aulora 2.0 for the first time

For whoever sets up a server and has never done it with Aulora. It takes about half an hour. The new server begins
empty, also if you run Aulora 1 already: nothing moves over.

## What you need

| | |
| --- | --- |
| **A machine** | Linux with two processors, 4 GB of memory and 10 GB of free space, plus twice what your files will take, because backups are on it too. A rented one is fine. macOS and Windows work with Docker Desktop, for a trial |
| **Docker** | With Compose 2.24 or newer: [how to install it](https://docs.docker.com/engine/install/). You have to be allowed to use it: `docker info` must work without an error |
| **A name** | Such as `team.example.com`, with a DNS entry that leads to the machine. Apps refuse to send passwords without HTTPS, so a bare IP address isn't enough |
| **A certificate** | Usually from a proxy such as Caddy, which gets one by itself. [See below](#3-let-people-reach-it) |
| **An account for mail** | Any provider that offers SMTP, or [Resend](https://resend.com). Aulora sends invitations and new passwords by mail. **Without it nobody but you can join** |

**Only trying it, without a name?** Use `http://localhost:8080` as the address. Then it works on this one
machine. Mail is still needed to finish the setup, but you can look around without it. A later change of the address makes the server believe
that it is a copy, and it sends nothing until you run `auloractl go-live`.

## 1. Run the installer

Get `install.sh` from [the newest release for servers][servers]. On Windows it is `install.ps1`. What GitHub
calls the latest release is still one of 1.x, so don't take it from there.

> **That page isn't there?** Then 2.0 has no finished version yet, only previews, and those can have faults. Take the
> installer from [the page for previews][previews], and add `--set AULORA_UPDATE_CHANNEL=beta` to the command below. The
> server then looks for its updates there too.

```sh
sh install.sh
```

On Windows:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

It fetches the program `auloractl`, checks it, and looks at the machine first: Docker, ports, space and
memory. Then it asks:

| Question | What to answer |
| --- | --- |
| The public address | `https://team.example.com`, without anything behind it |
| Your email address | You become the first owner, and the test mail goes there |
| A password | For your account. Or nothing, then you get a token and make the account in the app |
| The sender of the mail | An address that your mail provider lets you send from, such as `Aulora <aulora@example.com>` |
| The server for outgoing mail | Your provider calls it SMTP server, such as `smtp.example.com` |
| Its encryption | `starttls` is usual. Take `implicit` if the provider names port 465 |
| User name and password | Those of the mail account. Many providers want a password made for apps |

With Resend, answer no questions about mail: run `sh install.sh --set RESEND_API_KEY=<key>`.

Everything is in the folder `aulora` where you ran it. **Run later commands from the same place,** or name
the folder with `--dir`. If a command isn't found, the installer has said at its end what to do.

## 2. Keep the key somewhere else

`aulora/.env` has a line `AULORA_ENCRYPTION_KEY`. **Copy it to another machine now,** for example into a
password manager. Without it nobody can read a backup, and nobody can help.

## 3. Let people reach it

Aulora listens at `127.0.0.1:8080`, which only this machine sees. Something has to stand in front with the
certificate.

**The short way is [Caddy](https://caddyserver.com/docs/install).** It gets the certificate by itself, if ports 80 and 443 of the
machine are open to the Internet. Its whole `Caddyfile`:

```
team.example.com {
  reverse_proxy 127.0.0.1:8080
}
```

Then tell Aulora about it, or all people together count as one when somebody types wrong passwords:

```sh
auloractl install --set AULORA_OUTER_PROXIES=172.31.238.1
```

**With a certificate of your own** you need no other proxy. Aulora then listens on ports 80 and 443 itself:

```sh
auloractl install --cert chain.pem --key key.pem
```

Another proxy, a tunnel, or more than one name: [TLS and addresses](../rust/deploy/README.md#tls-and-addresses).

## 4. Look whether everything is well

```sh
auloractl check
```

Each line says `ok`, `warning` or `BROKEN`, and what to do. Then open your address in a browser and sign in. If you got a
token, enter it there. It works for a day.

Now invite the others in the app.

## 5. In the first week

- **A backup somewhere else.** One is made every night, onto the same disk. Set `BACKUP_S3_ENDPOINT_URL` and
  its account for a second copy. [How backups work](../rust/deploy/README.md#backups).
- **Try a backup once:** `auloractl backup`, then `auloractl restore <name>`. It restores a copy, checks it and
  removes it. The server isn't touched.
- **Updates from the app:** `auloractl service install`. On Linux it also asks for `sudo loginctl enable-linger <your user>`.
  Without that, updates from the app stop as soon as you sign out, also in the middle of one. Without the service, run
  `auloractl update` now and then.
- **Calls:** `auloractl install --calls`. They need two more ports open, 7881/tcp and 7882/udp. If people sit in strict
  networks, `--relay` adds a relay. [More about calls](../rust/deploy/README.md#tls-and-addresses).

## If something goes wrong

| What it says | What to do |
| --- | --- |
| "you may not use Docker" | Run it with `sudo`, or add yourself to the group `docker` and sign in again. Whoever is in that group can do everything on the machine |
| "another program listens at …" | Often another web server. Stop it, or take another port with the option in the message |
| "the data of an earlier installation … is still on this machine" | You removed the folder and not the data. Put its `.env` back if you want it. The message says how to look at it otherwise |
| "can't send mail", exit code 3 | The server runs. Correct the mail settings in `aulora/.env`, and run `auloractl install` again |
| "nobody gets to it yet" | The name doesn't lead to the machine, or no proxy stands in front. Do step 3, then `auloractl check` |
| "there is no installation in …" | You are in another folder. Go to where `aulora` is |
| "auloractl on this machine is still version …" | Updates don't replace `auloractl`. Take the new `install.sh` and run it as the message says |
| "was interrupted. Run auloractl resume first" | The machine or the program stopped in the middle of something. That command finishes or undoes it |

You can run `auloractl install` as often as you like. It keeps every setting and all data.

[All settings](../rust/deploy/SETTINGS.md) · [The whole guide for operators](../rust/deploy/README.md)

[servers]: https://github.com/chark1es/Aulora/releases/tag/server-stable
[previews]: https://github.com/chark1es/Aulora/releases/tag/server-beta
