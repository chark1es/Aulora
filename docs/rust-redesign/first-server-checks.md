# To try on a real server

No machine of GitHub has a public name, a real certificate or Coolify. So a person has to do these once before 2.0 goes
out. **Use throw-away servers and no real data.** If a step fails, stop at that part: what follows builds on it.
Note what you see, never a password, a token or a key.

**You need**

- a published preview of 2.0. `install.sh` fetches its program from there
- a rented Linux server with 2 processors, 4 GB of memory and a public IPv4 address, freshly installed. For part B a second one
- a domain in which you can add names, and a mail account that lets programs send
- a computer and a phone, the phone without Wi-Fi

## A. Compose, as somebody who has never done it (60 minutes)

Follow [Installing 2.0](../installing-2.md) **word for word, and do nothing that it doesn't say**. Whatever you had to know or look
up besides is a fault of the guide. Write it down.

| # | Do | You should see | It failed if |
| --- | --- | --- | --- |
| 1 | Install Docker. Add a DNS name for the server | `docker info` works without `sudo`, or the guide told you why not | The installer says only "permission denied" |
| 2 | Run `install.sh` | Warnings only if the machine is too small. Then about ten short questions, each of which you understand | It downloads first and complains later, or a question needs knowledge that the guide doesn't give |
| 3 | Answer once wrongly: `Aulora` as the sender | It says what a sender looks like, and asks again | It goes on |
| 4 | Let it finish | The test mail arrives, **not in the spam folder**. At the end it says that nobody gets to the server yet, and what to do | It says that Aulora runs, or stops with an error that names no setting |
| 5 | Set up Caddy as in the guide | The address opens in a browser without a warning about the certificate | |
| 6 | `auloractl check` | Every line `ok`. A warning that backups are on the same disk is right | Any `BROKEN` |
| 7 | Sign in in a browser, on a phone without Wi-Fi, and in the desktop app. Write a message on one | It is on the others within a second | It only comes after a reload: then WebSockets don't get through |
| 8 | Wait 10 minutes without touching anything, then write again | The same | The connection was cut and didn't come back |
| 9 | Upload a file of 90 MB | It arrives and opens | An error 413: then the proxy in front has a limit that the guide must name |
| 10 | `auloractl install --calls`, open the two ports, and call from the phone | Both hear each other within 3 seconds | It connects and stays silent: then `NODE_IP` or a port is wrong, and `check` should have said so |
| 11 | Invite somebody by mail, and reset a password | Both letters arrive, and their links open your address | |
| 12 | `auloractl backup`, then `auloractl restore <name>` | A report without problems. The server went on meanwhile | |
| 13 | **Pull the plug:** restart the server in the provider's panel, hard | After 3 minutes everything runs, and nobody has to sign in again | Something stays down, or needs a command |

## B. Coolify (60 minutes)

On the second server, with the newest Coolify. **Note its version.** The head of
[compose.coolify.yaml](../../rust/deploy/compose.coolify.yaml) says what to set.

| # | Do | You should see | It failed if |
| --- | --- | --- | --- |
| 1 | On your own computer: `auloractl release show`, `auloractl push-keys`, `openssl rand -base64 32` | Four lines that begin with `AULORA_`, a pair of keys, one key | |
| 2 | A new resource: public repository, Docker Compose, base directory `/rust/deploy`, file `/compose.coolify.yaml`, and as commit the tag of the release | Coolify reads the file and shows its services | It complains about a line of the file. **Note the line** |
| 3 | Enter the variables, `NODE_IP` too, and a `SETUP_TOKEN` of your own with 20 characters. The domain goes to `proxy`, port 8080 | Coolify has made the `SERVICE_PASSWORD_64_…` by itself | One of them is empty. **Then don't deploy:** the database would get an empty password |
| 4 | Deploy | "Finished". `setup` and nothing else has ended | `front` can't be created: another network has 172.31.238.0/28. `AULORA_FRONT_SUBNET` changes it, and the guide should say so |
| 5 | Open the address, and claim the server with the token | The certificate is good, and you are the owner | |
| 6 | Steps 7 to 11 of part A | The same | |
| 7 | From another network, type a wrong password ten times. Then sign in from the phone | The phone gets in | It says "too many tries": then all people count as one, and `AULORA_OUTER_PROXIES` doesn't fit Coolify's proxy |
| 8 | Deploy once more without a change | You stay signed in, and everything is there | **Serious:** a password was made anew, or a volume has another name |
| 9 | Look into the folder `/data/coolify/applications/<uuid>` on the server and run `docker compose run --rm operator backup list` | A list | The folder or the name of the file is another one. Then [the way back](../../rust/deploy/README.md#coolify) needs other words |
| 10 | Make a token in Coolify with the rights `read`, `write` and `deploy`, and set the three `AULORA_COOLIFY_…`. Once there is a second preview: update from the app | It makes a backup, deploys and says the new version. One deployment is in Coolify's list | "Coolify answered with HTTP …": the number says which right is missing. Two deployments are serious |
| 11 | Follow [the way back](../../rust/deploy/README.md#coolify) | The old version with the data from before the update. It sends no mail before `go-live` | |

## C. Things that need time or another machine (each on its own)

| # | Do | You should see | It failed if |
| --- | --- | --- | --- |
| 1 | Leave the server of part A alone for two nights | Two nightly backups in the owners' overview | |
| 2 | Set a second store at a real provider, and make a backup. Then **delete the server**, and follow "On a new machine" in [the guide](../../rust/deploy/README.md#backups) on a fresh one | Everything is back, and the backups there are still the same | **Serious:** a backup is missing there |
| 3 | `auloractl service install`. Then update from the app, and cut the power in the middle | After the restart the update is finished or undone by itself. Nobody typed anything | The page says "installing" for more than 10 minutes |
| 4 | On a Mac with Docker Desktop: `auloractl service install`, sign out and in again | `launchctl list` has `io.aulora.updater`, and the owners' page says that the machine listens | |
| 5 | On Windows with Docker Desktop: `install.ps1` with `http://localhost:8080` | The server runs, and the page opens | |

## What to send back

The number of the step, what you saw, and for a failure the output of `auloractl check` or `docker compose logs --tail 50`. **Look through
it for names and addresses first.** Then remove the servers, the DNS names, the token in Coolify and the password of the mail
account.
