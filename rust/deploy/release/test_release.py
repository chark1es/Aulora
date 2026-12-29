"""Tests of release.py, without a network and without a build."""
import base64
import hashlib
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import tarfile
import tempfile
import textwrap
import unittest
from unittest import mock

import release
from release import Refused

DATE = "2026-12-28T00:00:00Z"
STORES = {name: f"https://example.com/{name}" for both in release.STORES.values() for name in both}


# Two public keys that nobody has the private halves of.
KEYS = ",".join(base64.b64encode(bytes([number]) * 32).decode() for number in (1, 2))


def parts_with(*ready):
    """The parts as if these apps were ready. What parts.json says today has to change nothing
    here: these tests run before every release."""
    return {name: {**part, "ready": name in ready or not part["workflow"]}
            for name, part in release.read_parts().items()}


def facts(**changes):
    return {
        "version": "2.0.0", "tag": "aulora-2.0.0", "ref": "refs/tags/aulora-2.0.0",
        "confirmed": "aulora-2.0.0", "strays": [], "stores": STORES,
        "old_track": "alpha",
        "on_main": True, "published": ["aulora-2.0.0-rc.1"], "notes": True, "offer": True,
        "checks": dict.fromkeys(release.WORKFLOWS, "success"), "reviewers": [1], "keys": KEYS,
        "parts": parts_with(*release.APPS), **changes,
    }


class Plan(unittest.TestCase):
    def test_only_a_complete_release_goes_out(self):
        plan, why = release.decide(facts())
        self.assertEqual((plan["publish"], plan["prerelease"], why), (True, False, []))
        self.assertEqual(plan["parts"], ["desktop", "android", "ios"])
        checks = dict.fromkeys(release.WORKFLOWS, "success")
        for change, word in [
            ({"ref": "refs/heads/main"}, "not on a branch"),
            ({"confirmed": "yes"}, "typed out"),
            ({"on_main": False}, "isn't on main"),
            ({"published": ["aulora-2.0.1", "aulora-2.0.2-rc.1"]}, "aulora-2.0.1 is out already, and versions only"),
            ({"published": ["aulora-2.0.0"]}, "nobody may change"),
            ({"stores": {**STORES, "AULORA_ANDROID_TRACK": "alpha"}}, "android would get 2.x"),
            ({"stores": {**STORES, "AULORA_IOS_PAGE": release.OLD_INVITATION + "/"}}, "ios would get"),
            ({"notes": False}, "release-notes-aulora-2.0.0.md"),
            ({"confirmed": "2.0.0"}, "typed out"),
            ({"strays": ["v2.0.0"]}, "delete it first"),
            ({"stores": {**STORES, "AULORA_IOS_GROUP": ""}}, "where ios gets 2.x: AULORA_IOS_GROUP"),
            ({"checks": {**checks, "rust-deploy.yml": "failure"}}, "rust-deploy.yml is failure"),
            ({"checks": {}}, "ci.yml is missing"),
            ({"offer": False}, "source-offer.txt"),
            ({"reviewers": []}, "asks nobody"),
            ({"keys": ""}, "AULORA_RELEASE_KEYS"),
            ({"keys": KEYS.split(",")[0]}, "needs two different keys"),
            ({"keys": f"{KEYS.split(',')[0]} {KEYS.split(',')[0]}"}, "needs two different keys"),
            ({"keys": KEYS[:-6]}, "something else than a public key in place 2"),
            ({"keys": f"{KEYS},c2hvcnQ="}, "something else than a public key in place 3"),
            ({"parts": parts_with()}, "desktop isn't ready"),
        ]:
            with self.assertRaisesRegex(Refused, re.escape(word)):
                release.decide(facts(**change))
            # The same is only said while nobody wants to publish.
            plan, why = release.decide(facts(**{**change, "confirmed": ""}))
            self.assertFalse(plan["publish"])
            self.assertTrue(word == "typed out" or word in "\n".join(why), word)

    def test_nothing_gives_2x_the_old_channels(self):
        stores = {**STORES, "AULORA_ANDROID_TRACK": "alpha", "AULORA_IOS_PAGE": release.OLD_INVITATION}
        with self.assertRaisesRegex(Refused, "android, ios would get 2.x in the channel of 1.x"):
            release.decide(facts(stores=stores, stores_serve_2=True))
        workflow = (release.ROOT / ".github/workflows/rust-release.yml").read_text()
        self.assertNotIn("STORES_SERVE_2", workflow + (release.HERE / "release.py").read_text())

    def test_a_preview_may_lack_parts_and_a_final_version_none(self):
        tag = "aulora-2.0.0-rc.2"
        rc = {"version": "2.0.0-rc.2", "tag": tag, "ref": f"refs/tags/{tag}", "confirmed": tag, "stores": {}}
        for ready in ((), ("desktop",), ("android",), ("ios",), tuple(release.APPS)):
            with self.subTest(ready):
                parts = parts_with(*ready)
                plan, why = release.decide(facts(**rc, parts=parts))
                self.assertEqual((plan["publish"], plan["prerelease"], why), (True, True, []))
                self.assertEqual(plan["parts"], list(ready))
                missing = [name for name in release.APPS if name not in ready]
                if missing:
                    with self.assertRaises(Refused) as refused:
                        release.decide(facts(parts=parts))
                    found = re.findall(r"(\w+) isn't ready", str(refused.exception))
                    self.assertEqual(found, missing)
                else:
                    self.assertTrue(release.decide(facts(parts=parts))[0]["publish"])

    def test_a_run_of_a_part_counts_for_nothing(self):
        def run(title, conclusion, event="workflow_dispatch", status="completed"):
            return {"display_title": title, "conclusion": conclusion, "event": event, "status": status}
        part = run("Only a part: simulation, seed 7", "success")
        self.assertEqual(release.newest([part, run("Rust files", "failure")]), "failure")
        self.assertEqual(release.newest([part, run("Rust files", "success")]), "success")
        waits = run("Rust files", None, status="queued")
        self.assertEqual(release.newest([waits, run("Rust files", "success")]), "queued")
        # It leaves out what the change didn't touch.
        self.assertIsNone(release.newest([part, run("A change", "success", "pull_request")]))
        self.assertIsNone(release.newest([]))

    def test_every_choice_of_a_required_workflow_is_in_its_name(self):
        chosen = 0
        for name in release.WORKFLOWS:
            text = (release.ROOT / ".github/workflows" / name).read_text()
            by_hand = re.search(r"^  workflow_dispatch:\n((?:    .*\n|\n)*)", text, re.M)[1]
            choices = re.findall(r"^      ([\w-]+):", by_hand, re.M)
            title = re.search(r"^run-name: >-\n((?:  .*\n)+)", text, re.M)
            for choice in choices:
                chosen += 1
                self.assertTrue(title and f"inputs.{choice}" in title[1], f"{name}: {choice}")
                self.assertIn(f"format('{release.PART} ", title[1])
        self.assertGreater(chosen, 4)

    def test_only_a_final_version_may_follow_a_newer_preview(self):
        plan, _ = release.decide(facts(published=["aulora-2.0.1-rc.1", "aulora-2.0.0-rc.1"]))
        self.assertTrue(plan["publish"])
        rc = "aulora-2.0.0-rc.1"
        for tag, out, said in [
            ("aulora-2.0.0", ["aulora-2.0.0", "aulora-2.0.1-rc.1"], {"out": True, "beta": False}),
            ("aulora-2.0.0", ["aulora-2.0.0", rc], {"out": True, "beta": True}),
            ("aulora-2.0.0", ["aulora-2.0.1-rc.1"], {"out": False, "beta": False}),
            (rc, [rc], {"out": True, "beta": True}),
        ]:
            self.assertEqual(release.is_out(tag, out), said)
        for tag, out in [("aulora-2.0.0", "aulora-2.0.1"), (rc, "aulora-2.0.0"), (rc, "aulora-2.0.0-rc.2")]:
            with self.assertRaisesRegex(Refused, re.escape(out)):
                release.is_out(tag, [tag, out])

    def test_a_tag_that_begins_with_v_is_refused_at_once(self):
        for tag in ("v2.0.0", "v2.0.0-rc.1", "v1.9.9"):
            env = {"GITHUB_REPOSITORY": "o/r", "GITHUB_REF": f"refs/tags/{tag}", "GITHUB_SHA": "c"}
            with mock.patch.dict("os.environ", env), self.assertRaisesRegex(Refused, "begins with v"):
                release.plan()
        tags = ["v1.9.1", "v2.0.0-rc.1", "v3.0.0", "v2", "aulora-2.0.0", "aulora-2.0", "apps-stable"]
        self.assertEqual(release.strays(tags), ["v2.0.0-rc.1", "v3.0.0"])
        self.assertEqual(release.versions(tags), ["aulora-2.0.0"])

    def test_versions_sort(self):
        given = ["2.0.0-rc.2", "2.0.0-rc.10", "2.0.0", "2.0.1-rc.1", "2.0.1", "2.0.10", "2.1.0"]
        self.assertEqual(sorted(reversed(given), key=release.parse), given)
        self.assertLess(release.parse("2.0.0-1"), release.parse("2.0.0-rc"))
        for bad in ["2.0", "v2.0.0", "2.0.0 ", "02.0.0", "2.0.0\n"]:
            with self.assertRaises(Refused):
                release.parse(bad)

    def test_a_release_says_which_apps_have_no_calls(self):
        ready = parts_with(*release.APPS)
        phones = release.silent(ready, {"AULORA_RELEASE_CALLS": "true"})
        self.assertNotIn("Android", phones)
        # As the digests of our own libwebrtc say it now.
        self.assertEqual(release.silent(ready, {}), [*phones, "Android", "iPhone and iPad"])
        # Nobody misses calls in an app that isn't there.
        self.assertEqual(release.silent(parts_with(), {}), [])
        said = release.no_calls(["Android"])
        about = {"notes": "What is new", "silent": ["Android"], "version": "2.0.0", "repo": "o/r"}
        self.assertTrue(release.front(about, []).startswith(said))
        self.assertTrue(release.front({**about, "silent": []}, []).startswith("What is new"))
        self.assertIn(said, release.page("2.0.0", "b", "r", ready, STORES, ["Android"]))

    def test_the_offer_of_the_source_has_to_be_read_first(self):
        text = release.OFFER.read_text()
        self.assertFalse(release.offered("TO BE READ BY THE OWNER. More\n\nThe source\n"))
        self.assertFalse(release.offered("The source\nWrite to: [ADDRESS OF THE OWNER]\n"))
        self.assertTrue(release.offered("The source\nWrite to: source@example.com\n"))
        # As long as it is a draft, both marks are there.
        self.assertEqual("TO BE READ" in text, "[ADDRESS" in text)
        for image in release.IMAGES:
            self.assertIn(f"aulora-{image}", text)

    def test_every_workflow_exists_and_can_be_started_by_hand(self):
        folder = release.ROOT / ".github/workflows"
        for name in release.WORKFLOWS:
            self.assertIn("workflow_dispatch:", (folder / name).read_text(), name)
        for part in release.read_parts().values():
            if part["workflow"]:
                self.assertIn("workflow_call:", (folder / part["workflow"]).read_text())


def jobs():
    """Every job of every workflow: file, name and text. Read as text, because Python brings
    nothing for YAML, and the form of our workflows is always the same."""
    for file in sorted((release.ROOT / ".github/workflows").glob("*.yml")):
        text = file.read_text().partition("\njobs:\n")[2]
        for job in re.split(r"^(?=  [\w-]+:$)", text, flags=re.M)[1:]:
            yield file.name, re.match(r"  ([\w-]+):", job)[1], job


def steps(text):
    return [step for step in re.split(r"^ +- (?=\w+:|\{)", text, flags=re.M)[1:]]


# Actions that keep something for other runs by themselves, and how each is told not to.
KEEPS = {
    "oven-sh/setup-bun": "no-cache: true",
    "actions/setup-node": "package-manager-cache: false",
    "gradle/actions/setup-gradle": "cache-disabled: true",
    "./.github/actions/setup-js": 'cache: "false"',
}


def untrusted(text):
    """What of these steps could run something that another run or another person has changed."""
    for step in steps(text):
        used = re.search(r"^ *(?:- )?uses: (\S+)", step, re.M)
        if not used:
            continue
        name, _, version = used[1].partition("@")
        if name.startswith("./"):
            inside = (release.ROOT / name / "action.yml").read_text()
            # Its step with the cache is off, as the caller says.
            inside = "".join(
                f"- {part}" for part in steps(inside) if "if: inputs.cache == 'true'" not in part
            ).replace("no-cache: ${{ inputs.cache != 'true' }}", "no-cache: true")
            yield from untrusted(re.sub(r"^- ", "    - ", inside, flags=re.M))
        elif not re.fullmatch(r"[0-9a-f]{40}", version):
            yield f"{used[1]} isn't pinned"
        if "cache" in name:
            yield f"{name} is a cache"
        # The actions that set something up keep a cache if they are asked to.
        elif not name.startswith("./") and re.search(r"(?:^ +|[{,] *)cache: *(?!\"?false\b)\S", step, re.M):
            yield f"{name} is asked for a cache"
        if name in KEEPS and KEEPS[name] not in step:
            yield f"{name} lacks {KEEPS[name]}"


class Keys(unittest.TestCase):
    def test_nothing_from_a_cache_runs_beside_a_key(self):
        guarded = {}
        for file, name, job in jobs():
            # In one line, so that nothing here is overlooked.
            self.assertNotRegex(job, r"(?m)^    environment:\s*$", file)
            where = re.search(r"^    environment: (.+)$", job, re.M)
            if where and re.search("release-signing|rust-release", where[1]):
                guarded[file, name] = job
                self.assertEqual(list(untrusted(job)), [], f"{file}: {name}")
            else:
                # A secret of these environments is empty anywhere else, or it is handed on.
                self.assertNotRegex(job, r"(?m)^          (TAURI_SIGNING|AULORA_RELEASE)_PRIVATE_KEY: ", file)
        # The apps of 1.x trust the same key as those of 2.x.
        for one in [("rust-release-desktop.yml", "signed"), ("rust-release-desktop.yml", "mac-signed"),
                    ("rust-release-android.yml", "sign"), ("rust-release-ios.yml", "sign"),
                    ("rust-release.yml", "publish"), ("desktop-release.yml", "build"),
                    ("mobile-release.yml", "android"), ("mobile-release.yml", "ios")]:
            self.assertIn(one, guarded)

    def test_a_cache_or_a_moving_action_is_found(self):
        pinned = "a" * 40
        for step, said in [
            ("uses: actions/checkout@v7", "actions/checkout@v7 isn't pinned"),
            (f"uses: actions/cache/restore@{pinned}", "actions/cache/restore is a cache"),
            (f"name: Rust\n        uses: Swatinem/rust-cache@{pinned}", "Swatinem/rust-cache is a cache"),
            (f"uses: oven-sh/setup-bun@{pinned}", "oven-sh/setup-bun lacks no-cache: true"),
            (f"uses: actions/setup-python@{pinned}\n        with:\n          cache: pip",
             "actions/setup-python is asked for a cache"),
            (f"uses: actions/setup-java@{pinned}\n        with: {{ java-version: '21', cache: gradle }}",
             "actions/setup-java is asked for a cache"),
            ("uses: ./.github/actions/setup-js", './.github/actions/setup-js lacks cache: "false"'),
        ]:
            self.assertEqual(list(untrusted(f"    steps:\n      - {step}\n      - run: true\n")), [said])

    def test_the_signer_comes_from_the_lock_before_the_key(self):
        job = next(job for file, name, job in jobs() if (file, name) == ("rust-release-desktop.yml", "signed"))
        install = [step for step in steps(job) if "bun install" in step]
        self.assertEqual(len(install), 1)
        self.assertIn("--frozen-lockfile --ignore-scripts", install[0])
        self.assertNotIn("secrets.", install[0])
        # Anything fetched later would run with the key.
        script = (release.RUST / "apps/desktop/packaging/signatures.sh").read_text()
        self.assertNotRegex(re.sub("(?m)^ *#.*", "", script), r"\b(bunx|npx|curl)\b")


def blob(content):
    return {"digest": "sha256:" + hashlib.sha256(content).hexdigest(), "size": len(content)}


def archive(path, arch):
    """As buildx writes one image."""
    layer = f"a layer for {path.name}".encode()
    config = json.dumps({"os": "linux", "architecture": arch}).encode()
    manifest = json.dumps({
        "schemaVersion": 2, "config": blob(config), "layers": [blob(layer)],
    }).encode()
    kind = "application/vnd.oci.image.manifest.v1+json"
    files = {
        "oci-layout": b'{"imageLayoutVersion": "1.0.0"}',
        "index.json": json.dumps({"manifests": [{"mediaType": kind, **blob(manifest)}]}).encode(),
    }
    for content in (layer, config, manifest):
        files["blobs/sha256/" + hashlib.sha256(content).hexdigest()] = content
    with tarfile.open(path, "w") as tar:
        for name, content in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(content)
            tar.addfile(info, io.BytesIO(content))


TAG = "aulora-2.0.0"
# Stand-ins for the tools of the job `publish`. Releases are folders in $STORE/releases.
GH = """#!/usr/bin/env python3
import json, os, pathlib, shutil, sys
store, args = pathlib.Path(os.environ["STORE"]), sys.argv[1:]
with open(store / "log", "a") as log:
    print(*args, file=log)
if args[0] == "api":
    if args[1].endswith("/releases/latest"):
        print("v1.9.2")
    elif "/commits/" in args[1]:
        print(os.environ["GITHUB_SHA"])
    else:
        print(json.dumps([{"tag_name": one.name, "draft": (store / "drafts" / one.name).exists()}
                          for one in (store / "releases").iterdir()]))
    sys.exit()
what, tag = args[1:3]
here, draft = store / "releases" / tag, store / "drafts" / tag
if what == "create":
    here.mkdir()
    if "--draft" in args:
        draft.touch()
elif not here.is_dir() or (what == "upload" and tag == os.environ["BROKEN"]):
    sys.exit(1)
elif what == "upload":
    for file in filter(os.path.isfile, args[3:]):
        shutil.copy(file, here)
elif what == "download":
    shutil.copytree(here, args[args.index("--dir") + 1])
elif what == "edit" and "--draft=false" in args:
    draft.unlink()
"""
CURL = """#!/usr/bin/env python3
import os, pathlib, shutil, sys
store, args = pathlib.Path(os.environ["STORE"]), sys.argv[1:]
url = next(arg for arg in args if arg.startswith("https://"))
_, tag, *file = url.split("/releases/")[1].split("/")
source = store.joinpath("releases", tag, *file)
if not source.exists() or (store / "drafts" / tag).exists():
    sys.exit(22)
out = args[args.index("-o") + 1]
if file and out != "/dev/null":
    shutil.copyfile(source, out)
"""
OPERATOR = """#!/bin/sh
case $2 in
  sign) sha256sum < "$3" > "$3.sig" ;;
  show) echo AULORA_VERSION=2.0.0 ;;
esac
"""
# Those that the steps have, each with what it means here.
CONDITIONS = {
    None: lambda failed, out: not failed,
    "steps.before.outputs.out == 'true'": lambda failed, out: not failed and out.get("out") == "true",
    "steps.before.outputs.out != 'true'": lambda failed, out: not failed and out.get("out") != "true",
    "needs.plan.outputs.prerelease == 'false'": lambda failed, out: not failed,
    "always() && steps.before.outputs.latest": lambda failed, out: bool(out.get("latest")),
}


def scripts():
    """The steps of the job `publish` that run a script: name, condition and script."""
    text = (release.ROOT / ".github/workflows/rust-release.yml").read_text()
    job = text.partition("\n  publish:\n")[2].partition("\n    steps:\n")[2]
    for step in re.split(r"^      - ", job, flags=re.M)[1:]:
        run = re.search(r"^        run: \|\n((?:          .*\n|\n)+)", step + "\n", re.M)
        if run:
            condition = re.search(r"^        if: (.+)$", step, re.M)
            yield re.match("name: (.+)", step)[1], condition and condition[1], textwrap.dedent(run[1])


class Publish(unittest.TestCase):
    """Runs the scripts of the job `publish` against a GitHub made of folders."""

    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)
        tools = self.place / "tools"
        tools.mkdir()
        for name, text in {"gh": GH, "curl": CURL, "skopeo": "#!/bin/sh\n"}.items():
            (tools / name).write_text(text)
            (tools / name).chmod(0o755)
        self.approved = self.place / "approved"
        self.approved.mkdir()
        package = f"https://github.com/owner/Aulora/releases/download/{TAG}/Aulora.deb"
        for name, text in {
            "auloractl-linux-x86_64": OPERATOR,
            "aulora-server.json": "{}",
            "aulora-apps.json": json.dumps({"platforms": {"linux": {"url": package}}}),
            "aulora-apps.md": "The page",
            "RELEASE_NOTES.md": "The notes",
            "install.sh": "The installer",
            "install.ps1": "The one for Windows",
            "Aulora.deb": "A package",
        }.items():
            (self.approved / name).write_text(text)
        release.sums(self.approved)
        digests = json.dumps(dict.fromkeys(release.IMAGES, "sha256:0")).encode()
        with tarfile.open(self.place / "images.tar", "w") as tar:
            entry = tarfile.TarInfo("digests.json")
            entry.size = len(digests)
            tar.addfile(entry, io.BytesIO(digests))
        self.fresh()

    def fresh(self):
        """A GitHub without any release of 2.x."""
        self.store = self.place / "store"
        shutil.rmtree(self.store, ignore_errors=True)
        for name in ("releases", "drafts"):
            (self.store / name).mkdir(parents=True)

    def files(self, tag):
        folder = self.store / "releases" / tag
        return {path.name: path.read_bytes() for path in folder.iterdir()} if folder.exists() else {}

    def attempt(self, broken=""):
        """Runs the job once. Uploads to the release `broken` fail."""
        temp = self.place / "temp"
        shutil.rmtree(temp, ignore_errors=True)
        shutil.copytree(self.approved, temp / "release")
        shutil.copy(self.place / "images.tar", temp)
        (self.store / "log").write_text("")
        output = temp / "output"
        output.touch()
        env = {
            **os.environ, "PATH": f"{self.place / 'tools'}:{os.environ['PATH']}",
            "STORE": str(self.store), "BROKEN": broken, "RUNNER_TEMP": str(temp),
            "GITHUB_OUTPUT": str(output), "GITHUB_WORKSPACE": str(release.ROOT),
            "GITHUB_REPOSITORY": "owner/Aulora", "GH_REPO": "owner/Aulora",
            "GITHUB_REPOSITORY_OWNER": "owner", "GITHUB_ACTOR": "owner", "GITHUB_SHA": "c" * 40,
            "GH_TOKEN": "none", "AULORA_RELEASE_PRIVATE_KEY": "none",
            "VERSION": "2.0.0", "TAG": TAG, "PRERELEASE": "false",
        }
        ran, failed, said = [], False, ""
        for name, condition, script in scripts():
            outputs = dict(line.split("=", 1) for line in output.read_text().splitlines())
            if not CONDITIONS[condition](failed, outputs):
                continue
            done = subprocess.run(
                ["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
                cwd=release.ROOT,
                env={**env, "BEFORE": outputs.get("latest", ""), "BETA": outputs.get("beta", "")},
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            ran.append(name)
            failed = failed or done.returncode != 0
            said += f"{name}: {done.returncode}\n{done.stdout}"
        return ran, failed, said

    def test_a_feed_that_failed_is_finished_by_a_second_attempt(self):
        for broken in ("apps-stable", "server-stable"):
            with self.subTest(broken):
                self.fresh()
                ran, failed, said = self.attempt(broken)
                self.assertTrue(failed, said)
                self.assertIn("Publish", ran)
                public = self.files(TAG)
                self.assertEqual({*public}, {
                    *(path.name for path in self.approved.iterdir()), release.SIGNATURE})
                self.assertEqual(self.files("server-stable"), {})

                ran, failed, said = self.attempt()
                self.assertFalse(failed, said)
                self.assertEqual(self.files("apps-stable"), {"latest.json": public["aulora-apps.json"]})
                # The guides send people here for the installer.
                self.assertEqual(self.files("server-stable"), {name: public[name] for name in (
                    "aulora-server.json", release.SIGNATURE, "install.sh", "install.ps1")})
                # A version that is out is only read.
                self.assertEqual(self.files(TAG), public)
                self.assertNotRegex((self.store / "log").read_text(), f"(upload|edit|create) {TAG}")
                self.assertFalse({"Publish", "Push the images", "Sign what servers look at"} & {*ran})

    def test_a_newer_preview_stops_no_feed_of_a_final_version(self):
        for broken in ("apps-stable", "server-stable", "server-beta"):
            with self.subTest(broken):
                self.fresh()
                ran, failed, said = self.attempt(broken)
                self.assertTrue(failed, said)
                public = self.files(TAG)
                # Before somebody repeats it, the next preview comes out.
                for name, text in {"aulora-2.0.1-rc.1": "The preview", "server-beta": "Leads to the preview"}.items():
                    folder = self.store / "releases" / name
                    folder.mkdir(exist_ok=True)
                    (folder / "aulora-server.json").write_text(text)
                before = self.files("server-beta")
                ran, failed, said = self.attempt()
                self.assertFalse(failed, said)
                self.assertEqual(self.files("apps-stable"), {"latest.json": public["aulora-apps.json"]})
                self.assertEqual(self.files("server-stable")["aulora-server.json"], public["aulora-server.json"])
                # Servers that take previews are further already.
                self.assertEqual(self.files("server-beta"), before)
                self.assertIn("server-beta stays as it is", said)

    def test_each_feed_that_failed_is_finished(self):
        for broken in ("apps-stable", "server-stable", "server-beta"):
            with self.subTest(broken):
                self.fresh()
                self.assertTrue(self.attempt(broken)[1])
                ran, failed, said = self.attempt()
                self.assertFalse(failed, said)
                for feed in ("server-stable", "server-beta"):
                    self.assertEqual(
                        self.files(feed)["aulora-server.json"], self.files(TAG)["aulora-server.json"])

    def test_the_feeds_are_made_without_a_commit(self):
        # GitHub's token may not name one whose workflows differ from those of main.
        made = [line for _, _, script in scripts() for line in script.splitlines() if "gh release create" in line]
        self.assertEqual(len(made), 3)
        for line in made:
            self.assertNotIn("--target", line)

    def test_a_draft_is_filled_again(self):
        ran, failed, said = self.attempt(TAG)
        self.assertTrue(failed, said)
        self.assertEqual(self.files("apps-stable"), {})
        ran, failed, said = self.attempt()
        self.assertFalse(failed, said)
        self.assertIn("Publish", ran)
        self.assertIn(release.SIGNATURE, self.files("server-stable"))

    def test_nothing_leads_to_a_version_that_somebody_changed(self):
        there = self.store / "releases" / TAG
        for name, change in {
            "Aulora.deb": lambda file: file.write_text("Another package"),
            "RELEASE_NOTES.md": lambda file: file.unlink(),
            "another.exe": lambda file: file.write_text("One more"),
            release.SIGNATURE: lambda file: file.unlink(),
        }.items():
            with self.subTest(name):
                self.fresh()
                self.attempt("apps-stable")
                change(there / name)
                ran, failed, said = self.attempt()
                self.assertTrue(failed)
                self.assertIn(f"isn't what was approved: {name}", said)
                self.assertEqual((self.files("apps-stable"), self.files("server-stable")), ({}, {}))

    def test_the_feeds_never_go_back(self):
        self.attempt("server-stable")
        (self.store / "releases/aulora-2.0.1").mkdir()
        ran, failed, said = self.attempt()
        self.assertTrue(failed)
        self.assertIn("aulora-2.0.1 is out by now", said)
        self.assertNotIn("Tell the apps", ran)
        self.assertEqual(self.files("server-stable"), {})


class Files(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)

    def images(self, wrong=False):
        archives = self.place / "archives"
        archives.mkdir()
        for image in release.IMAGES:
            for arch in release.ARCHES:
                archive(archives / f"{image}-{arch}.tar", "amd64" if wrong else arch)
        return archives

    def test_both_processors_become_one_image(self):
        archives = self.images()
        one = release.join_images(archives, self.place / "one", "2.0.0")
        two = release.join_images(archives, self.place / "two", "2.0.0")
        self.assertEqual(one, two, "the digest would differ from run to run")
        layout = self.place / "one/server"
        named = json.loads((layout / "index.json").read_text())["manifests"][0]
        self.assertEqual(named["digest"], one["server"])
        index = json.loads((layout / "blobs/sha256" / one["server"][7:]).read_text())
        found = [m["platform"]["architecture"] for m in index["manifests"]]
        self.assertEqual(found, ["amd64", "arm64"])

    def test_an_image_for_the_wrong_processor_is_refused(self):
        with self.assertRaisesRegex(Refused, "proxy-arm64 is for linux/amd64"):
            release.join_images(self.images(wrong=True), self.place / "out", "2.0.0")

    def given(self, version, parts):
        given = self.place / "in"
        for folder in ("programs", "inventory", "images", "parts", "sources"):
            (given / folder).mkdir(parents=True)
        for name in release.PROGRAMS:
            (given / "programs" / name).write_text(name)
        names = [f"{p}{end}" for p in ("aulora-backend", "aulora-operator", "aulora-web")
                 for end in ("-licenses.txt", ".cdx.json")]
        names += [f"aulora-{i}-{a}{end}" for i in release.IMAGES for a in release.ARCHES
                  for end in (".spdx.json", "-packages.txt")]
        for name in names:
            (given / "inventory" / name).write_text("{}")
        for name in ("aulora-sources-1.tar", "aulora-sources.txt"):
            (given / "sources" / name).write_text(name)
        digests = {image: "sha256:" + "ab" * 32 for image in release.IMAGES}
        (given / "images/digests.json").write_text(json.dumps(digests))
        for name, part in parts.items():
            (given / "parts" / name).mkdir()
            for file in part["files"] if part["ready"] else []:
                (given / "parts" / name / file.format(version=version)).write_text("signed")
        return given

    def assemble(self, version, ready):
        parts = parts_with(*release.APPS if ready else ())
        out = self.place / "out"
        about = {"version": version, "commit": "c" * 40, "date": DATE, "repo": "Me/Aulora",
                 "notes": "What is new", "stores": STORES, "silent": []}
        release.assemble(self.given(version, parts), out, about, parts)
        return out

    def test_a_release_has_everything(self):
        out = self.assemble("2.0.0", ready=True)
        server = json.loads((out / "aulora-server.json").read_text())
        self.assertEqual(server["images"]["server"], "ghcr.io/me/aulora-server@sha256:" + "ab" * 32)
        self.assertEqual(
            set(server) - {"needs"}, {"format", "version", "commit", "publishedAt", "notes", "images"})
        apps = json.loads((out / "aulora-apps.json").read_text())
        self.assertEqual(apps["version"], "2.0.0")
        self.assertEqual(set(apps["platforms"]), {
            "darwin-aarch64", "darwin-x86_64", "windows-x86_64", "linux-x86_64", "linux-x86_64-deb",
        })
        base = "https://github.com/Me/Aulora/releases/download/aulora-2.0.0/"
        for entry in apps["platforms"].values():
            self.assertTrue(entry["url"].startswith(base) and entry["signature"])
            self.assertTrue((out / entry["url"].removeprefix(base)).is_file())
        self.assertEqual(set(apps["needs"]), {"macos", "windows", "android", "ios"})
        page = (out / "aulora-apps.md").read_text()
        for need in apps["needs"].values():
            self.assertRegex(need["version"], r"^\d+(\.\d+)*$")
            # 1.9.2 takes a longer name for no name.
            self.assertTrue(0 < len(need["name"]) <= 60)
            self.assertIn(need["name"], page)
        # Whoever has 1.x may lose what they never sent. No version of it is needed.
        self.assertIn("Send what you have written first", page)
        self.assertNotIn("1.9.2", page)
        for name in re.findall(re.escape(base) + r"([^)]+)", page):
            self.assertTrue((out / name).is_file(), name)
        self.assertEqual(page.count(base), 5)
        self.assertIn(STORES["AULORA_IOS_PAGE"], page)
        self.assertIn(STORES["AULORA_ANDROID_PAGE"], page)
        self.assertIn("\nsh install.sh\n", (out / "RELEASE_NOTES.md").read_text())
        release.sums(out, check=True)
        (out / "install.sh").write_text("another")
        with self.assertRaises(Refused):
            release.sums(out, check=True)

    def test_the_manifest_asks_only_for_what_auloractl_knows(self):
        text = (release.RUST / "crates/operator/src/release.rs").read_text()
        known = re.search(r"^const KNOWN: \[&str; \d+\] = \[(.*?)\];", text, re.M | re.S)[1]
        self.assertLessEqual(set(release.NEEDS), set(re.findall(r'"([^"]+)"', known)))
        with mock.patch.object(release, "NEEDS", ("synthetic",)):
            out = self.assemble("2.0.0", ready=True)
        self.assertEqual(json.loads((out / "aulora-server.json").read_text())["needs"], ["synthetic"])

    def test_the_feed_asks_for_what_the_packages_need(self):
        parts = json.loads((release.HERE / "parts.json").read_text())
        both = []
        for calls in (True, False):
            with mock.patch.object(release, "desktop_calls", lambda: calls):
                both.append({kind: need["version"] for kind, need in release.oldest(parts).items()})
        needs = both[1]
        root = release.ROOT
        mac = (root / ".github/workflows/rust-release-desktop.yml").read_text()
        # With calls and without them. An app that wants more than the feed says would replace one
        # that works, and not start.
        built = re.findall(r"MACOSX_DEPLOYMENT_TARGET: .*features != '' && '([\d.]+)' \|\| '([\d.]+)'", mac)
        self.assertEqual(built, [tuple(each["macos"] for each in both)])
        windows = (root / "rust/apps/desktop/packaging/aulora.nsi").read_text()
        self.assertIn(needs["windows"].rsplit(".", 1)[1], windows)
        phone = (root / "rust/apps/mobile-ios/ios/Info.plist").read_text()
        found = re.search(r"<key>MinimumOSVersion</key>\s*<string>([\d.]+)</string>", phone)
        self.assertEqual(found[1], needs["ios"])

    def test_the_scripts_find_their_program(self):
        out = self.assemble("2.0.0-rc.1", ready=False)
        text = (out / "install.sh").read_text()
        self.assertNotIn("@DIGESTS@", text)
        self.assertIn("version='2.0.0-rc.1'", text)
        # The line of install.sh that looks for it, for each program.
        for name in release.PROGRAMS[:4]:
            listed = text.split("digests='")[1].split("'")[0]
            search = f"s/^\\([0-9a-f]\\{{64\\}}\\)  {name}$/\\1/p"
            done = subprocess.run(["sed", "-n", search], input=listed + "\n", capture_output=True, text=True)
            self.assertEqual(done.stdout.strip(), hashlib.sha256(name.encode()).hexdigest())
        windows = (out / "install.ps1").read_text()
        self.assertRegex(windows, r"[0-9a-f]{64}  auloractl-windows-x86_64\.exe")
        subprocess.run(["sh", "-n", str(out / "install.sh")], check=True)
        self.assertIn("/download/aulora-$version/$name", text)
        self.assertIn("/download/aulora-$Version/$Name", windows)

    def test_a_preview_reaches_nobody_by_itself(self):
        out = self.assemble("2.0.0-rc.1", ready=True)
        self.assertFalse((out / "aulora-apps.md").exists())
        # Its server has to look where previews are. Before 2.0.0 nothing else is there.
        self.assertIn("\nsh install.sh --set AULORA_UPDATE_CHANNEL=beta\n", (out / "RELEASE_NOTES.md").read_text())
        # 1.x looks for this name in whatever is the latest release.
        self.assertFalse((out / "latest.json").exists())

    def test_the_first_server_is_tried_with_previews_only(self):
        # Before 2.0.0 nothing is at the addresses for finished versions.
        checks = (release.ROOT / "docs/rust-redesign/first-server-checks.md").read_text()
        self.assertIn("sh install.sh --set AULORA_UPDATE_CHANNEL=beta", checks)
        for asked in re.findall(r"`(auloractl release show[^`]*)`", checks):
            self.assertIn("/releases/download/server-beta/aulora-server.json", asked)
        self.assertNotRegex(checks, r"releases/(tag|download)/(server|apps)-stable")
        # The version and each image.
        self.assertEqual(len(release.IMAGES) + 1, 6)
        self.assertIn("Six lines that begin with `AULORA_`", checks)
        for names in re.findall(r"for name in ([\w ]+); do", checks):
            self.assertEqual(sorted(names.split()), sorted(release.IMAGES))
        guide = (release.ROOT / "docs/installing-2.md").read_text()
        self.assertIn("releases/tag/server-beta", guide)
        self.assertIn("--set AULORA_UPDATE_CHANNEL=beta", guide)

    def test_what_is_missing_stops_it(self):
        with self.assertRaisesRegex(Refused, "at once"):
            self.assemble("2.0.0", ready=False)

    def crate(self, name, license, files):
        folder = self.place / name
        folder.mkdir()
        for file, text in files.items():
            (folder / file).write_text(text)
        return {"name": name, "version": "1.0.0", "license": license, "source": "registry",
                "manifest_path": str(folder / "Cargo.toml")}

    def test_crates_without_a_text_get_that_of_their_repository(self):
        for name in release.HELD.values():
            text = (release.HERE.parent / f"licenses/web/{name}.txt").read_text()
            self.assertIn("Permission is hereby granted, free of charge", text, name)
        leptos = self.crate("leptos_dom", "MIT", {})
        with self.assertRaises(Refused):
            release.notices([leptos])
        text = release.notices([{**leptos, "repository": "https://github.com/leptos-rs/leptos"}])
        self.assertIn("Greg Johnston", text)
        # Another licence can't be filled in like this.
        other = self.crate("another", "ISC", {})
        with self.assertRaises(Refused):
            release.notices([{**other, "repository": "https://github.com/leptos-rs/leptos"}])

    def test_every_licence_is_there_once(self):
        apache = "Apache License\nVersion 2.0\nthe rest"
        crates = [
            self.crate("a", "MIT/Apache-2.0", {"LICENSE-APACHE": apache, "LICENSE-MIT": "MIT of a"}),
            self.crate("b", "Apache-2.0", {"LICENSE": apache.replace("\n", "\r\n")}),
            self.crate("c", "MIT OR Apache-2.0", {}),
        ]
        text = release.notices(crates)
        self.assertEqual(text.count("the rest"), 1)
        self.assertIn("a 1.0.0\nb 1.0.0\nc 1.0.0, under Apache-2.0", text)
        self.assertIn("A Font\n\nOFL", release.notices(crates, [("A Font", "OFL\n")]))
        for assets in release.ASSETS.values():
            for path in assets.values():
                self.assertTrue((release.RUST / path).is_file(), path)
        parts, texts = release.attributed(crates, [("A Font", "OFL\n")])
        self.assertEqual([part["texts"] for part in parts], [[0, 1], [0], [0], [2]])
        self.assertEqual(texts[1:], ["MIT of a", "OFL"])
        self.assertEqual([part.get("note") for part in parts], [None, None, "under Apache-2.0", None])
        self.assertEqual(parts[0]["license"], "MIT OR Apache-2.0")
        with self.assertRaisesRegex(Refused, "d 1.0.0"):
            release.notices([*crates, self.crate("d", "MIT", {})])
        listed = release.bill(crates, "aulora", "2.0.0", {("a", "1.0.0"): "ff"})["components"]
        self.assertEqual(listed[0]["licenses"], [{"expression": "MIT OR Apache-2.0"}])
        self.assertEqual(listed[0]["hashes"], [{"alg": "SHA-256", "content": "ff"}])

    def test_the_programs_for_linux_name_the_library_that_is_in_them(self):
        [(name, path)] = release.ASSETS["aulora-operator"].items()
        text = (release.RUST / path).read_text()
        self.assertIn("musl as a whole is licensed under", text)
        self.assertIn(text.strip(), release.notices([], [(name, text)]))
        # This version of Rust brings musl 1.2.5. After a newer one, look in its source at
        # src/ci/docker/scripts/musl.sh, and take the text of that version.
        workflow = (release.ROOT / ".github/workflows/rust-release.yml").read_text()
        self.assertIn('rustup toolchain install 1.100.0 --profile minimal --target "$TARGET"', workflow)
        self.assertTrue(name.startswith("musl 1.2.5"))

    def test_the_library_of_rust_is_in_the_notices(self):
        """With the words of the toolchain of 1.100.0, shortened."""
        licences = self.place / "licenses"
        licences.mkdir()
        for name in ("MIT", "Apache-2.0", "LLVM-exception", "Unicode-3.0", "BSD-2-Clause"):
            (licences / f"{name}.txt").write_text(f"text of {name}")
        page = """<a href="#in-tree-files">In-tree files</a><h2 id="in-tree-files">In-tree files</h2>
            <p><b>File/Directory:</b> <code>.</code></p>
            <p><b>Copyright:</b> The Rust Project Developers</p>
            <h2 id="out-of-tree-dependencies">Out-of-tree dependencies</h2>
            <h3>\N{PACKAGE} cfg-if-1.0.4</h3><details><pre>
              &#60;MIT&#62; of cfg-if</pre></details>
            <h3>\N{PACKAGE} wasip2-1.0.2+wasi-0.2.9</h3><details><pre>for others</pre></details>"""
        own, inside = release.described(page, licences, {"cfg_if", "std"})
        self.assertEqual(own[0], "The Rust Standard Library")
        self.assertIn("Copyright: The Rust Project Developers\n\ntext of MIT", own[1])
        self.assertNotIn("<", own[1])
        self.assertEqual(inside, ("cfg-if 1.0.4, in the Rust Standard Library", "<MIT> of cfg-if"))
        with self.assertRaises(Refused):
            release.described("another page", licences, set())

    def test_data_in_our_own_crates_brings_its_notice(self):
        ours = {**self.crate("aulora-client-emoji", "Ours", {}), "source": None}
        folder = self.place / "aulora-client-emoji/licenses"
        folder.mkdir()
        (folder / "GEMOJI.txt").write_text("MIT of gemoji")
        self.assertEqual(release.data(ours), [("GEMOJI, in aulora-client-emoji", "MIT of gemoji")])

    def test_only_what_ships_counts(self):
        def package(name, source=None):
            return {"id": name, "name": name, "version": "1", "source": source}

        def dep(name, kind):
            return {"pkg": name, "dep_kinds": [{"kind": kind}]}
        metadata = {
            "packages": [package("app"), package("used", "r"), package("deep", "r"),
                         package("build", "r"), package("test", "r")],
            "resolve": {"nodes": [
                {"id": "app", "deps": [dep("used", None), dep("build", "build"), dep("test", "dev")]},
                {"id": "used", "deps": [dep("deep", None)]},
                *({"id": name, "deps": []} for name in ("deep", "build", "test")),
            ]},
        }
        names = [p["name"] for p in release.shipped(metadata, "app")]
        self.assertEqual(names, ["app", "deep", "used"])


class Script(unittest.TestCase):
    """install.sh with a download that comes from a folder."""

    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)
        self.bin = self.place / "home/.local/bin"
        programs = []
        for name in release.PROGRAMS[:4]:
            program = self.place / name
            program.write_text('#!/bin/sh\necho "$0 got $*"\nexit 3\n')
            programs.append(program)
        text = release.fill(release.HERE.parent / "install.sh", "2.0.0", programs)
        (self.place / "install.sh").write_text(text)
        fake = self.place / "fake"
        fake.mkdir()
        (fake / "curl").write_text(
            '#!/bin/sh\nfor last; do :; done\n'
            'for word; do case $word in https://*) url=$word ;; esac; done\n'
            f'echo "$url" > "{self.place}/url"\n'
            f'[ ! -e "{self.place}/away" ] || exit 22\n'
            f'cp "{self.place}/${{url##*/}}" "$last"\n')
        (fake / "curl").chmod(0o755)

    def run_it(self, path=""):
        env = {"HOME": str(self.place / "home"),
               "PATH": f"{self.place}/fake:{path}/usr/bin:/bin"}
        return subprocess.run(["sh", str(self.place / "install.sh"), "--yes", "--set", "A=b c"],
                              env=env, capture_output=True, text=True)

    def test_it_installs_what_was_released_and_hands_on_the_rest(self):
        done = self.run_it()
        self.assertEqual(done.returncode, 3, done.stderr)
        self.assertIn(f"{self.bin}/auloractl got install --yes --set A=b c", done.stdout)
        self.assertIn(f'export PATH="{self.bin}:$PATH"', done.stdout)
        url = (self.place / "url").read_text().strip()
        self.assertRegex(url, "^https://github.com/[^/]+/Aulora/releases/download/aulora-2.0.0/")
        # Whoever has the folder in the PATH needs no advice.
        self.assertNotIn("export PATH", self.run_it(f"{self.bin}:").stdout)
        self.assertEqual([file.name for file in self.bin.iterdir()], ["auloractl"])

    def test_another_byte_or_no_answer_installs_nothing(self):
        for program in self.place.glob("auloractl-*"):
            program.write_text(program.read_text() + "\n")
        done = self.run_it()
        self.assertEqual(done.returncode, 1)
        self.assertIn("isn't the released program", done.stderr)
        self.assertNotIn("got install", done.stdout)
        self.assertEqual(list(self.bin.iterdir()), [])
        (self.place / "away").touch()
        done = self.run_it()
        self.assertEqual(done.returncode, 1)
        self.assertIn("can't be downloaded", done.stderr)
        self.assertEqual(list(self.bin.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
