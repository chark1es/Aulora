"""What the release workflow does beside building: it decides whether a release may
go out, puts the images of both processors together, lists what is inside, and
writes the files that people download. It never publishes anything.

    release.py plan                       may this go out? For GITHUB_OUTPUT
    release.py crates <package> <out>     licence texts and SBOM of a program
    release.py licences <package> <file>  the same texts as data, for a page that shows them
    release.py images <archives> <out>    one image for both processors
    release.py assemble <in> <out>        every file of the release
    release.py sums <folder> [--check]    SHA256SUMS
    release.py sign <file>                signs it with AULORA_RELEASE_PRIVATE_KEY
    release.py verify <file>              looks at that with the public keys that `plan` handed on
    release.py back <ours> <back>         whether GitHub gave back exactly our files
    release.py out <tag>                  is it public already? For GITHUB_OUTPUT
    release.py same <approved> <public>   whether a public version is the approved one

docs/rust-redesign/releasing-2.md explains the whole.
"""
import base64
import binascii
import hashlib
import html
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
RUST = HERE.parent.parent
ROOT = RUST.parent
IMAGES = ("proxy", "push", "server", "speech", "tools")
ARCHES = ("amd64", "arm64")
PROGRAMS = (
    "auloractl-linux-aarch64",
    "auloractl-linux-x86_64",
    "auloractl-macos-aarch64",
    "auloractl-macos-x86_64",
    "auloractl-windows-x86_64.exe",
)
# Each must have passed on exactly the commit that is released.
WORKFLOWS = (
    "ci.yml",
    "rust-android.yml",
    "rust-android-calls.yml",
    "rust-crypto.yml",
    "rust-deploy.yml",
    "rust-files.yml",
    "rust-import.yml",
    "rust-ios.yml",
    "rust-ios-calls.yml",
    "rust-ios-server.yml",
    "rust-legacy.yml",
    "rust-media.yml",
    # The server draws the pages of PDFs with what this tries.
    "rust-pdf-pages.yml",
    # Only a run of its own lets an installed app become the next version. The one inside of a
    # release builds the packages and leaves that out.
    "rust-release-desktop.yml",
    "rust-shell.yml",
    "rust-storage-web.yml",
    "rust-web-call.yml",
    "rust-web.yml",
)
# The others that begin with rust-, and why a release doesn't ask for them. A test wants each new
# one in one of the two lists.
NOT_ASKED_FOR = {
    "rust-devices.yml": "it measures",
    "rust-files-fuzz.yml": "it looks for the unknown by chance, twice a week",
    "rust-frames.yml": "it measures",
    "rust-import-scale.yml": "it measures",
    "rust-pdf-deep.yml": "it looks for the unknown by chance, every week",
    "rust-quick.yml": "its jobs are those of the workflows above",
    "rust-recordings.yml": "it makes what rust-shell.yml compares with",
    "rust-release-android.yml": "the release runs all of it",
    "rust-release-ios.yml": "the release runs all of it",
    "rust-release-packages.yml": "the release runs it with its own packages",
    "rust-release.yml": "it is the release",
    "rust-tests.yml": "its jobs are those of the workflows above, and it can leave some out",
    "rust-typing.yml": "it measures",
}
ENVIRONMENT = "rust-release"
# Its keys sign the apps. A signed dry run uses them too, before anybody agreed to a release.
SIGNING = "release-signing"
# The public keys that are built into every server. In no setting, where nobody sees a change.
KEYS = HERE / "keys.txt"
# Never "v": installers of 1.x take the highest tag vX.Y.Z, and its servers offer it.
TAG = "aulora-"
# Where the stores have 2.x, as variables of the repository. Never a channel of 1.x: it would
# bring 2.x to people whose server can't talk to it.
STORES = {
    "android": ("AULORA_ANDROID_PAGE", "AULORA_ANDROID_TRACK"),
    "ios": ("AULORA_IOS_PAGE", "AULORA_IOS_GROUP"),
}
# The invitation that is built into every 1.x app.
OLD_INVITATION = "https://testflight.apple.com/join/YUp4ugyv"
# Where 1.x is: the setting of 2.x that has to differ, the variable that says it, and how the
# owner finds out. Nobody else can.
OLD_STORES = {
    "android": (
        "AULORA_ANDROID_TRACK", "AULORA_1X_ANDROID_TRACK",
        "In the Google Play Console, open Aulora and look at Production and at every kind of testing. Write "
        "down each track that has a release of 1.x, such as alpha for the first closed test",
    ),
    "ios": (
        "AULORA_IOS_GROUP", "AULORA_1X_IOS_GROUP",
        "In App Store Connect, open Aulora, then TestFlight, and each group that has a build of 1.x. The ID is "
        "the last part of the page's address",
    ),
}
# The ID of a group in TestFlight. Two groups can have the same name, and one several invitations.
GROUP = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
# What a program contains beside crates. Pictures that the import draws have text.
ASSETS = {
    "aulora-backend": {"DM Sans": "crates/ui-gpui/assets/fonts/dmsans-OFL.txt"},
    # Rust links it into the two programs for Linux, so that they run on every system.
    "aulora-operator": {"musl 1.2.5, in the programs for Linux": "deploy/licenses/musl-1.2.5.txt"},
    "aulora-web": {
        "DM Sans": "crates/ui-gpui/assets/fonts/dmsans-OFL.txt",
        "Space Grotesk": "crates/ui-gpui/assets/fonts/spacegrotesk-OFL.txt",
    },
}
# The web client is a workspace of its own, its guest page a second program, and what runs
# beside the page is more of them.
WEB = {"aulora-web": ("aulora-web", "aulora-web-guest", "aulora-web-quiet",
                      "aulora-web-cover")}
# What tools write into the client's scripts, under a licence of theirs.
WRITTEN = {"aulora-web": [("wasm_split_cli_support", "0.2.5", "MIT OR Apache-2.0")]}
# Crates that come without the text, by their repository or their name. The texts are those
# of the repositories. For the last two there is none anywhere, only "MIT" and the authors.
HELD = {
    "https://github.com/leptos-rs/leptos": "leptos",
    "https://github.com/rs-tml/rstml": "rstml",
    "qrcodegen": "qrcodegen",
    "erased": "erased",
    "convert_case_extras": "convert_case_extras",
}
# What `auloractl` has to understand to install this version, in the words of KNOWN in release.rs.
# An older one that doesn't know a word says that a newer one is needed.
NEEDS = ()
# What `publish` adds to the approved files.
SIGNATURE = "aulora-server.json.sig"
VERSION = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?")
INDEX = "application/vnd.oci.image.index.v1+json"


class Refused(Exception):
    """Said without a trace, because it is no fault of this program."""


def parse(version):
    """Sorts as semver does, for the versions that are used here."""
    match = VERSION.fullmatch(version)
    if not match:
        raise Refused(f"{version!r} isn't a version such as 2.0.0 or 2.0.0-rc.1")
    before = match[4]
    parts = tuple(
        (0, int(part), "") if part.isdigit() else (1, 0, part)
        for part in (before or "").split(".")
        if part
    )
    # A version without an ending is newer than each of its previews.
    return (*map(int, match.groups()[:3]), before is None, parts)


def versions(tags):
    """Those of 2.x among all tags."""
    return [t for t in tags if t.startswith(TAG) and VERSION.fullmatch(t.removeprefix(TAG))]


def newer(tag, published):
    number = parse(tag.removeprefix(TAG))
    return sorted(t for t in published if t != tag and parse(t.removeprefix(TAG)) >= number)


def in_the_way(tag, published):
    """Newer versions that forbid this one. A preview of the next version doesn't stop a final
    one, because whoever takes only final versions never hears of it."""
    final = parse(tag.removeprefix(TAG))[3]
    return [t for t in newer(tag, published) if not final or parse(t.removeprefix(TAG))[3]]


def is_out(tag, published):
    """Whether an earlier attempt of `publish` already made this version public, so that only
    the feeds are left. And whether the feed for previews may have it: no feed ever goes back
    to an older version."""
    later = in_the_way(tag, published)
    if later:
        raise Refused(f"{', '.join(later)} is out by now, and versions only go up")
    return {"out": tag in published, "beta": not newer(tag, published)}


def strays(tags):
    """Tags that 1.x would take for its next version."""
    numbers = ((tag, VERSION.fullmatch(tag[1:])) for tag in tags if tag.startswith("v"))
    return sorted(tag for tag, number in numbers if number and int(number[1]) >= 2)


def read_parts():
    return json.loads((HERE / "parts.json").read_text())


# It is in every image, and beside the files of a release.
OFFER = HERE.parent / "licenses/source-offer.txt"
# How people call the apps.
APPS = {"desktop": "Mac, Windows and Linux", "android": "Android", "ios": "iPhone and iPad"}


def desktop_calls():
    """Whether the desktop has calls: as soon as our own libwebrtc is published."""
    sys.path.insert(0, str(RUST / "crates/media"))
    import webrtc
    return webrtc.features(webrtc.inventory()) != ""


def silent(parts, env):
    """The apps of this release that are built without calls. The switch of the phones is a
    variable of the repository."""
    phones = env.get("AULORA_RELEASE_CALLS") == "true"
    has = {"desktop": desktop_calls(), "android": phones, "ios": phones}
    return [APPS[name] for name in APPS if parts[name]["ready"] and not has[name]]


def no_calls(apps):
    """For whoever approves a release, and for whoever downloads it."""
    return f"**No calls in the apps for {', '.join(apps)}.** People can join calls in a browser."


def same_channel(text):
    """One name, however somebody wrote it."""
    return " ".join(text.split()).casefold()


def channels(stores, old):
    """What speaks against the channels of 2.x. Whoever is in one of 1.x would get 2.x by itself,
    also where the server hasn't moved. If nobody has said where 1.x is, that isn't known."""
    why, shared = [], []
    for name, (setting, before, how) in OLD_STORES.items():
        own = same_channel(stores.get(setting, ""))
        theirs = {same_channel(one) for one in old.get(before, "").split(",")} - {""}
        if not theirs:
            why.append(
                f"{before} is empty, so nobody knows whether {name} would reach people with 1.x. {how}. Put it "
                "into that variable, several with commas between them, or `none` if there is none"
            )
        if name == "ios":
            wrong = sorted(one for one in {own, *theirs} - {"", "none"} if not GROUP.fullmatch(one))
            if own == "none" or wrong:
                why.append(f"{setting} and {before} need the IDs of groups, and not {', '.join(wrong) or own}. {how}")
        # The setting that uploads 1.x says one more of its tracks, whatever the owner has found.
        uploads = same_channel(old.get("PLAY_TRACK", "")) if name == "android" else ""
        theirs |= {uploads} - {""}
        if "none" in theirs and len(theirs) > 1:
            theirs.remove("none")
            why.append(
                f"{before} says `none`, and all the same 1.x is in {', '.join(sorted(theirs))}"
                + (". PLAY_TRACK uploads it there. Name that track too, or delete PLAY_TRACK" if uploads else "")
            )
        # Google Play gives a phone the highest version of all tracks that it may have.
        if name == "android" and own == "production" and theirs - {"none"}:
            why.append("android would get 2.x in production, and people in every test of 1.x get that too")
        if own and own in theirs:
            shared.append(name)
    code = lambda url: url.strip().partition("?")[0].rstrip("/").rpartition("/")[2]
    if "ios" not in shared and code(stores.get("AULORA_IOS_PAGE", "")) == code(OLD_INVITATION):
        shared.append("ios")
    if shared:
        why.append(
            f"{', '.join(shared)} would get 2.x in the channel of 1.x, also where the server hasn't "
            "moved. 2.x needs a channel of its own"
        )
    return why


def offered(text):
    """Whether the owner has read the offer to send the source, and filled in where to ask."""
    return "TO BE READ BY THE OWNER" not in text and "[" not in text


def bad_keys(text):
    """What is wrong with the public keys that are built into every program. The spare one is
    never used until the first is lost, so nobody would notice a mistake in it before."""
    # As release.rs takes them apart.
    keys = [key for key in re.split("[, ]", text) if key]
    for place, key in enumerate(keys, 1):
        try:
            size = len(base64.b64decode(key, validate=True))
        except (binascii.Error, ValueError):
            size = None
        if size != 32:
            return f"has something else than a public key in place {place}"
    if len(set(keys)) < 2:
        return "needs two different keys. Without a spare one, a lost key ends all updates"
    return None


def read_keys(text):
    """As release.rs and the builds take them: with commas between."""
    lines = (line.partition("#")[0].strip() for line in text.splitlines())
    return ",".join(line for line in lines if line)


def trusted(keys, last, before):
    """Whom servers believe after this release, for whoever approves it. `before` are the keys of
    `last`, the newest version that is out."""
    now, then = ([key for key in re.split("[, ]", text) if key] for text in (keys, before or ""))
    if not last:
        return [f"- `{key}`" for key in now] or ["- nobody yet"]
    return [
        *(f"- `{key}`" + ("" if key in then else f": **new since {last}**") for key in now),
        *(f"- `{key}`: **no longer, but in {last}**" for key in then if key not in now),
    ] or ["- nobody"]


# What a run's name begins with if somebody chose only a part of its tests.
PART = "Only a part:"
# What starts all tests of a workflow. Those of Rust are only whole if somebody starts them: a pull
# request and the merge queue leave out what the change didn't touch, and the long ones always.
WHOLE = ("workflow_dispatch",)
# CI leaves out nothing on main either.
ALSO_WHOLE = {"ci.yml": ("push",)}


def newest(name, runs):
    """How the newest whole run of this workflow went. Any other says nothing about the rest, also
    if it is green."""
    whole = (*WHOLE, *ALSO_WHOLE.get(name, ()))
    for run in runs:
        if run["event"] in whole and not run["display_title"].startswith(PART):
            return run["conclusion"] or run["status"]
    return None


def decide(facts):
    """What to do, and everything that forbids publishing. A dry run goes on
    anyway and only says so."""
    version, tag = facts["version"], facts["tag"]
    number = parse(version)
    stable = number[3]
    why = []
    if number[0] < 2:
        why.append("1.x is released by its own workflow")
    if facts["strays"]:
        why.append(
            f"the tag {', '.join(facts['strays'])} exists. Installers and servers of 1.x take it "
            "for their next version, so delete it first"
        )
    if facts["ref"] != f"refs/tags/{tag}":
        why.append(f"this isn't the tag {tag}. Start the workflow on it, not on a branch")
    if facts["confirmed"] != tag:
        why.append(f"publishing needs the tag typed out, and {tag} wasn't")
    if not facts["on_main"]:
        why.append("the commit isn't on main")
    later = in_the_way(tag, facts["published"])
    if later:
        why.append(f"{', '.join(later)} is out already, and versions only go up")
    if tag in facts["published"]:
        why.append(f"{tag} is out already, and nobody may change a release")
    new = {*facts["new_packages"]}
    strange = sorted(new - {*IMAGES, "none"})
    if strange:
        why.append(f"new-packages names {', '.join(strange)}, and the images are {', '.join(IMAGES)}")
    if "none" in new and len(new) > 1:
        why.append("new-packages says none and names some all the same")
    # An attempt that was given up can have made the packages, so only a person can say it.
    if not facts["published"] and not new:
        why.append(
            "nothing of 2.x is out yet, so nobody knows whether ghcr.io has the packages. Look at your profile "
            f"under Packages, and start the workflow with those that aren't there: -f new-packages='{' '.join(IMAGES)}' "
            "for all, or -f new-packages=none"
        )
    if not facts["notes"]:
        why.append(f"docs/release-notes-{tag}.md is missing")
    for name in WORKFLOWS:
        state = facts["checks"].get(name)
        if state != "success":
            why.append(
                f"{name} is {state or 'missing'} on this commit. Run: gh workflow run {name} "
                f"--ref {tag}"
            )
    if not facts["offer"]:
        why.append(
            "the owner hasn't read rust/deploy/licenses/source-offer.txt. Its first line says what to do"
        )
    unguarded = [
        f"the environment {name} asks nobody. Give it a required reviewer, because "
        "GitHub makes a missing environment by itself and lets everything pass"
        for name in facts["unguarded"]
    ]
    why += unguarded
    if facts["signed"] and SIGNING in facts["unguarded"]:
        raise Refused("nothing is signed, not even in a dry run:\n- " + "\n- ".join(unguarded))
    if not facts["keys"]:
        why.append(f"rust/deploy/release/{KEYS.name} has no key, so no server could trust this")
    elif wrong := bad_keys(facts["keys"]):
        why.append(f"rust/deploy/release/{KEYS.name} {wrong}")
    parts = facts["parts"]
    if stable:
        for name, part in parts.items():
            if not part["ready"]:
                why.append(f"{name} isn't ready, and 2.0 goes out for everyone at once")
        for name, settings in STORES.items():
            empty = [setting for setting in settings if not facts["stores"].get(setting)]
            if empty:
                why.append(f"nobody has said where {name} gets 2.x: {', '.join(empty)} is empty")
        why += channels(facts["stores"], facts["old_stores"])
    publish = bool(facts["confirmed"])
    if publish and why:
        raise Refused("nothing is published:\n- " + "\n- ".join(why))
    ready = [name for name, part in parts.items() if part["ready"] and part["workflow"]]
    return {
        "version": version,
        "tag": tag,
        "publish": publish,
        "prerelease": not stable,
        "parts": ready,
    }, why


def gh(path, missing=None):
    done = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    if done.returncode:
        if "HTTP 404" in done.stderr:
            return missing
        raise Refused(f"GitHub didn't answer {path}: {done.stderr.strip()}")
    return json.loads(done.stdout)


def published(repo, tag):
    """The versions of 2.x that everybody can see. GitHub gives a hundred releases at a time, and
    those of 1.x, the feeds and the drafts count too. So `tag` is asked for by itself as well."""
    found, page = [], 1
    while True:
        part = gh(f"repos/{repo}/releases?per_page=100&page={page}", [])
        found += part
        if len(part) < 100:
            break
        page += 1
    exact = gh(f"repos/{repo}/releases/tags/{tag}")
    if exact:
        found.append(exact)
    return sorted({*versions(r["tag_name"] for r in found if not r["draft"])})


def is_guarded(repo, environment):
    """Whether somebody has to agree before a job gets the secrets of this environment."""
    rules = gh(f"repos/{repo}/environments/{environment}", {}).get("protection_rules", [])
    return any(rule["type"] == "required_reviewers" and rule.get("reviewers") for rule in rules)


def git(*args):
    done = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else None


def plan():
    env = os.environ
    repo, ref, commit = env["GITHUB_REPOSITORY"], env["GITHUB_REF"], env["GITHUB_SHA"]
    confirmed = env.get("CONFIRMED", "").strip()
    if ref.startswith("refs/tags/v"):
        # Not even as a dry run, because the tag alone does the harm.
        raise Refused(
            f"{ref.removeprefix('refs/tags/')} begins with v, and 1.x takes such a tag for its next "
            f"version. Delete it and make one such as {TAG}2.0.0"
        )
    if ref.startswith(f"refs/tags/{TAG}"):
        version = ref.removeprefix(f"refs/tags/{TAG}")
    else:
        version = f"2.0.0-rehearsal.{env['GITHUB_RUN_NUMBER']}"
    checks = {}
    for name in WORKFLOWS:
        runs = gh(f"repos/{repo}/actions/workflows/{name}/runs?head_sha={commit}&per_page=100", {})
        checks[name] = newest(name, runs.get("workflow_runs", []))
    tags = git("ls-remote", "--tags", "--refs", "origin")
    if tags is None:
        raise Refused("the tags of the repository can't be read")
    stores = {name: env.get(name, "").strip() for both in STORES.values() for name in both}
    old = {name: env.get(name, "").strip() for name in ("PLAY_TRACK", *(old[1] for old in OLD_STORES.values()))}
    tag = TAG + version
    keys = read_keys(KEYS.read_text())
    out_already = published(repo, tag)
    decided, why = decide({
        "version": version,
        "tag": tag,
        "ref": ref,
        "confirmed": confirmed,
        "on_main": git("merge-base", "--is-ancestor", commit, "origin/main") is not None,
        "published": out_already,
        "strays": strays(re.findall(r"refs/tags/(\S+)", tags)),
        "stores": stores,
        "old_stores": old,
        "notes": (ROOT / f"docs/release-notes-{tag}.md").is_file(),
        "checks": checks,
        "offer": offered(OFFER.read_text()),
        "unguarded": [name for name in (ENVIRONMENT, SIGNING) if not is_guarded(repo, name)],
        "signed": env.get("SIGNED") == "true",
        "new_packages": env.get("NEW_PACKAGES", "").split(),
        "keys": keys,
        "parts": read_parts(),
    })
    # Every later job takes them from here, so that all of them have the same.
    decided["keys"] = keys
    # From the commit, so that a second run writes the same files.
    decided["date"] = git("show", "-s", "--format=%cd", "--date=format-local:%Y-%m-%dT%H:%M:%SZ", commit)
    with open(env["GITHUB_OUTPUT"], "a") as out:
        for name, value in decided.items():
            value = value if isinstance(value, str) else json.dumps(value)
            out.write(f"{name}={value}\n")
    without = silent(read_parts(), env)
    with open(env["GITHUB_STEP_SUMMARY"], "a") as out:
        kind = "This run publishes" if decided["publish"] else "This is a dry run of"
        out.write(f"# {kind} {tag}\n\n")
        if without:
            out.write(f"> [!CAUTION]\n> {no_calls(without)}\n\n")
            print(f"::warning title=No calls::{no_calls(without).replace('**', '')}")
        if why:
            out.write("It couldn't be published yet:\n\n")
            out.writelines(f"- {reason}\n" for reason in why)
        last = max(out_already, key=lambda one: parse(one.removeprefix(TAG)), default=None)
        before = last and git("show", f"{last}:rust/deploy/release/{KEYS.name}")
        out.write("\n## Whose updates servers believe\n\n")
        out.writelines(f"{line}\n" for line in trusted(keys, last, read_keys(before or "")))
        # Whoever approves this has to see whom it reaches.
        out.write("\n## Where phones get it\n\n")
        out.writelines(f"- `{name}`: {value or 'empty'}\n" for name, value in {**stores, **old}.items())
    print(json.dumps(decided, indent=2))


def shipped(metadata, package):
    """Every crate that ends up in a program, without those of builds and tests."""
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == package and not p["source"]]
    if len(todo) != 1:
        raise Refused(f"there is no package {package}")
    seen = set()
    while todo:
        one = todo.pop()
        if one in seen:
            continue
        seen.add(one)
        for dep in nodes[one]["deps"]:
            if any(kind["kind"] is None for kind in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    found = [packages[i] for i in seen]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def expression(license):
    # An old way to write a choice.
    return re.sub(r"\s*/\s*", " OR ", license or "")


def library(targets):
    """Rust's standard library, which is in every program, and the crates inside it."""
    sysroot = pathlib.Path(subprocess.run(
        ["rustc", "--print", "sysroot"], cwd=RUST, capture_output=True, text=True, check=True).stdout.strip())
    compiled = set()
    for target in targets:
        files = list((sysroot / "lib/rustlib" / target / "lib").glob("*.rlib"))
        if not files:
            raise Refused(f"the toolchain has no library for {target}. Run rustup target add {target}")
        compiled |= {file.name.removeprefix("lib").rsplit("-", 1)[0] for file in files}
    place = sysroot / "share/doc/rust"
    return described((place / "COPYRIGHT-library.html").read_text(), place / "licenses", compiled)


def described(page, licences, compiled):
    """What the toolchain's own page says about the crates that were compiled into it."""
    plain = lambda text: html.unescape(re.sub(r"<[^>]*>", "", text))
    own, _, others = page.partition('id="out-of-tree-dependencies"')
    own = own.partition('id="in-tree-files"')[2]
    if not own or not others:
        raise Refused("the toolchain describes its library in another way now")
    lines = (" ".join(plain(line).split()) for line in own.splitlines()[1:])
    rest = [(licences / f"{name}.txt").read_text().strip()
            for name in ("MIT", "Apache-2.0", "LLVM-exception", "Unicode-3.0", "BSD-2-Clause")]
    text = "\n".join(line for line in lines if line and not line.startswith("<"))
    found = [("The Rust Standard Library", "\n\n".join([text, *rest]))]
    for entry in re.split(r"<h3>\W*", others)[1:]:
        title, _, body = entry.partition("</h3>")
        name, version = re.fullmatch(r"(.+?)-(\d.*)", title.strip()).groups()
        if name.replace("-", "_") not in compiled:
            continue
        notices = [plain(one).strip() for one in re.findall(r"<pre>(.*?)</pre>", body, re.S)]
        if not notices:
            raise Refused(f"the toolchain has no licence for {title}")
        found.append((f"{name} {version}, in the Rust Standard Library", "\n\n".join(notices)))
    return found


def data(crate):
    """What a crate of ours contains of others that is no crate: `licenses/` beside it."""
    folder = pathlib.Path(crate["manifest_path"]).parent / "licenses"
    return [(f"{file.stem}, in {crate['name']}", file.read_text()) for file in sorted(folder.glob("*.txt"))]


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    wanted = ("LICEN", "COPYING", "NOTICE", "UNLICEN", "COPYRIGHT")
    files = sorted(
        path for path in (folder.iterdir() if folder.is_dir() else ())
        if path.is_file() and path.name.upper().startswith(wanted)
    )
    if not files and package["license"] == "MIT":
        repository = (package.get("repository") or "").removesuffix(".git").rstrip("/")
        name = HELD.get(repository) or HELD.get(package["name"])
        files = [HERE.parent / f"licenses/web/{name}.txt"] if name else []
    return [path.read_text(errors="replace").strip() for path in files]


def attributed(crates, assets=()):
    """Everything with the places of its licence texts, and those texts, each once."""
    parts, found, places, apache, without = [], [], {}, None, []

    def place(text):
        # Lines end differently, and that makes no other licence.
        key = " ".join(text.split())
        if key not in places:
            places[key] = len(found)
            found.append(text)
        return places[key]

    for crate in crates:
        part = {
            "name": crate["name"], "version": crate["version"], "license": expression(crate["license"]),
            "texts": [place(text) for text in texts(crate)],
        }
        for at in part["texts"]:
            start = " ".join(found[at].split())[:120]
            if "Apache License" in start[:80] and "Version 2.0" in start and apache is None:
                apache = at
        (parts if part["texts"] else without).append(part)
    for part in without:
        name, license = f"{part['name']} {part['version']}", part["license"]
        # Whoever may choose Apache-2.0 needs only its text, which is the same for all.
        if "Apache-2.0" not in license.split(" AND ")[0] or " AND " in license or apache is None:
            raise Refused(f"{name} ({license}) comes without its licence. Add it by hand")
        parts.append({**part, "texts": [apache], "note": "under Apache-2.0"})
    parts += [
        {"name": name, "version": "", "license": "", "texts": [place(text.strip())]} for name, text in assets
    ]
    return parts, found


def notices(crates, assets=()):
    """The licence texts, each with everything that it belongs to."""
    parts, found = attributed(crates, assets)
    groups = {}
    for part in parts:
        name = f"{part['name']} {part['version']}".strip()
        name += f", {part['note']}" if "note" in part else ""
        for at in part["texts"]:
            groups.setdefault(at, (found[at], []))[1].append(name)
    out = ["Aulora contains the software below. Each text applies to the packages above it.\n"]
    for text, names in sorted(groups.values(), key=lambda group: group[1][0]):
        out.append("=" * 80)
        out.append("\n".join(sorted(names)) + "\n")
        out.append(text + "\n")
    return "\n".join(out)


def bill(crates, package, version, checksums):
    """What is inside, in CycloneDX."""
    def component(crate):
        name, number = crate["name"], crate["version"]
        entry = {
            "type": "library",
            "bom-ref": f"{name}@{number}",
            "name": name,
            "version": number,
            "purl": f"pkg:cargo/{name}@{number}",
        }
        if crate["license"]:
            entry["licenses"] = [{"expression": expression(crate["license"])}]
        digest = checksums.get((name, number))
        if digest:
            entry["hashes"] = [{"alg": "SHA-256", "content": digest}]
        return entry
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {"component": {"type": "application", "name": package, "version": version}},
        "components": [component(crate) for crate in crates if crate["source"]],
    }


def locked(workspace):
    import tomllib
    lock = tomllib.loads((workspace / "Cargo.lock").read_text())
    return {(p["name"], p["version"]): p["checksum"] for p in lock["package"] if "checksum" in p}


def gathered(package):
    """Every crate of a program, and what else is in it: what tools wrote into it, and the
    names and texts of what is no crate."""
    everything = {}
    workspace = RUST / "web" if package in WEB else RUST
    for target in os.environ["TARGETS"].split():
        done = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", target],
            cwd=workspace, capture_output=True, text=True, check=True,
        )
        metadata = json.loads(done.stdout)
        for program in WEB.get(package, (package,)):
            for crate in shipped(metadata, program):
                everything[crate["name"], crate["version"], crate["source"] or ""] = crate
    crates = [everything[key] for key in sorted(everything, key=lambda key: key[:2])]
    assets = [(name, (RUST / path).read_text()) for name, path in ASSETS.get(package, {}).items()]
    assets += [one for crate in crates if not crate["source"] for one in data(crate)]
    assets += library(os.environ["TARGETS"].split())
    written = [
        {"name": name, "version": version, "license": license, "manifest_path": str(HERE / "none/Cargo.toml")}
        for name, version, license in WRITTEN.get(package, ())
    ]
    return crates, written, assets


def write_licences(package, file):
    """In the form of licenses/notices/README.md, without names for the texts."""
    crates, written, assets = gathered(package)
    parts, found = attributed([*(crate for crate in crates if crate["source"]), *written], assets)
    parts.sort(key=lambda part: (part["name"].lower(), part["version"]))
    pathlib.Path(file).write_text(json.dumps({"parts": parts, "texts": found}, ensure_ascii=False, indent=1) + "\n")
    print(f"{package}: {len(parts)} parts, {len(found)} texts")


def write_crates(package, out):
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    crates, written, assets = gathered(package)
    third = [crate for crate in crates if crate["source"]]
    workspace = RUST / "web" if package in WEB else RUST
    (out / f"{package}-licenses.txt").write_text(notices([*third, *written], assets))
    listed = bill(crates, package, os.environ["VERSION"], locked(workspace))
    (out / f"{package}.cdx.json").write_text(json.dumps(listed, indent=1) + "\n")
    print(f"{package}: {len(third)} crates from others")


def digest(path):
    with open(path, "rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def put(layout, content):
    name = hashlib.sha256(content).hexdigest()
    (layout / "blobs/sha256" / name).write_bytes(content)
    return {"digest": f"sha256:{name}", "size": len(content)}


def join_images(archives, out, version):
    """Puts the images of both processors into one, so that its digest is known and
    can be signed before anything is pushed."""
    archives, out = pathlib.Path(archives), pathlib.Path(out)
    digests = {}
    for image in IMAGES:
        layout = out / image
        (layout / "blobs/sha256").mkdir(parents=True)
        manifests = []
        for arch in ARCHES:
            with tarfile.open(archives / f"{image}-{arch}.tar") as tar:
                tar.extractall(layout, filter="data")
            listed = json.loads((layout / "index.json").read_text())["manifests"]
            if len(listed) != 1:
                raise Refused(f"{image}-{arch} holds {len(listed)} images and not one")
            entry = {key: listed[0][key] for key in ("mediaType", "digest", "size")}
            read = lambda what: json.loads(
                (layout / "blobs" / what["digest"].replace(":", "/")).read_text()
            )
            config = read(read(entry)["config"])
            if (config["os"], config["architecture"]) != ("linux", arch):
                raise Refused(f"{image}-{arch} is for {config['os']}/{config['architecture']}")
            entry["platform"] = {"architecture": arch, "os": "linux"}
            manifests.append(entry)
        # Written by us and not by a tool, whose next version may write it otherwise.
        index = {"schemaVersion": 2, "mediaType": INDEX, "manifests": manifests}
        both = put(layout, json.dumps(index, separators=(",", ":")).encode())
        named = {"mediaType": INDEX, **both}
        named["annotations"] = {"org.opencontainers.image.ref.name": version}
        top = {"schemaVersion": 2, "manifests": [named]}
        (layout / "index.json").write_text(json.dumps(top))
        (layout / "oci-layout").write_text('{"imageLayoutVersion": "1.0.0"}')
        for blob in (layout / "blobs/sha256").iterdir():
            if digest(blob) != blob.name:
                raise Refused(f"{image}: a part of it is damaged")
        digests[image] = both["digest"]
    (out / "digests.json").write_text(json.dumps(digests, indent=2) + "\n")
    return digests


def fill(source, version, programs):
    text = source.read_text()
    listed = "\n".join(f"{digest(path)}  {path.name}" for path in programs)
    for mark, value in (("@VERSION@", version), ("@DIGESTS@", listed)):
        if text.count(mark) != 1:
            raise Refused(f"{source.name} has {mark} {text.count(mark)} times")
        text = text.replace(mark, value)
    return text


def oldest(parts):
    """The oldest system for each kind, as 1.9.2 reads it from the feed. Without it, its
    updater would replace an app that works with one that doesn't start."""
    asks = ["needs", *(["needsForCalls"] if desktop_calls() else [])]
    return {kind: need for ask in asks for part in parts.values()
            for kind, need in part.get(ask, {}).items()}


def feed(version, notes, date, base, part, folder, needs):
    """By this desktop apps of 2.x find their updates, and apps of 1.9.2 find 2.0 once
    their server has moved. It never becomes a file latest.json of a release: there
    every app and server of 1.x would find it."""
    platforms = {}
    for target, name in part["updates"].items():
        name = name.format(version=version)
        signature = (folder / f"{name}.sig").read_text().strip()
        if not signature:
            raise Refused(f"{name}.sig is empty")
        platforms[target] = {"signature": signature, "url": f"{base}/{name}"}
    return {
        "version": version,
        "notes": notes,
        "pub_date": date,
        "needs": needs,
        "platforms": platforms,
    }


def page(version, base, release, parts, stores, without):
    """Where people get the apps. It is for those who never had one, and for whoever is sent
    here by an app or a server of 1.x."""
    rows = [
        (system, f"[Download]({base}/{name.format(version=version)})")
        for system, name in parts["desktop"]["downloads"].items()
    ]
    rows += [
        (system, f"[Get it here]({stores[STORES[name][0]]})")
        for name, system in (("android", "Android"), ("ios", "iPhone and iPad"))
    ]
    return "\n".join([
        "**Aulora 2 works only with servers that run Aulora 2.** Does yours still run Aulora 1? Then "
        "keep the app that you have, or open your workspace in a browser.",
        "",
        *([no_calls(without), ""] if without else []),
        "| System | |",
        "| --- | --- |",
        *(f"| {system} | {link} |" for system, link in rows),
        "| Browser | Open the address of your workspace |",
        "",
        f"**Oldest systems:** {' · '.join(need['name'] for need in oldest(parts).values())}. On an older "
        "one, keep the app that you have and open your workspace in a browser.",
        "",
        "**Do you have Aulora 1 on this device?** Install this one over it, and sign in again. Send "
        "what you have written first, because messages that you never sent may not come along. If a "
        "workspace is missing, add it by its address.",
        "",
        f"This is [Aulora {version}]({release}), which also has the checksums.",
    ]) + "\n"


def assemble(given, out, facts, parts):
    given, out = pathlib.Path(given), pathlib.Path(out)
    version, tag, stable = facts["version"], TAG + facts["version"], parse(facts["version"])[3]
    if out.exists():
        raise Refused(f"{out} is there already")
    out.mkdir(parents=True)
    programs = [given / "programs" / name for name in PROGRAMS]
    for path in programs:
        if not path.is_file():
            raise Refused(f"{path.name} is missing")
        shutil.copyfile(path, out / path.name)
    (out / "install.sh").write_text(fill(HERE.parent / "install.sh", version, programs[:4]))
    (out / "install.ps1").write_text(fill(HERE.parent / "install.ps1", version, programs[4:]))
    for name in ("compose.yaml", "compose.coolify.yaml", "SETTINGS.md"):
        shutil.copyfile(HERE.parent / name, out / f"aulora-{name}")
    for name in ("LICENSE", "NOTICE", "COMMERCIAL.md"):
        shutil.copyfile(ROOT / name, out / name)
    shutil.copyfile(OFFER, out / "aulora-source-offer.txt")
    listed = sorted((given / "inventory").iterdir())
    expected = {f"{p}{end}" for p in ("aulora-backend", "aulora-operator", "aulora-web")
                for end in ("-licenses.txt", ".cdx.json")}
    expected |= {f"aulora-{image}-{arch}{end}" for image in IMAGES for arch in ARCHES
                 for end in (".spdx.json", "-packages.txt")}
    missing = expected - {path.name for path in listed}
    if missing:
        raise Refused(f"the inventory lacks {', '.join(sorted(missing))}")
    for path in listed:
        shutil.copyfile(path, out / path.name)
    archives = sorted(path.name for path in (given / "sources").iterdir())
    if archives[:1] != ["aulora-sources-1.tar"] or archives[-1] != "aulora-sources.txt":
        raise Refused(f"the sources of the images are missing: {archives}")
    for name in archives:
        shutil.copyfile(given / "sources" / name, out / name)
    absent = []
    for name, part in parts.items():
        if not part["ready"]:
            absent.append(name)
            continue
        folder = given / "parts" / name
        wanted = {file.format(version=version) for file in part["files"]}
        there = {path.name for path in folder.iterdir()} if wanted else set()
        if there != wanted:
            raise Refused(f"{name}: missing {sorted(wanted - there)}, unexpected {sorted(there - wanted)}")
        for file in sorted(wanted):
            shutil.copyfile(folder / file, out / file)
    if stable and absent:
        raise Refused(f"{', '.join(absent)} isn't ready, and 2.0 goes out for everyone at once")
    digests = json.loads((given / "images/digests.json").read_text())
    releases = f"https://github.com/{facts['repo']}/releases"
    base = f"{releases}/download/{tag}"
    manifest = {
        "format": 1,
        "version": version,
        "commit": facts["commit"],
        "publishedAt": facts["date"],
        "notes": facts["notes"],
        "images": {
            image: f"ghcr.io/{facts['repo'].split('/')[0].lower()}/aulora-{image}@{digests[image]}"
            for image in IMAGES
        },
    }
    if NEEDS:
        manifest["needs"] = list(NEEDS)
    (out / "aulora-server.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
    if parts["desktop"]["ready"]:
        update = feed(version, facts["notes"], facts["date"], base, parts["desktop"],
                      given / "parts/desktop", oldest(parts))
        (out / "aulora-apps.json").write_text(json.dumps(update, indent=2, ensure_ascii=False) + "\n")
    if stable:
        text = page(version, base, f"{releases}/tag/{tag}", parts, facts["stores"], facts["silent"])
        (out / "aulora-apps.md").write_text(text)
    (out / "RELEASE_NOTES.md").write_text(front(facts, absent))
    sums(out)


def front(facts, absent):
    # Before everything else, so that nobody finds it out in their first call.
    lines = [no_calls(facts["silent"]), ""] if facts["silent"] else []
    lines += [facts["notes"].strip(), ""]
    if absent:
        lines += [f"**This is a preview.** It comes without: {', '.join(absent)}.", ""]
    # Without the setting, a preview would look for a finished version, and there may be none.
    preview = not parse(facts["version"])[3]
    lines += [
        "## Install a server",
        "",
        "Download `install.sh`, on Windows `install.ps1`, and run it:",
        "",
        "```sh",
        "sh install.sh" + (" --set AULORA_UPDATE_CHANNEL=beta" if preview else ""),
        "```",
        "",
    ]
    if preview:
        lines += [
            "The setting is for previews. The server is offered the next ones too, and the newest is always on "
            f"[this page](https://github.com/{facts['repo']}/releases/tag/server-beta).",
            "",
        ]
    lines += [
        "## Check what you download",
        "",
        "```sh",
        f"gh attestation verify install.sh --repo {facts['repo']}",
        "sha256sum --check --ignore-missing SHA256SUMS",
        "```",
        "",
        "`install.sh` and `install.ps1` check the program that they fetch. `auloractl` checks the "
        "signature of `aulora-server.json`, which names each image by its digest.",
        "",
        "## Licences",
        "",
        "`aulora-…-licenses.txt` has those of the parts inside of our programs, and `aulora-…-packages.txt` the "
        "packages of the system in each image. The sources of those under the GPL or LGPL are in "
        "`aulora-sources-….tar`, and `aulora-sources.txt` says what is where. `aulora-source-offer.txt` is our offer "
        "to send them.",
    ]
    return "\n".join(lines) + "\n"


def sums(folder, check=False):
    folder = pathlib.Path(folder)
    files = sorted(path for path in folder.iterdir() if path.name != "SHA256SUMS")
    text = "".join(f"{digest(path)}  {path.name}\n" for path in files)
    if not check:
        (folder / "SHA256SUMS").write_text(text)
    elif (folder / "SHA256SUMS").read_text() != text:
        raise Refused("these aren't the files that were assembled")


def differing(one, other):
    """The names of all files that aren't the same in both folders."""
    one, other = ({path.name: digest(path) for path in pathlib.Path(folder).iterdir()} for folder in (one, other))
    return {name for name in one.keys() | other.keys() if one.get(name) != other.get(name)}


def back(ours, given):
    """Whether what GitHub gives back is what is here. Its own list of checksums isn't asked: a
    changed file with a changed list would pass."""
    wrong = differing(ours, given)
    if wrong:
        raise Refused(f"GitHub gives back something else than was approved: {', '.join(sorted(wrong))}. "
                      "Delete that draft, and run this job again")


# The openssl of the machine. No build of ours has made it or can change it.
OPENSSL = "/usr/bin/openssl"
# What `auloractl release new-key` writes, and the older form of the same: the private half comes
# after these bytes. Openssl reads only the older one.
PRIVATE = re.compile(rb"\x30.\x02\x01[\x00\x01]\x30\x05\x06\x03\x2b\x65\x70\x04\x22\x04\x20(.{32})", re.S)
PRIVATE_FORM = bytes.fromhex("302e020100300506032b657004220420")
PUBLIC_FORM = bytes.fromhex("302a300506032b6570032100")


def openssl(*args, **files):
    """What it writes into `out`, or None if it says no. Its files are gone afterwards, and it
    sees nothing of our environment."""
    with tempfile.TemporaryDirectory() as place:
        place = pathlib.Path(place)
        for name, content in files.items():
            (place / name).write_bytes(content)
        done = subprocess.run([OPENSSL, "pkeyutl", "-rawin", "-keyform", "DER", *args],
                              cwd=place, env={}, capture_output=True)
        if done.returncode != 0:
            return None
        out = place / "out"
        return out.read_bytes() if out.exists() else b""


def sign(file, key):
    """Signs exactly these bytes. Nothing that was built in this run has to see the key."""
    try:
        found = PRIVATE.match(base64.b64decode(key.strip(), validate=True))
    except (binascii.Error, ValueError):
        found = None
    if not found:
        raise Refused("AULORA_RELEASE_PRIVATE_KEY isn't a key that `auloractl release new-key` has made")
    file = pathlib.Path(file)
    made = openssl("-sign", "-inkey", "key", "-in", "data", "-out", "out",
                   key=PRIVATE_FORM + found[1], data=file.read_bytes())
    if made is None or len(made) != 64:
        raise Refused(f"openssl couldn't sign {file.name}")
    pathlib.Path(f"{file}.sig").write_text(base64.b64encode(made).decode() + "\n")


def verify(file, keys):
    """Whether one of the keys that are built into every program signed exactly these bytes."""
    if wrong := bad_keys(keys):
        raise Refused(f"rust/deploy/release/{KEYS.name} {wrong}")
    file = pathlib.Path(file)
    try:
        signature = base64.b64decode(pathlib.Path(f"{file}.sig").read_text().strip(), validate=True)
    except (OSError, binascii.Error, ValueError):
        signature = b""
    data = file.read_bytes()
    if len(signature) != 64 or not any(
        openssl("-verify", "-pubin", "-inkey", "key", "-in", "data", "-sigfile", "signature",
                key=PUBLIC_FORM + base64.b64decode(key), data=data, signature=signature) is not None
        for key in re.split("[, ]", keys) if key
    ):
        raise Refused(f"{file.name} isn't signed with one of the keys in rust/deploy/release/{KEYS.name}")


def same(approved, public):
    """A version that is out must have the approved files, and only the signature beside them."""
    approved, public = pathlib.Path(approved), pathlib.Path(public)
    added = {SIGNATURE, "SHA256SUMS"}
    wrong = differing(approved, public) - added
    wrong |= {name for name in added if not (public / name).is_file()}
    if wrong:
        raise Refused(f"what is public isn't what was approved: {', '.join(sorted(wrong))}")
    sums(public, check=True)


def main(args):
    env = os.environ
    match args:
        case ["plan"]:
            plan()
        case ["crates", package, out]:
            write_crates(package, out)
        case ["licences", package, file]:
            write_licences(package, file)
        case ["images", archives, out]:
            print(json.dumps(join_images(archives, out, env["VERSION"]), indent=2))
        case ["assemble", given, out]:
            path = ROOT / f"docs/release-notes-{TAG}{env['VERSION']}.md"
            notes = path.read_text() if path.is_file() else "A rehearsal of a release."
            facts = {
                "version": env["VERSION"],
                "commit": env["GITHUB_SHA"],
                "date": env["DATE"],
                "repo": env["GITHUB_REPOSITORY"],
                "notes": notes,
                "stores": {name: env.get(name, "") for both in STORES.values() for name in both},
                "silent": silent(read_parts(), env),
            }
            assemble(given, out, facts, read_parts())
        case ["sums", folder]:
            sums(folder)
        case ["sums", folder, "--check"]:
            sums(folder, check=True)
        case ["sign", file]:
            sign(file, env.get("AULORA_RELEASE_PRIVATE_KEY", ""))
        case ["verify", file]:
            verify(file, env.get("AULORA_RELEASE_KEYS", ""))
        case ["back", ours, given]:
            back(ours, given)
        case ["out", tag]:
            found = is_out(tag, published(env["GITHUB_REPOSITORY"], tag))
            with open(env["GITHUB_OUTPUT"], "a") as file:
                file.writelines(f"{name}={json.dumps(value)}\n" for name, value in found.items())
        case ["same", approved, public]:
            same(approved, public)
        case _:
            raise Refused(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Refused as reason:
        print(f"::error::{str(reason).replace(chr(10), '%0A')}" if "GITHUB_ACTIONS" in os.environ
              else f"error: {reason}", file=sys.stderr)
        sys.exit(1)
