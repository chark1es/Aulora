# Releasing 2.0

For whoever publishes. [`rust-release.yml`](../../.github/workflows/rust-release.yml) builds everything
that belongs to a release of 2.x. 1.x goes on with [its own](../releasing.md).

**Nothing has been published with this yet, and it has never run.** The owner decides when it does.

## How it goes

```sh
gh workflow run rust-release.yml --ref <branch or tag>                      # a dry run
gh workflow run rust-release.yml --ref aulora-2.0.0 -f publish=aulora-2.0.0 # the real thing
```

| Job | What it does |
| --- | --- |
| `plan` | Decides whether this may go out, and says everything that stands against it |
| `images` | `server`, `tools` and `proxy` for amd64 and arm64, on machines of that kind, with an SBOM each |
| `sources` | Fetches [the source of the packages in the images](#the-source-of-the-packages-in-the-images) and packs one file |
| `programs` | `auloractl` for Linux, macOS and Windows |
| `inventory` | Compares the licence inventory, then writes the licence texts and an SBOM of our programs |
| `desktop`, `android`, `ios` | [Their places](#the-other-platforms) |
| `assemble` | Both processors in one image, the manifest, the filled-in scripts, checksums |
| `try` | Installs exactly these files on both processors |
| `packages` | Lets a real 1.x app replace itself with [the desktop packages](desktop-packages.md), on each system |
| `publish` | Waits for a person. Signs, pushes, says where it comes from, publishes |

A dry run ends before `publish` and keeps `release-files` and `release-images` for 30 days.

## Why nothing goes out by accident

1.x publishes when a higher version number is merged. This doesn't. All of these are needed:

1. somebody starts it on a **tag** `aulora-2.…` of a commit on `main`,
2. and **types that tag**,
3. **every workflow has passed on exactly that commit**. Those with path filters may not have run there:
   `plan` prints the command for each,
4. the environment `rust-release` **has a reviewer**. GitHub makes a missing environment by itself and lets
   everything pass, so `plan` asks for the reviewer first,
5. that person **agrees**, after they have seen the files. Only then does a job see the signing key,
6. the owner **has agreed to publish the source** of what the images contain, with the variable
   `AULORA_IMAGE_SOURCES=publish`. Until then that file doesn't leave the machine that packs it.

What is approved is what goes out. The digests of the images are known before anything is pushed, and
`publish` compares every file before and after GitHub had it.

A version such as `2.0.0-rc.1` is a preview. It may lack platforms, and no server and no app finds it by
itself. For a test server set `AULORA_UPDATE_MANIFEST_URL` to its `aulora-server.json`. The first version
without an ending needs all platforms, because [2.0 goes out for everyone at once](architecture.md), and it
needs `RELEASE` in the import, the last release of 1.x.

If `publish` fails halfway, run that job again. The release stays a draft until everything is there.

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
| Desktop apps of 2.x, and those of 1.9.2 whose server requires 2.0.0 | `releases/download/apps-stable/latest.json` |
| People, sent by 1.9.2 or by a moved server | The page `releases/tag/apps-stable` |
| Servers of 1.x and all other desktop apps of 1.x | `releases/latest/download/latest.json` |

**A release of 2.x is never GitHub's "latest", a final one neither.** Otherwise every desktop app of 1.x would be
offered 2.0, although its server may still run 1.x, and 2.0 can't talk to that. `publish` passes
`--latest=false` everywhere, stops if the latest release isn't one of 1.x, and looks again at the end.

`publish` keeps `apps-stable` and `server-stable` up to date, only for final versions **and in this order**: a 1.9.2 app
leads people to the apps as soon as its server says that it is a 2.x. It goes on to the servers only once the feed, the page and
every package can be fetched. **Both names are
built into programs that are out. Never rename or delete them.** Until 2.0.0 the page `apps-stable` doesn't exist. Only
people whose server runs a preview are sent there before.

### Conditions for 1.x

- **1.9.2 stays available to everybody**, with `rollout` 100 or without it. Older desktop apps reach 2.0 only through it.
- **Every later release of 1.x keeps that code**, and is marked as the latest as before.
- **No release, tag or image of 1.x is deleted or moved.** Older versions update through them.
- **The stores keep offering 1.9.2 or newer in the channels of 1.x**, as long as there are servers of 1.x. A build in
  TestFlight ends after 90 days, so it has to be uploaded again before that.

## What a person sees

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

1. replaces the job in `rust-release-<name>.yml`, which uploads them as the artifact `part-<name>`,
2. signs them as 1.x did, so that apps update in place. [What desktop packages need](desktop-packages.md),
3. sets `"ready": true`. From then on a missing or an extra file stops the release.

The web client has no artifact of its own. The job `web` builds it once, by the stage `web` of the
[Dockerfile](../../rust/deploy/Dockerfile), and both processors' images `proxy` contain exactly those files.

## The source of the packages in the images

The images contain packages of Debian, Alpine, PostgreSQL and nginx. Some are under the GPL or the LGPL, such as
glibc in all but `proxy` and BusyBox there, and whoever hands them out has to hand out their source. So each release has
`aulora-sources-<version>.tar` beside its images, with the unchanged source of **every** package, their patches and
build scripts, a manifest and checksums. That is about 600 MB, and GitHub takes 2 GB in one file. Nearly half of it
belongs to `aulora-transcriber`, an image of 1.x that the Compose files of 2.x name.

[`sources.lock.json`](../../rust/deploy/release/sources.lock.json) names each package with its licence and every file
of its source with a checksum and its addresses. [`sources.py`](../../rust/deploy/release/sources.py) works with it:

| When | What happens |
| --- | --- |
| At each pull request | `rust-deploy` compares the lock with the images that it built. A package without a known licence or without a source stops it, and so does a program that belongs to no package. Nothing is downloaded |
| Started by hand | The job `sources` there also fetches everything, and keeps nothing |
| In a release | `sources` fetches and packs it, `images` compares both processors, and `assemble` looks into the file again. One missing file stops the release |

**After another base image in the Dockerfile**, run this on any computer, read the changes and commit them. It reads
the lists of packages of both processors from the registry and starts no container:

```sh
python3 rust/deploy/release/sources.py lock
```

It also writes the lists in `rust/deploy/licenses`, which each image has as `/licenses/packages.txt`. It also
knows by name which packages `tools` takes from the image of Postgres (`COLLECTED`). If it says that
nobody knows a licence, read the package's copyright file and add the licence to `READ` in `sources.py`.

Debian's snapshot archive and PostgreSQL's keep every version. Alpine's patches come from its Git by commit, and its
mirror of the original archives keeps them as long as that version of Alpine is supported. **So don't delete the
file of an old release** as long as somebody can still fetch its images.

**The images of 1.x** have a lock and a script of their own, [`sources_1x.py`](../../rust/deploy/release/sources_1x.py).
It is only prepared: no workflow runs it, and nothing of it is published. `lock 1.9.2 <commit>` reads the images of
a version that is built and has no tag yet. If it stops, an image has a program that nobody has looked into.

The images of others that the Compose files name, such as Postgres, MinIO, LiveKit and coturn, aren't handed out by us.
Each operator gets them from their publishers.

## Notes for a version

`docs/release-notes-aulora-2.0.0.md` has to be there before the tag. It becomes the text of the release and what
owners read before they update.

## What only the owner can provide

**On GitHub**

- [ ] The environment `rust-release` with yourself as required reviewer, and tags `aulora-*` as the only refs
- [ ] A key: `auloractl release new-key`. The private half goes into that environment as the secret
      `AULORA_RELEASE_PRIVATE_KEY`, and a copy somewhere offline. The public half goes into the repository
      variable `AULORA_RELEASE_KEYS`. **Whoever loses the private half can't update any server again** except by
      hand, so put a second public key there from the start, with its private half offline
- [ ] After the first push: make the packages `aulora-server`, `aulora-tools` and `aulora-proxy` public.
      GitHub makes them private, and `publish` stops until they aren't
- [ ] A rule that nobody but you may create or move tags `aulora-*`
- [ ] A rule that **nobody at all** may create tags `v2*` to `v9*`
- [ ] The environment `release-signing` allows only `main`. The platforms need it for tags `aulora-*` too

**Names and accounts**

- [ ] That these three names on ghcr.io and the releases `server-stable` and `apps-stable` are the right ones.
      1.x has other names on ghcr.io, so its images aren't touched
- [ ] Channels for 2.x in the stores: a second group in TestFlight with an invitation, a second closed test on
      Google Play with a group of testers, and [their variables](#the-channels-in-the-stores)
- [ ] **A new 1.x build in TestFlight before the old one is 90 days old**, for as long as there are servers of 1.x.
      Otherwise the app stops on every iPhone, and nobody there can get to 2.0. Put the date into your calendar
- [ ] The Apple, Google and update keys of 1.x for the apps, as [listed there](../release-credentials.md)
- [ ] Whether `auloractl` for macOS is signed and notarized. Fetched by `install.sh` it runs without

**Decisions**

- [ ] The version and commit of the last 1.x release, for `RELEASE` in the import
- [ ] The programs for transcripts and for bots, which are still open
- [ ] Whether [the source of the packages in our images](#the-source-of-the-packages-in-the-images) goes out with
      each release, as the GPL and the LGPL ask. If yes, set the variable `AULORA_IMAGE_SOURCES` to `publish`. Nothing
      is published before. 1.x ships such images too, and nobody has reviewed it
- [ ] [The evidence that needs you](execution.md#owner-evidence): real devices, accounts and screen readers
