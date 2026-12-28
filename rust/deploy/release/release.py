"""What the release workflow does beside building: it decides whether a release may
go out, puts the images of both processors together, lists what is inside, and
writes the files that people download. It never publishes anything.

    release.py plan                       may this go out? For GITHUB_OUTPUT
    release.py crates <package> <out>     licence texts and SBOM of a program
    release.py images <archives> <out>    one image for both processors
    release.py assemble <in> <out>        every file of the release
    release.py sums <folder> [--check]    SHA256SUMS

docs/rust-redesign/releasing-2.md explains the whole.
"""
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile

HERE = pathlib.Path(__file__).resolve().parent
RUST = HERE.parent.parent
ROOT = RUST.parent
IMAGES = ("proxy", "server", "tools")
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
    "rust-crypto.yml",
    "rust-deploy.yml",
    "rust-files.yml",
    "rust-import-scale.yml",
    "rust-import.yml",
    "rust-legacy.yml",
    "rust-shell.yml",
    "rust-storage-web.yml",
    "rust-web.yml",
)
ENVIRONMENT = "rust-release"
# What a program contains beside crates. Pictures that the import draws have text.
ASSETS = {"aulora-backend": {"DM Sans": "crates/ui-gpui/assets/fonts/dmsans-OFL.txt"}}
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


def last_1x(source=None):
    """The last 1.x release that the import knows, or None until it exists."""
    path = RUST / "backend/src/import/mod.rs"
    source = path.read_text() if source is None else source
    line = re.search(r"pub const RELEASE: [^=]*=\s*([^;]*);", source)
    if not line:
        raise Refused("the import no longer says which 1.x release it takes")
    known = re.search(r'Some\(\(\s*"([^"]+)",\s*"([0-9a-f]{40})",?\s*\)\)', line[1])
    return known[1] if known else None


def read_parts():
    return json.loads((HERE / "parts.json").read_text())


def decide(facts):
    """What to do, and everything that forbids publishing. A dry run goes on
    anyway and only says so."""
    version, tag = facts["version"], facts["tag"]
    number = parse(version)
    stable = number[3]
    why = []
    if number[0] < 2:
        why.append("1.x is released by its own workflow")
    if facts["ref"] != f"refs/tags/{tag}":
        why.append(f"this isn't the tag {tag}. Start the workflow on it, not on a branch")
    if facts["confirmed"] != tag:
        why.append(f"publishing needs the tag typed out, and {tag} wasn't")
    if not facts["on_main"]:
        why.append("the commit isn't on main")
    newer = [t for t in facts["published"] if t != tag and parse(t[1:]) >= number]
    if newer:
        why.append(f"{', '.join(sorted(newer))} is out already, and versions only go up")
    if tag in facts["published"]:
        why.append(f"{tag} is out already, and nobody may change a release")
    if not facts["notes"]:
        why.append(f"docs/release-notes-{tag}.md is missing")
    for name in WORKFLOWS:
        state = facts["checks"].get(name)
        if state != "success":
            why.append(
                f"{name} is {state or 'missing'} on this commit. Run: gh workflow run {name} "
                f"--ref {tag}"
            )
    if not facts["reviewers"]:
        why.append(
            f"the environment {ENVIRONMENT} asks nobody. Give it a required reviewer, because "
            "GitHub makes a missing environment by itself and lets everything pass"
        )
    if not facts["keys"]:
        why.append("the variable AULORA_RELEASE_KEYS is empty, so no server could trust this")
    parts = facts["parts"]
    if stable:
        for name, part in parts.items():
            if not part["ready"]:
                why.append(f"{name} isn't ready, and 2.0 goes out for everyone at once")
        if not facts["last_1x"]:
            why.append("RELEASE in the import names no last 1.x release, so nobody could move")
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


def git(*args):
    done = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else None


def plan():
    env = os.environ
    repo, ref, commit = env["GITHUB_REPOSITORY"], env["GITHUB_REF"], env["GITHUB_SHA"]
    confirmed = env.get("CONFIRMED", "").strip()
    if ref.startswith("refs/tags/v"):
        version = ref.removeprefix("refs/tags/v")
    else:
        version = f"2.0.0-rehearsal.{env['GITHUB_RUN_NUMBER']}"
    checks = {}
    for name in WORKFLOWS:
        runs = gh(f"repos/{repo}/actions/workflows/{name}/runs?head_sha={commit}&per_page=1", {})
        run = (runs.get("workflow_runs") or [None])[0]
        checks[name] = run and (run["conclusion"] or run["status"])
    environment = gh(f"repos/{repo}/environments/{ENVIRONMENT}", {})
    reviewers = [
        rule for rule in environment.get("protection_rules", [])
        if rule["type"] == "required_reviewers" and rule.get("reviewers")
    ]
    releases = gh(f"repos/{repo}/releases?per_page=100", [])
    published = [
        r["tag_name"] for r in releases
        if not r["draft"] and r["tag_name"].startswith("v") and VERSION.fullmatch(r["tag_name"][1:])
    ]
    tag = f"v{version}"
    decided, why = decide({
        "version": version,
        "tag": tag,
        "ref": ref,
        "confirmed": confirmed,
        "on_main": git("merge-base", "--is-ancestor", commit, "origin/main") is not None,
        "published": published,
        "notes": (ROOT / f"docs/release-notes-{tag}.md").is_file(),
        "checks": checks,
        "reviewers": reviewers,
        "keys": env.get("AULORA_RELEASE_KEYS", "").strip(),
        "parts": read_parts(),
        "last_1x": last_1x(),
    })
    # From the commit, so that a second run writes the same files.
    decided["date"] = git("show", "-s", "--format=%cd", "--date=format-local:%Y-%m-%dT%H:%M:%SZ", commit)
    with open(env["GITHUB_OUTPUT"], "a") as out:
        for name, value in decided.items():
            value = value if isinstance(value, str) else json.dumps(value)
            out.write(f"{name}={value}\n")
    with open(env["GITHUB_STEP_SUMMARY"], "a") as out:
        kind = "This run publishes" if decided["publish"] else "This is a dry run of"
        out.write(f"# {kind} {tag}\n\n")
        if why:
            out.write("It couldn't be published yet:\n\n")
            out.writelines(f"- {reason}\n" for reason in why)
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


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    wanted = ("LICEN", "COPYING", "NOTICE", "UNLICEN", "COPYRIGHT")
    files = sorted(
        path for path in folder.iterdir()
        if path.is_file() and path.name.upper().startswith(wanted)
    )
    return [path.read_text(errors="replace").strip() for path in files]


def notices(crates, assets=()):
    """The licence texts, each once, with everything that it belongs to."""
    groups, apache, without = {}, None, []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        found = texts(crate)
        for text in found:
            # Lines end differently, and that makes no other licence.
            key = " ".join(text.split())
            groups.setdefault(key, (text, []))[1].append(name)
            if "Apache License" in key[:80] and "Version 2.0" in key[:120]:
                apache = apache or key
        if not found:
            without.append((name, expression(crate["license"])))
    for name, license in without:
        # Whoever may choose Apache-2.0 needs only its text, which is the same for all.
        if "Apache-2.0" not in license.split(" AND ")[0] or " AND " in license or not apache:
            raise Refused(f"{name} ({license}) comes without its licence. Add it by hand")
        groups[apache][1].append(f"{name}, under Apache-2.0")
    for name, text in assets:
        groups[name] = (text.strip(), [name])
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


def locked():
    import tomllib
    lock = tomllib.loads((RUST / "Cargo.lock").read_text())
    return {(p["name"], p["version"]): p["checksum"] for p in lock["package"] if "checksum" in p}


def write_crates(package, out):
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    everything = {}
    for target in os.environ["TARGETS"].split():
        done = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", target],
            cwd=RUST, capture_output=True, text=True, check=True,
        )
        for crate in shipped(json.loads(done.stdout), package):
            everything[crate["name"], crate["version"], crate["source"]] = crate
    crates = [everything[key] for key in sorted(everything, key=lambda key: key[:2])]
    third = [crate for crate in crates if crate["source"]]
    assets = [(name, (RUST / path).read_text()) for name, path in ASSETS.get(package, {}).items()]
    (out / f"{package}-licenses.txt").write_text(notices(third, assets))
    listed = bill(crates, package, os.environ["VERSION"], locked())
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


def feed(version, tag, notes, date, base, part, folder, old, assets):
    """latest.json, by which the desktop apps of 1.x and 2.0 find their updates. Servers
    of 1.x read it too. For them it goes on naming the last 1.x release: they can't
    become 2.0 by updating, only by moving."""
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
        "platforms": platforms,
        "workspace": {"version": old, "gitTag": f"v{old}"},
        "assets": [{"name": name, "browser_download_url": f"{base}/{name}"} for name in assets],
    }


def assemble(given, out, facts, parts, old):
    given, out = pathlib.Path(given), pathlib.Path(out)
    version, tag, stable = facts["version"], f"v{facts['version']}", parse(facts["version"])[3]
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
    listed = sorted((given / "inventory").iterdir())
    expected = {f"{p}{end}" for p in ("aulora-backend", "aulora-operator")
                for end in ("-licenses.txt", ".cdx.json")}
    expected |= {f"aulora-{image}-{arch}.spdx.json" for image in IMAGES for arch in ARCHES}
    missing = expected - {path.name for path in listed}
    if missing:
        raise Refused(f"the inventory lacks {', '.join(sorted(missing))}")
    for path in listed:
        shutil.copyfile(path, out / path.name)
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
    base = f"https://github.com/{facts['repo']}/releases/download/{tag}"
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
    (out / "aulora-server.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
    if parts["desktop"]["ready"]:
        if not old:
            raise Refused("nobody knows the last 1.x release, so its servers would be offered 2.0")
        assets = sorted(path.name for path in out.iterdir() if path.suffix != ".sig")
        update = feed(version, tag, facts["notes"], facts["date"], base, parts["desktop"],
                      given / "parts/desktop", old, assets)
        # A preview must never reach the apps of everybody.
        name = "latest.json" if stable else "preview.json"
        (out / name).write_text(json.dumps(update, indent=2, ensure_ascii=False) + "\n")
    (out / "RELEASE_NOTES.md").write_text(front(facts, tag, absent))
    sums(out)


def front(facts, tag, absent):
    lines = [facts["notes"].strip(), ""]
    if absent:
        lines += [f"**This is a preview.** It comes without: {', '.join(absent)}.", ""]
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


def main(args):
    env = os.environ
    match args:
        case ["plan"]:
            plan()
        case ["crates", package, out]:
            write_crates(package, out)
        case ["images", archives, out]:
            print(json.dumps(join_images(archives, out, env["VERSION"]), indent=2))
        case ["assemble", given, out]:
            path = ROOT / f"docs/release-notes-v{env['VERSION']}.md"
            notes = path.read_text() if path.is_file() else "A rehearsal of a release."
            facts = {
                "version": env["VERSION"],
                "commit": env["GITHUB_SHA"],
                "date": env["DATE"],
                "repo": env["GITHUB_REPOSITORY"],
                "notes": notes,
            }
            assemble(given, out, facts, read_parts(), last_1x())
        case ["sums", folder]:
            sums(folder)
        case ["sums", folder, "--check"]:
            sums(folder, check=True)
        case _:
            raise Refused(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Refused as reason:
        print(f"::error::{str(reason).replace(chr(10), '%0A')}" if "GITHUB_ACTIONS" in os.environ
              else f"error: {reason}", file=sys.stderr)
        sys.exit(1)
