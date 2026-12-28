# Releasing 2.0

For whoever publishes. [`rust-release.yml`](../../.github/workflows/rust-release.yml) builds everything
that belongs to a release of 2.x. 1.x goes on with [its own](../releasing.md).

**Nothing has been published with this yet, and it has never run.** The owner decides when it does.

**2.0 is a new product. Nothing of 1.x has to be finished, published or moved before it.** What this page says about 1.x
only keeps the servers and apps that run it from getting 2.0 by accident.

## The first release, step by step

Begin with a preview, `aulora-2.0.0-rc.1`. It needs no store and no finished platform, and only servers that ask for
previews hear of it.

1. **A dry run.** `gh workflow run rust-release.yml --ref main`. It needs no setting and no key, and publishes nothing. Its
   summary says what still stands against a release. **None has run yet**, so expect to repair something here.
2. **The key.** The artifact `release-files` of that run has `auloractl` for your computer.
   `auloractl release new-key` prints both halves. [Where they go](#what-only-the-owner-can-provide), with the other settings
   on GitHub: on 28 December 2026 there was no environment `rust-release`, no variable `AULORA_RELEASE_KEYS` and no rule for
   tags, and `release-signing` allowed only `main`.
3. **The platforms.** A dry run builds only what is `"ready": true` in [`parts.json`](../../rust/deploy/release/parts.json).
   So set that first, for each one that you want to try. It publishes nothing by itself. Then
   `gh workflow run rust-release.yml --ref main -f signed=true` signs with the real identities. Set it back if that fails.
4. **The notes,** as `docs/release-notes-aulora-2.0.0-rc.1.md`.
5. **The recordings.** `rust-shell.yml` is red until [they are made again](../../rust/m0b/README.md#recording-when-a-group-of-milestones-has-settled),
   and no release goes out while it is. Make them last: a change of any app, crate, server or lock file makes them old.
6. **The tag,** on the commit of `main` with the recordings:
   `git tag aulora-2.0.0-rc.1 <commit> && git push origin aulora-2.0.0-rc.1`. Never one that [begins with `v2`](#tags).
7. **Every required workflow on that tag.** They take some hours:

   ```sh
   for name in $(cd rust/deploy/release && python3 -B -c 'import release; print(*release.WORKFLOWS)'); do
     gh workflow run "$name" --ref aulora-2.0.0-rc.1
   done
   ```

8. **Publish:** `gh workflow run rust-release.yml --ref aulora-2.0.0-rc.1 -f publish=aulora-2.0.0-rc.1`. Look at the files of
   the run, and then agree.
9. **The first time it stops after the push of the images,** because GitHub makes new packages private. Make
   `aulora-server`, `aulora-tools` and `aulora-proxy` public, run the failed job again, and agree again.
10. **Install it like a stranger,** on a fresh machine, with `install.sh` from the page `server-beta` and
    `--set AULORA_UPDATE_CHANNEL=beta`. Without that setting it looks for a finished version, and there is none yet. Then
    go through [the checks for a first server](first-server-checks.md).

`2.0.0` goes the same way. It also needs all platforms and [the channels in the stores](#the-channels-in-the-stores). And
**after it is out**, somebody has to do what no workflow does:

- [ ] Upload the phones' packages to the stores. Nothing here does that yet
- [ ] Turn on [the guides for 2.0](../../apps/docs/README.md) on the website
- [ ] Lead people to 2.0 from the README of the repository and from the website's page for downloads. Both offer only
      1.x, and GitHub's "latest" stays 1.x too

## How it goes

```sh
gh workflow run rust-release.yml --ref <branch or tag>                      # a dry run
gh workflow run rust-release.yml --ref aulora-2.0.0 -f publish=aulora-2.0.0 # the real thing
```

| Job | What it does |
| --- | --- |
| `plan` | Decides whether this may go out, and says everything that stands against it |
| `web` | The web client, once for both processors |
| `images` | `server`, `tools` and `proxy` for amd64 and arm64, on machines of that kind, with an SBOM each |
| `programs` | `auloractl` for Linux, macOS and Windows |
| `inventory` | Compares the licence inventory, then writes the licence texts and an SBOM of our programs |
| `desktop`, `android`, `ios` | [Their places](#the-other-platforms) |
| `assemble` | Both processors in one image, the manifest, the filled-in scripts, checksums |
| `try` | Installs exactly these files on both processors |
| `packages` | Installs [the desktop packages](desktop-packages.md) over the newest 1.x app, on each system. Only if `desktop` is ready |
| `publish` | Waits for a person. Signs, pushes, says where it comes from, publishes |

A dry run signs the desktop apps with a key of its own, unless somebody ticks `signed`.
It ends before `publish` and keeps `release-files` and `release-images` for 30 days.

## Why nothing goes out by accident

1.x publishes when a higher version number is merged. This doesn't. All of these are needed:

1. somebody starts it on a **tag** `aulora-2.…` of a commit on `main`,
2. and **types that tag**,
3. **every workflow has passed on exactly that commit, by its own name**. Only `CI` runs there by itself, and the
   nightly "Rust tests" don't count. `plan` prints the command for each. Start them all once the tag exists,
4. the environment `rust-release` **has a reviewer**. GitHub makes a missing environment by itself and lets
   everything pass, so `plan` asks for the reviewer first,
5. that person **agrees**, after they have seen the files. Only then does a job see the signing key.

What is approved is what goes out. The digests of the images are known before anything is pushed, and
`publish` compares every file before and after GitHub had it.

A version such as `2.0.0-rc.1` is a preview. It may lack platforms, and no app finds it by itself. **Every server
with `AULORA_UPDATE_CHANNEL=beta` is offered it**, also one that took this setting along from 1.x. The first version
without an ending needs all platforms, because [2.0 goes out for everyone at once](architecture.md).

If `publish` fails halfway, **run that job again** ("Re-run failed jobs"), and approve it again. The release stays a
draft until everything is there. If the version is public already and only a feed is missing, the job compares its
files with the approved ones and goes on with the feeds. It changes nothing in a public version, and it refuses when a
newer one is out. Don't start the whole workflow again: that refuses a version that is out. GitHub keeps the approved
files for 30 days.

## Tags

A release of 2.x has the tag **`aulora-2.0.0`**, a preview `aulora-2.0.0-rc.1`. **No tag in this repository may ever
begin with `v2`, not even for a preview.** The installers of 1.x take the highest tag `vX.Y.Z`. Its servers take one
from GitHub whenever they can't read `latest.json` for a moment, and with automatic updates they would build it
onto a live server.

The workflow refuses every tag that begins with `v`, and refuses to publish while a `v2` exists.
[A test](../../rust/deploy/release/test_old_installers.py) runs the installers and the updater of the published 1.x
releases against tags of 2.x.

## Where servers and apps look

| Who | Address |
| --- | --- |
| Servers of 2.x | `releases/download/server-stable/aulora-server.json` |
| Those with `AULORA_UPDATE_CHANNEL=beta` | `releases/download/server-beta/aulora-server.json` |
| Whoever sets up a server | The page `releases/tag/server-stable`, or `server-beta` for a preview. It has `install.sh` and `install.ps1` |
| Desktop apps of 2.x | `releases/download/apps-stable/latest.json` |
| Whoever wants an app | The page `releases/tag/apps-stable` |
| Servers of 1.x and all other desktop apps of 1.x | `releases/latest/download/latest.json` |

**A release of 2.x is never GitHub's "latest", a final one neither.** Otherwise every desktop app of 1.x would be
offered 2.0, although its server may still run 1.x, and 2.0 can't talk to that. `publish` passes
`--latest=false` everywhere, stops if the latest release isn't one of 1.x, and looks again at the end.

`publish` keeps `apps-stable` and `server-stable` up to date, only for final versions **and in this order**, so that no
server asks for an app that isn't there. It goes on to the servers only once the feed, the page and
every package can be fetched. `server-beta` gets every version, final ones too, so it always has the newest. **All three names are
built into programs that are out. Never rename or delete them.** Until 2.0.0 the page `apps-stable` doesn't exist. Only
people whose server runs a preview are sent there before.

### So that 1.x goes on undisturbed

None of this has to happen before 2.0. It is for the servers and apps that run 1.x now:

- **No release, tag or image of 1.x is deleted or moved.** Older versions update through them.
- **A later release of 1.x is marked as the latest,** as before.
- **The stores keep 1.x in its channels** as long as there are servers of 1.x. A build in TestFlight ends after 90 days,
  so it has to be uploaded again before that.

## What a person with 1.x sees

**This needs 1.9.2, which isn't out, and 2.0 doesn't wait for it.** Without it, somebody with a 1.x app installs 2.0 by
hand from the page `apps-stable`, signs in again and may lose messages that they never sent.
[Beside Aulora 2](../releases.md#beside-aulora-2) is the contract with 1.9.2. In short:

**While the server moves** it requires 2.0.0 but still runs 1.x. Apps from 1.9.2 on say "This server is moving" and
offer nothing. If the move is called off, nobody has the wrong app.

**Once it has moved**, it says that it is a 2.x, and each app asks for the update. People can export unsent messages
there.

| System | From 1.9.2 on | Before 1.9.2 |
| --- | --- | --- |
| Mac, Windows, AppImage | "Update now" fetches 2.0 from `apps-stable`, restarts, and the workspaces are there. If it fails, "Get Aulora 2" opens the page | "Update now" brings the newest 1.x. The same screen comes again, and then as on the left |
| Debian package | The same, after the system's question for a password | The same |
| Android, iPhone, iPad | "Get Aulora 2" opens the page, and from there the channel of 2.x | "Open store" brings the newest 1.x, and then as on the left |
| Browser | "Reload to update" loads the 2.0 page, because it has the same address | The same |

Everybody signs in again. 2.0 finds the saved workspaces by itself. **Workspaces that haven't moved open only in a
browser from then on**, which 1.9.2 says before the update.

A server with a preview such as `2.0.0-rc.1` sends people to `apps-stable` too. Before 2.0.0 that page doesn't exist,
so give testers their app yourself.

## The channels in the stores

Phones don't ask our feed. **Whatever goes into a channel reaches everyone in it**, mostly by itself. If 2.0 goes into
the channels of 1.x, people whose server hasn't moved are locked out. So these are variables of the repository:

| Variable | What it is |
| --- | --- |
| `AULORA_ANDROID_TRACK` | The track on Google Play that gets 2.x. That of 1.x is `PLAY_TRACK` |
| `AULORA_ANDROID_PAGE` | Where people join it. It goes onto the page |
| `AULORA_IOS_GROUP` | The group in TestFlight that gets 2.x |
| `AULORA_IOS_PAGE` | Its invitation. It goes onto the page |
| `STORES_SERVE_2` | `true` says that the old channels are for 2.x now. 1.x then sends nothing there any more |

A final version needs the first four, and the run shows them to whoever approves it. If one of them is a channel of
1.x, it also needs `STORES_SERVE_2=true`.

The upload itself is part of the Android and iOS work: a job after `publish` that reads these variables. **Version
codes and build numbers have to be above every one that 1.x will still use**, because Google Play gives a phone the highest
one that it may have. 1.x counts its workflow runs, so begin at 1000000.

The APK of the release is no way out for people who have the app from Google Play: Google signs that one with another key,
so they would have to uninstall it first, and lose what 1.9.2 kept for 2.0.

## The other platforms

[`parts.json`](../../rust/deploy/release/parts.json) names the files that each platform brings. Its worker

1. replaces the job in `rust-release-<name>.yml`, which uploads them as the artifact `part-<name>`. For the desktop that
   is done, but it hasn't run with the real identities yet,
2. signs them as 1.x did, so that apps update in place. What [desktop packages](desktop-packages.md) and
   [those for phones](phone-packages.md) need,
3. sets `"ready": true`, tries it with a signed dry run, and sets it back if that fails. While it is set, a missing or an
   extra file stops the release.

The web client has no artifact of its own. The job `web` builds it once, by the stage `web` of the
[Dockerfile](../../rust/deploy/Dockerfile), and both processors' images `proxy` contain exactly those files.

## Notes for a version

`docs/release-notes-aulora-2.0.0.md` has to be there before the tag. It becomes the text of the release and what
owners read before they update.

## What only the owner can provide

**On GitHub**

- [ ] The environment `rust-release` with yourself as required reviewer, and tags `aulora-*` as the only refs
- [ ] A key: `auloractl release new-key`, with the program from [a dry run](#the-first-release-step-by-step). The
      private half goes into that environment as the secret `AULORA_RELEASE_PRIVATE_KEY`, and a copy somewhere offline. The public half goes into the repository
      variable `AULORA_RELEASE_KEYS`. **Whoever loses the private half can't update any server again** except by
      hand, so put a second public key there from the start, with its private half offline
- [ ] After the first push: make the packages `aulora-server`, `aulora-tools` and `aulora-proxy` public.
      GitHub makes them private, and `publish` stops until they aren't
- [ ] A rule that nobody but you may create or move tags `aulora-*`
- [ ] A rule that **nobody at all** may create tags `v2*` to `v9*`
- [ ] The environment `release-signing` allows only `main`. The platforms need it for tags `aulora-*` too

**Names and accounts**

- [ ] That these three names on ghcr.io and the releases `server-stable`, `server-beta` and `apps-stable` are the right ones.
      1.x has other names on ghcr.io, so its images aren't touched
- [ ] Channels for 2.x in the stores: a second group in TestFlight with an invitation, a second closed test on
      Google Play with a group of testers, and [their variables](#the-channels-in-the-stores)
- [ ] For people on servers of 1.x: a new 1.x build in TestFlight before the old one is 90 days old. Otherwise their
      app stops on every iPhone. Put the date into your calendar
- [ ] The Apple, Google and update keys of 1.x for the apps, as [listed there](../release-credentials.md)
- [ ] Whether `auloractl` for macOS is signed and notarized. Fetched by `install.sh` it runs without

**Decisions**

- [ ] The programs for transcripts and for bots, which are still open. The transcriber and the push relay of a 2.0 server
      are the images of 1.9.1, and no release of 2.x builds them
- [ ] The licences of what our images contain beside our own programs: BusyBox in `proxy` and Debian's
      packages in `tools` are under the GPL, which asks for an offer of their source. 1.x ships such images
      too, and nobody has reviewed it
- [ ] [The evidence that needs you](execution.md#owner-evidence): real devices, accounts and screen readers
