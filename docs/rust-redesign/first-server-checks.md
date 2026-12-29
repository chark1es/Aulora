# To try on a real server

No machine of GitHub has a public name, a real certificate or Coolify. So a person has to do these once before 2.0 goes
out. **Use throw-away servers and no real data.** If a step fails, stop at that part: what follows builds on it.
Note what you see, never a password, a token or a key.

**You need**

- a published preview of 2.0. `install.sh` fetches its program from there. **Without one, take
  [the other way](#before-anything-is-published)**
- a rented Linux server with 2 processors, 4 GB of memory and a public IPv4 address, freshly installed. For part B a second one
- a domain in which you can add names, and a mail account that lets programs send
- a computer and a phone, the phone without Wi-Fi

## A. Compose, as somebody who has never done it (60 minutes)

Follow [Installing 2.0](../installing-2.md) **word for word, and do nothing that it doesn't say**. Whatever you had to know or look
up besides is a fault of the guide. Write it down.

**While only previews are out,** there is no page `server-stable` and none for apps. The guide says what is different then:
`install.sh` comes from [the page for previews][previews], and `AULORA_UPDATE_CHANNEL=beta` belongs to the command. The
desktop app for step 7 is a file of the preview's own page, `aulora-2.0.0-rc.1`, if that one has it.

| # | Do | You should see | It failed if |
| --- | --- | --- | --- |
| 1 | Install Docker. Add a DNS name for the server | `docker info` works without `sudo`, or the guide told you why not | The installer says only "permission denied" |
| 2 | Run `sh install.sh --set AULORA_UPDATE_CHANNEL=beta` | Warnings only if the machine is too small. Then about ten short questions, each of which you understand | It downloads first and complains later, or a question needs knowledge that the guide doesn't give |
| 3 | Answer once wrongly: `Aulora` as the sender | It says what a sender looks like, and asks again | It goes on |
| 4 | Let it finish | The test mail arrives, **not in the spam folder**. At the end it says that nobody gets to the server yet, and what to do | It says that Aulora runs, or stops with an error that names no setting |
| 5 | Set up Caddy as in the guide | The address opens in a browser without a warning about the certificate | |
| 6 | `auloractl check`, and look at the owners' page for updates | Every line `ok`, and the page knows the newest preview. A warning that backups are on the same disk is right | Any `BROKEN` |
| 7 | Sign in in a browser, on a phone without Wi-Fi, and in the desktop app. Write a message on one | It is on the others within a second | It only comes after a reload: then WebSockets don't get through |
| 8 | Wait 10 minutes without touching anything, then write again | The same | The connection was cut and didn't come back |
| 9 | Upload a file of 90 MB | It arrives and opens | An error 413: then the proxy in front has a limit that the guide must name |
| 10 | `auloractl install --calls`, open the two ports, and call from the phone | Both hear each other within 3 seconds | It connects and stays silent: then `NODE_IP` or a port is wrong, and `check` should have said so |
| 11 | Invite somebody by mail, and reset a password | Both letters arrive, and their links open your address | |
| 12 | `auloractl backup`, then `auloractl restore <name>` | A report without problems. The server went on meanwhile | |
| 13 | **Pull the plug:** restart the server in the provider's panel, hard | After 3 minutes everything runs, and nobody has to sign in again | Something stays down, or needs a command |

### Before anything is published

Most of this works with images that a run on GitHub has built and kept. **It publishes nothing:** no release, no tag, no
image in a registry. But the repository is public, so anybody with an account at GitHub can download the files of a run too.

**The owner starts it once,** a dry run of the [release workflow](releasing-2.md#how-it-goes), with `publish` left empty. It has
never run yet, so the first one may show faults of its own. It keeps its files for 30 days.

On your own computer, with GitHub's program `gh`:

```sh
mkdir preview
gh run download <number of the run> -R chark1es/Aulora -n release-files -D preview
gh run download <number of the run> -R chark1es/Aulora -n release-images -D preview
scp -r preview <server>:
```

On the server, with Docker installed. On a machine with an ARM processor the program is `auloractl-linux-aarch64`:

```sh
sudo apt-get install -y skopeo
cd preview
sudo install -m 755 auloractl-linux-x86_64 /usr/local/bin/auloractl
version=$(auloractl version)
mkdir images && tar -xf images.tar -C images
for name in server tools proxy push speech; do
  sudo skopeo copy "oci:images/$name:$version" "docker-daemon:aulora-$name:$version"
done
auloractl install --local-images "$version" --set AULORA_UPDATE_CHANNEL=beta
```

Then go on with step 3 of part A. **For Coolify** the images need a registry, and one on the same machine is enough. After
the `mkdir` above:

```sh
docker run -d --name registry --restart unless-stopped -p 127.0.0.1:5000:5000 \
  registry:3.0.0@sha256:6c5666b861f3505b116bb9aa9b25175e71210414bd010d92035ff64018f9457e
for name in server tools proxy push speech; do
  skopeo copy --all --preserve-digests --dest-tls-verify=false \
    "oci:images/$name:$version" "docker://127.0.0.1:5000/aulora-$name:$version"
done
```

In part B, set `AULORA_VERSION` to that version and the five images to `127.0.0.1:5000/aulora-server:<version>`, and so on. The
commit is that of the run.

**What still waits for a publication:** steps 1 and 2 of part A with `install.sh` itself, the signature of a release,
the images from the real registry, step 10 of part B, and updating in part C. Note which way you took.

## B. Coolify (60 minutes)

On the second server, with the newest Coolify. **Note its version.** The head of
[compose.coolify.yaml](../../rust/deploy/compose.coolify.yaml) says what to set.

| # | Do | You should see | It failed if |
| --- | --- | --- | --- |
| 1 | On your own computer: `auloractl release show --url https://github.com/chark1es/Aulora/releases/download/server-beta/aulora-server.json`, `auloractl push-keys`, `openssl rand -base64 32` | Six lines that begin with `AULORA_`: the version and five images. A pair of keys, one key | It says that there is no such file: then the address is that of finished versions |
| 2 | A new resource: public repository, Docker Compose, base directory `/rust/deploy`, file `/compose.coolify.yaml`, and as commit the tag of the preview, such as `aulora-2.0.0-rc.1` | Coolify reads the file and shows its services | It complains about a line of the file. **Note the line** |
| 3 | Enter the variables, `AULORA_UPDATE_CHANNEL=beta` and `NODE_IP` too, and a `SETUP_TOKEN` of your own with 20 characters. The domain goes to `proxy`, port 8080 | Coolify has made the `SERVICE_PASSWORD_64_…` by itself | One of them is empty. **Then don't deploy:** the database would get an empty password |
| 4 | Deploy | "Finished". `setup` and nothing else has ended | `front` can't be created: another network has 172.31.238.0/28. `AULORA_FRONT_SUBNET` changes it, and the guide should say so |
| 5 | Open the address, and claim the server with the token | The certificate is good, and you are the owner | |
| 6 | Steps 7 to 11 of part A | The same | |
| 7 | From another network, type a wrong password ten times. Then sign in from the phone | The phone gets in | It says "too many tries": then all people count as one, and `AULORA_OUTER_PROXIES` doesn't fit Coolify's proxy |
| 8 | Deploy once more without a change | You stay signed in, and everything is there | **Serious:** a password was made anew, or a volume has another name |
| 9 | Make a backup in the app. Then find the folder on the server as [the guide](../../rust/deploy/README.md#coolify) says | One folder, and the list there has your backup | Nothing is found, or the list is empty. Then nobody can restore there yet, and the guide needs another way. **Note** what the first command printed |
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

[previews]: https://github.com/chark1es/Aulora/releases/tag/server-beta

## What to send back

The number of the step, what you saw, and for a failure the output of `auloractl check` or `docker compose logs --tail 50`. **Look through
it for names and addresses first.** Then remove the servers, the DNS names, the token in Coolify and the password of the mail
account.
