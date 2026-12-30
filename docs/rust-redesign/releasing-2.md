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
   on GitHub: on 28 December 2026 there was no environment `rust-release` and no rule for tags, and `release-signing`
   allowed only `main` and asked nobody. The public halves go into [a file](../../rust/deploy/release/keys.txt), and that
   gets onto `main` before the tag.
3. **The platforms.** A dry run builds only what is `"ready": true` in [`parts.json`](../../rust/deploy/release/parts.json).
   So set that first, for each one that you want to try. It publishes nothing by itself. Then
   `gh workflow run rust-release.yml --ref main -f signed=true` signs with the real identities. It refuses as long as
   `release-signing` asks nobody. Set `ready` back if it fails.
4. **What we ship of others.** Before each release, [look for newer versions](#before-each-release-what-is-behind).
5. **The offer of the source.** The owner reads [it](../../rust/deploy/licenses/source-offer.txt), fills in an address and removes
   the first line, and that gets onto `main`. It is in every image and in the AppImage, so it can't be done after the tag.
6. **The notes,** as `docs/release-notes-aulora-2.0.0-rc.1.md`. [A draft](../release-notes-2.0-draft.md) is there.
7. **The recordings.** `rust-shell.yml` is red until [they are made again](../../rust/m0b/README.md#recording-when-a-group-of-milestones-has-settled),
   and no release goes out while it is. Make them last: a change of any app, crate, server or lock file makes them old.
8. **The tag,** on the commit of `main` with the recordings:
   `git tag aulora-2.0.0-rc.1 <commit> && git push origin aulora-2.0.0-rc.1`. Never one that [begins with `v2`](#tags).
9. **Every required workflow on that tag.** They take some hours:

   ```sh
   for name in $(cd rust/deploy/release && python3 -B -c 'import release; print(*release.WORKFLOWS)'); do
     gh workflow run "$name" --ref aulora-2.0.0-rc.1
   done
   ```

10. **Publish,** look at the files of the run, and then agree:

   ```sh
   gh workflow run rust-release.yml --ref aulora-2.0.0-rc.1 -f publish=aulora-2.0.0-rc.1 \
     -f new-packages='proxy push server speech tools'
   ```

   The last line is needed until the first version is out. ghcr.io refuses to talk about a package that was never there,
   just as it does about one that can't be read for a moment. So you say which ones are new. Look at your profile under
   *Packages* first, and **name only those that aren't there.**

   **If you give this version up** after its images were pushed, their packages stay. The next one then needs
   `-f new-packages=none`, or only the names that are still missing. Give it a new number, such as `aulora-2.0.0-rc.2`:
   no image is ever replaced.
11. **The first time it stops after the push of the images,** because GitHub makes new packages private. Make
   all five public: `aulora-server`, `aulora-tools`, `aulora-proxy`, `aulora-push` and `aulora-speech`. Then run the failed
   job again. It doesn't ask once more.
12. **Install it like a stranger,** on a fresh machine, with `install.sh` from the page `server-beta` and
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
| `images` | `server`, `tools`, `proxy`, `push` and `speech` for amd64 and arm64, on machines of that kind, with an SBOM each and [the list of their packages](../../rust/deploy/release/sources.py) with the place of each source |
| `sources` | [Gets the sources](../../rust/deploy/release/collect.py) of everything in the images under the GPL or LGPL, about 900 MB. If one can't be found, nothing becomes public, a preview neither. A dry run only says so |
| `programs` | `auloractl` for Linux, macOS and Windows |
| `inventory` | Compares the licence inventory, then writes the licence texts and an SBOM of our programs |
| `desktop`, `android`, `ios` | [Their places](#the-other-platforms) |
| `assemble` | Both processors in one image, the manifest, the filled-in scripts, checksums |
| `try` | Installs exactly these files on both processors |
| `packages` | Installs [the desktop packages](desktop-packages.md) on systems that never had Aulora, and starts the app. Only if `desktop` is ready. That the newest 1.x app can replace itself with them is tried too, and only warns |
| `sign` | Waits for a person. Signs the manifest with [`release.py`](../../rust/deploy/release/release.py) and the `openssl` of the machine. Only this job has the key, it runs no program that the same run has built, and it can change nothing on GitHub |
| `signed` | Checks the signature with the public keys: once with `openssl`, and once with the new `auloractl`, as servers will |
| `publish` | Has the rights to publish, and no key. Checks the signature again, pushes, says where it comes from, publishes |

The job `android` does the same with the APK on two emulators, and `rust-ios.yml` starts the app on an empty simulator.
**The signed package for iPhones is installed by no workflow**, because that needs a real one.

If an app is built without calls, the summary of the run begins with that, and so do the text of the release and the page
for apps. The desktop has them if `FEATURES` in `rust-release-desktop.yml` names `calls`, and the phones if the
repository's variable `AULORA_RELEASE_CALLS` is `true`.

**Which workflows have to pass first** is in `WORKFLOWS` in [`release.py`](../../rust/deploy/release/release.py), and
`NOT_ASKED_FOR` says why the others don't. A test wants each new one in one of the two. Calls have to pass also if the
apps of this version are built without them. `rust-release-desktop.yml` is there because only a run of its own lets an
installed app become the next version.

A dry run signs the desktop apps with a key of its own, unless somebody ticks `signed`.
It ends before `sign` and keeps `release-files` and `release-images` for 30 days. That `auloractl` believes what
`release.py` signs is tried in every dry run, by `try` and with a key of that job.

## Why nothing goes out by accident

1.x publishes when a higher version number is merged. This doesn't. All of these are needed:

1. somebody starts it on a **tag** `aulora-2.…` of a commit on `main`,
2. and **types that tag**,
3. **every workflow has passed on exactly that commit, by its own name**. Only `CI` runs there by itself, and the
   nightly "Rust tests" don't count, nor does a run with only a part of the tests, or one of a pull request. `plan` prints the command for each. Start them all once the tag exists,
4. the environments `rust-release` and `release-signing` **have a reviewer**. GitHub makes a missing environment by itself
   and lets everything pass, so `plan` asks for the reviewers first,
5. that person **agrees**, after they have seen the files. Only then does a job see the signing key, and only after that
   and a check of the signature does another one get the rights to publish.

What is approved is what goes out. The digests of the images are known before anything is pushed, and
`publish` compares every file with what GitHub gives back, before the draft becomes public. It never uploads to a
version that is public, and never pushes over another image. If the registry doesn't say clearly that a tag is free,
it stops. Only for a package that `new-packages` names does it take a refusal for "not there yet". Until the first
version is out, `plan` wants an answer there, and `none` is one. An image that joins later needs its name there once too.

**The keys that servers trust are only in [`keys.txt`](../../rust/deploy/release/keys.txt),** and in no setting on GitHub,
where nobody would see one more. `plan` hands them to every job, and its summary shows them, with a mark on each that is
new or gone since the last version. **Look at that before you agree.** While the file has no key, nothing is published.
Since the keys live there, `main` should take a change only after a review: *Rules → Rulesets → New branch ruleset*, with
*Require a pull request before merging* and one approval.

A version such as `2.0.0-rc.1` is a preview. It may lack platforms, and no app finds it by itself. **Every server
with `AULORA_UPDATE_CHANNEL=beta` is offered it**, also one that took this setting along from 1.x. The first version
without an ending needs all platforms, because [2.0 goes out for everyone at once](architecture.md).

If `publish` fails halfway, **run that job again** ("Re-run failed jobs"). It goes on with what was approved and signed, and
doesn't ask again. The release stays a
draft until everything is there. If the version is public already and only a feed is missing, the job compares its
files with the approved ones and goes on with the feeds. It changes nothing in a public version, and it refuses when a
newer final one is out. A newer preview is no hindrance: `server-beta` then stays with that. Don't start the whole workflow again: that refuses a version that is out. GitHub keeps the approved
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

**The manifest is read by programs that are older than it,** because an update doesn't replace `auloractl`. They leave
out a field that they don't know. If a release can't be installed without understanding something new, put a word for
it into `NEEDS` in [`release.py`](../../rust/deploy/release/release.py), and into `KNOWN` in
[`release.rs`](../../rust/crates/operator/src/release.rs). Whoever doesn't know the
word then says that a newer `auloractl` is needed.

**A release of 2.x is never GitHub's "latest", a final one neither.** Otherwise every desktop app of 1.x would be
offered 2.0, although its server may still run 1.x, and 2.0 can't talk to that. `publish` passes
`--latest=false` everywhere, stops if the latest release isn't one of 1.x, and looks again at the end.

`publish` keeps `apps-stable` and `server-stable` up to date, only for final versions **and in this order**, so that no
server asks for an app that isn't there. It goes on to the servers only once the feed, the page and
every package can be fetched. `server-beta` gets every version, final ones too, so it always has the newest. If a preview
of the next version is out already, a final one goes only to the other two. **All three names are
built into programs that are out. Never rename or delete them.** Until 2.0.0 the page `apps-stable` doesn't exist. Only
people whose server runs a preview are sent there before.

### So that 1.x goes on undisturbed

None of this has to happen before 2.0. It is for the servers and apps that run 1.x now:

- **No release, tag or image of 1.x is deleted or moved.** Older versions update through them.
- **A later release of 1.x is marked as the latest,** as before.
- **The stores keep 1.x in its channels** as long as there are servers of 1.x. A build in TestFlight ends after 90 days,
  so it has to be uploaded again before that.

## What a person with 1.x sees

**1.9.2 won't be published** (decided on 28 December 2026). So a 1.x app never leads anybody to 2.0. Whoever has one
installs 2.0 by hand from the page `apps-stable` and signs in at a server of 2.0. Messages that they never sent stay in
the old app's folder. Their old server and the old apps go on beside it.

A server with a preview such as `2.0.0-rc.1` sends people to `apps-stable` too. Before 2.0.0 that page doesn't exist,
so give testers their app yourself.

## The channels in the stores

Phones don't ask our feed. **Whatever goes into a channel reaches everyone in it**, mostly by itself. If 2.0 goes into
the channels of 1.x, people whose server hasn't moved are locked out. So these are variables of the repository:

| Variable | What it is |
| --- | --- |
| `AULORA_ANDROID_TRACK` | The track on Google Play that gets 2.x |
| `AULORA_1X_ANDROID_TRACK` | Every track that has a release of 1.x, with commas between them. In the Google Play Console, open Aulora and look at *Production* and at every kind of testing |
| `AULORA_ANDROID_PAGE` | Where people join that of 2.x. It goes onto the page |
| `AULORA_IOS_GROUP` | The ID of the group in TestFlight that gets 2.x. In App Store Connect, open Aulora, *TestFlight* and the group: it is the last part of the page's address |
| `AULORA_1X_IOS_GROUP` | The IDs of all groups that have a build of 1.x, with commas between them. A name isn't enough, and an invitation neither: one group can have several |
| `AULORA_IOS_PAGE` | The invitation to that of 2.x. It goes onto the page |

A final version needs all six, and the run shows them to whoever approves it. **If nobody has said where 1.x is, it
refuses,** because it can't look that up. Is 1.x in none, write `none`. It refuses a channel of 1.x, also the track in
`PLAY_TRACK`, to which 1.x is uploaded, and nothing changes that. So `none` can't stand beside a `PLAY_TRACK`. While
1.x is in any track, it refuses `production` too: Google Play gives that to everybody in a test as well.

The upload itself is part of the Android and iOS work: a job after `publish` that reads these variables. **Version
codes and build numbers have to be above every one that 1.x will still use**, because Google Play gives a phone the highest
one that it may have. 1.x counts its workflow runs, so begin at 1000000.

The APK of the release is no way out for people who have the app from Google Play: Google signs that one with another key,
so they would have to uninstall it first.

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

## Before each release: what is behind

```sh
python3 -B rust/deploy/release/behind.py
```

It names each image that we ship and that has a newer version of the same line, and each package of the transcriber with
a known hole. It changes nothing.

- **An image:** put the new name and digest into `rust/deploy/Dockerfile`, `compose.yaml` and `compose.coolify.yaml`, and
  replace the old digest wherever else `git grep` finds it under `rust` and `.github`. `rust/m0b`, `rust/m0c` and
  `rust/checkpoint_b` keep theirs, because their recordings were made with it. Postgres stays at 17.
- **nginx or Node:** the build stops until the licence texts of their new packages are there. The top of
  [`collect.py`](../../rust/deploy/release/collect.py) says how to get them. Delete those that no image has any more.
- **The transcriber:** change `rust/deploy/speech-requirements.in`, and make the lock with the command at its top. A new
  numpy also needs a new entry in `BUNDLED` in `collect.py`.
- **Even the newest image can lag behind Alpine or Debian.** On 28 December 2026 nginx's had OpenSSL as it should be, and
  BusyBox and zlib one step behind. That goes away with its next image.

Then run `rust-deploy.yml`. The lists in the images make themselves.

## Notes for a version

`docs/release-notes-aulora-2.0.0.md` has to be there before the tag. It becomes the text of the release and what
owners read before they update. [The draft](../release-notes-2.0-draft.md) says at its top what has to be looked at again.

## What only the owner can provide

**On GitHub**

Everything begins at the repository, under **Settings**.

- [ ] **The environment that asks you.** *Environments → New environment*, name it `rust-release`, *Configure environment*.
      1. Tick *Required reviewers*, and choose yourself. Leave *Prevent self-review* off, because you start the run too.
      2. Untick *Allow administrators to bypass configured protection rules*, and press *Save protection rules*.
      3. Under *Deployment branches and tags*, choose *Selected branches and tags*, then *Add deployment branch or tag
         rule*. As *Ref type* choose **Tag**, enter `aulora-*`, and press *Add rule*. Nothing else may be in that list.
- [ ] **The key.** On your own computer, run `auloractl release new-key` twice, with the program from
      [a dry run](#the-first-release-step-by-step). The second key is the spare one.
      1. In the environment `rust-release`: *Environment secrets → Add environment secret*, with the name
         `AULORA_RELEASE_PRIVATE_KEY` and the first private half. Never as a secret of the repository, where every workflow
         could read it.
      2. Put both public halves into [`keys.txt`](../../rust/deploy/release/keys.txt), one in each line, with a pull
         request. **Only the lines that begin with `AULORA_RELEASE_PUBLIC_KEY`, and only what follows the `=`.** `plan`
         refuses anything but different public keys, at least two, because nobody would notice a mistake in the spare one
         before it is needed.
      3. Put both private halves somewhere offline. **Whoever loses them can't update any server again** except by hand.
- [ ] **The tags of 2.x are yours.** *Rules → Rulesets → New ruleset → New tag ruleset*.
      1. Name it "Releases of 2.x", and set *Enforcement status* to **Active**.
      2. *Add bypass → Repository admin → Add selected*. Every admin may then make these tags, so look at who is one.
      3. *Target tags → Add target → Include by pattern*, enter `aulora-*`, *Add inclusion pattern*.
      4. Tick *Restrict creations*, *Restrict updates* and *Restrict deletions*, then *Create*.
- [ ] **Nobody makes a tag `v2`.** Another tag ruleset, "Never v2", also **Active**, with **nothing** in the bypass list. The
      pattern is `v[2-9]*`. Tick *Restrict creations* and *Restrict updates*, then *Create*. Releases of 1.x go on as before.
- [ ] **The identities of the apps.** *Environments → release-signing → Deployment branches and tags → Add deployment branch
      or tag rule*, **Tag**, `aulora-*`. It allows only `main` now, which is enough for a signed dry run and not for a release.
      Then tick *Required reviewers* there too, choose yourself, and *Save protection rules*. Its keys sign for every app, and
      without a reviewer any run on `main` gets them. So `plan` refuses a release and a signed dry run without one. A
      release then waits for you twice, and one of 1.x waits too
- [ ] **After the first push of the images:** open your profile, *Packages*, and then each of `aulora-server`,
      `aulora-tools`, `aulora-proxy`, `aulora-push` and `aulora-speech`: *Package settings → Change visibility → Public*. GitHub
      makes them private, and `publish` stops until they aren't. A public package can't be made private again

This shows whether it is right, and changes nothing. The first two lines have to name a reviewer, and the third only `aulora-*`:

```sh
gh api repos/chark1es/Aulora/environments/rust-release --jq '.protection_rules'
gh api repos/chark1es/Aulora/environments/release-signing --jq '.protection_rules'
gh api repos/chark1es/Aulora/environments/rust-release/deployment-branch-policies --jq '.branch_policies[] | .type + " " + .name'
gh api repos/chark1es/Aulora/rulesets --jq '.[] | .target + " " + .name + " " + .enforcement'
gh variable list
```

**Names and accounts**

- [ ] That these five names on ghcr.io and the releases `server-stable`, `server-beta` and `apps-stable` are the right ones.
      1.x has other names on ghcr.io, so its images aren't touched
- [ ] Channels for 2.x in the stores: a second group in TestFlight with an invitation, a second closed test on
      Google Play with a group of testers, and [their variables](#the-channels-in-the-stores). Two of those say where 1.x is,
      and only you can look that up
- [ ] For people on servers of 1.x: a new 1.x build in TestFlight before the old one is 90 days old. Otherwise their
      app stops on every iPhone. Put the date into your calendar
- [ ] The Apple, Google and update keys of 1.x for the apps, as [listed there](../release-credentials.md)
- [ ] Whether `auloractl` for macOS is signed and notarized. Fetched by `install.sh` it runs without

**Decisions**

- [ ] The program for bots, which is still open
- [ ] **Read [the offer to send people the source](../../rust/deploy/licenses/source-offer.txt)** of what our images
      contain under the GPL, such as BusyBox and Debian's packages. It is a draft, and it binds you for three years. Fill in
      an address and remove the first line. No release goes out before that. Each release has a copy of these sources as
      `aulora-sources-….tar`. Keep it for as long as the offer holds, so for three years after the version was last given out
- [ ] [The evidence that needs you](execution.md#owner-evidence): real devices, accounts and screen readers
