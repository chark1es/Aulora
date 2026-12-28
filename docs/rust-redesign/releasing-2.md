# Releasing 2.0

For whoever publishes. [`rust-release.yml`](../../.github/workflows/rust-release.yml) builds everything
that belongs to a release of 2.x. 1.x goes on with [its own](../releasing.md).

**Nothing has been published with this yet, and it has never run.** The owner decides when it does.

## How it goes

```sh
gh workflow run rust-release.yml --ref <branch or tag>                      # a dry run
gh workflow run rust-release.yml --ref v2.0.0 -f publish=v2.0.0             # the real thing
```

| Job | What it does |
| --- | --- |
| `plan` | Decides whether this may go out, and says everything that stands against it |
| `images` | `server`, `tools` and `proxy` for amd64 and arm64, on machines of that kind, with an SBOM each |
| `programs` | `auloractl` for Linux, macOS and Windows |
| `inventory` | Compares the licence inventory, then writes the licence texts and an SBOM of our programs |
| `desktop`, `android`, `ios` | [Their places](#the-other-platforms) |
| `assemble` | Both processors in one image, the manifest, the filled-in scripts, checksums |
| `try` | Installs exactly these files on both processors |
| `publish` | Waits for a person. Signs, pushes, says where it comes from, publishes |

A dry run ends before `publish` and keeps `release-files` and `release-images` for 30 days.

## Why nothing goes out by accident

1.x publishes when a higher version number is merged. This doesn't. All of these are needed:

1. somebody starts it on a **tag** `v2.…` of a commit on `main`,
2. and **types that tag**,
3. **every workflow has passed on exactly that commit**. Those with path filters may not have run there:
   `plan` prints the command for each,
4. the environment `rust-release` **has a reviewer**. GitHub makes a missing environment by itself and lets
   everything pass, so `plan` asks for the reviewer first,
5. that person **agrees**, after they have seen the files. Only then does a job see the signing key.

What is approved is what goes out. The digests of the images are known before anything is pushed, and
`publish` compares every file before and after GitHub had it.

A version such as `2.0.0-rc.1` is a preview. It may lack platforms, and no server and no app finds it by
itself. For a test server set `AULORA_UPDATE_MANIFEST_URL` to its `aulora-server.json`. The first version
without an ending needs all platforms, because [2.0 goes out for everyone at once](architecture.md), and it
needs `RELEASE` in the import, the last release of 1.x.

If `publish` fails halfway, run that job again. The release stays a draft until everything is there.

## Where servers and apps look

| Who | Address | Why |
| --- | --- | --- |
| Servers of 2.x | `releases/download/server-stable/aulora-server.json` | An address of their own. `publish` replaces the file |
| Desktop apps of 1.x and 2.0 | `releases/latest/download/latest.json` | Built into the 1.x apps |
| Servers of 1.x | The same `latest.json`, its part `workspace` | It goes on naming the last 1.x release |

**1.x and 2.x share GitHub's "latest release".** Two things follow:

- Without the part `workspace`, every 1.x server would offer 2.0 as its next version, and fail at it.
  `release.py` writes that part and refuses to go on if it doesn't know the last 1.x release.
- **After 2.0, a security release of 1.x must not become the latest.** `release.yml` marks each of its
  releases so. Desktop apps would then find no update of 2.x. Change `--latest` there to `--latest=false`
  before the first 1.x release after 2.0, and add `workspace` to the newest `latest.json` by hand. Servers of
  2.x wouldn't mind, because of their own address.

## The other platforms

[`parts.json`](../../rust/deploy/release/parts.json) names the files that each platform brings. Its worker

1. replaces the job in `rust-release-<name>.yml`, which uploads them as the artifact `part-<name>`,
2. signs them as 1.x did, so that apps update in place,
3. sets `"ready": true`. From then on a missing or an extra file stops the release.

The web client has no artifact. It becomes part of the image `proxy`, in place of the two pages in
`/srv/aulora`. Its worker sets `ready` when that is so.

## Notes for a version

`docs/release-notes-v2.0.0.md` has to be there before the tag. It becomes the text of the release and what
owners read before they update.

## What only the owner can provide

**On GitHub**

- [ ] The environment `rust-release` with yourself as required reviewer, and tags `v2.*` as the only refs
- [ ] A key: `auloractl release new-key`. The private half goes into that environment as the secret
      `AULORA_RELEASE_PRIVATE_KEY`, and a copy somewhere offline. The public half goes into the repository
      variable `AULORA_RELEASE_KEYS`. **Whoever loses the private half can't update any server again** except by
      hand, so put a second public key there from the start, with its private half offline
- [ ] After the first push: make the packages `aulora-server`, `aulora-tools` and `aulora-proxy` public.
      GitHub makes them private, and `publish` stops until they aren't
- [ ] A rule that nobody but you may create or move tags `v*`
- [ ] The environment `release-signing` allows only `main`. The platforms need it for tags `v2.*` too

**Names and accounts**

- [ ] That these three names on ghcr.io and the release `server-stable` are the right ones
- [ ] The Apple, Google and update keys of 1.x for the apps, as [listed there](../release-credentials.md)
- [ ] Whether `auloractl` for macOS is signed and notarized. Fetched by `install.sh` it runs without

**Decisions**

- [ ] The version and commit of the last 1.x release, for `RELEASE` in the import
- [ ] The programs for transcripts and for bots, which are still open
- [ ] The licences of what our images contain beside our own programs: BusyBox in `proxy` and Debian's
      packages in `tools` are under the GPL, which asks for an offer of their source. 1.x ships such images
      too, and nobody has reviewed it
- [ ] [The evidence that needs you](execution.md#owner-evidence): real devices, accounts and screen readers
