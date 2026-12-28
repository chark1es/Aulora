"""Tests of release.py, without a network and without a build."""
import hashlib
import io
import json
import pathlib
import re
import subprocess
import tarfile
import tempfile
import unittest
from unittest import mock

import release
from release import Refused

DATE = "2026-12-28T00:00:00Z"
STORES = {name: f"https://example.com/{name}" for both in release.STORES.values() for name in both}


def facts(**changes):
    parts = {name: {**part, "ready": True} for name, part in release.read_parts().items()}
    return {
        "version": "2.0.0", "tag": "aulora-2.0.0", "ref": "refs/tags/aulora-2.0.0",
        "confirmed": "aulora-2.0.0", "strays": [], "stores": STORES,
        "old_track": "alpha", "stores_serve_2": False,
        "on_main": True, "published": ["aulora-2.0.0-rc.1"], "notes": True,
        "checks": dict.fromkeys(release.WORKFLOWS, "success"), "reviewers": [1], "keys": "key",
        "parts": parts, "last_1x": "1.9.2", **changes,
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
            ({"published": ["aulora-2.0.1"]}, "only go up"),
            ({"published": ["aulora-2.0.0"]}, "nobody may change"),
            ({"stores": {**STORES, "AULORA_ANDROID_TRACK": "alpha"}}, "android would get 2.x"),
            ({"stores": {**STORES, "AULORA_IOS_PAGE": release.OLD_INVITATION + "/"}}, "ios would get"),
            ({"notes": False}, "release-notes-aulora-2.0.0.md"),
            ({"confirmed": "2.0.0"}, "typed out"),
            ({"strays": ["v2.0.0"]}, "delete it first"),
            ({"stores": {**STORES, "AULORA_IOS_GROUP": ""}}, "where ios gets 2.x: AULORA_IOS_GROUP"),
            ({"checks": {**checks, "rust-deploy.yml": "failure"}}, "rust-deploy.yml is failure"),
            ({"checks": {}}, "ci.yml is missing"),
            ({"reviewers": []}, "asks nobody"),
            ({"keys": ""}, "AULORA_RELEASE_KEYS"),
            ({"parts": release.read_parts()}, "desktop isn't ready"),
            ({"last_1x": None}, "nobody could move"),
        ]:
            with self.assertRaisesRegex(Refused, re.escape(word)):
                release.decide(facts(**change))
            # The same is only said while nobody wants to publish.
            plan, why = release.decide(facts(**{**change, "confirmed": ""}))
            self.assertFalse(plan["publish"])
            self.assertTrue(word == "typed out" or word in "\n".join(why), word)

    def test_the_owner_may_give_2x_the_old_channels(self):
        stores = {**STORES, "AULORA_ANDROID_TRACK": "alpha", "AULORA_IOS_PAGE": release.OLD_INVITATION}
        plan, _ = release.decide(facts(stores=stores, stores_serve_2=True))
        self.assertTrue(plan["publish"])

    def test_a_preview_may_lack_parts(self):
        tag = "aulora-2.0.0-rc.2"
        rc = {"version": "2.0.0-rc.2", "tag": tag, "ref": f"refs/tags/{tag}", "confirmed": tag,
              "parts": release.read_parts(), "last_1x": None, "stores": {}}
        plan, _ = release.decide(facts(**rc))
        self.assertEqual((plan["publish"], plan["prerelease"], plan["parts"]), (True, True, []))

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

    def test_the_import_says_which_1x_it_takes(self):
        self.assertIsNone(release.last_1x("pub const RELEASE: Option<(&str, &str)> = None;"))
        known = 'pub const RELEASE: Option<(&str, &str)> =\n Some(("1.9.2", "%s"));' % ("a" * 40)
        self.assertEqual(release.last_1x(known), "1.9.2")
        release.last_1x()  # As it is written now.

    def test_every_workflow_exists_and_can_be_started_by_hand(self):
        folder = release.ROOT / ".github/workflows"
        for name in release.WORKFLOWS:
            self.assertIn("workflow_dispatch:", (folder / name).read_text(), name)
        for part in release.read_parts().values():
            if part["workflow"]:
                self.assertIn("workflow_call:", (folder / part["workflow"]).read_text())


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
        for folder in ("programs", "inventory", "images", "parts"):
            (given / folder).mkdir(parents=True)
        for name in release.PROGRAMS:
            (given / "programs" / name).write_text(name)
        names = [f"{p}{end}" for p in ("aulora-backend", "aulora-operator", "aulora-web")
                 for end in ("-licenses.txt", ".cdx.json")]
        names += [f"aulora-{i}-{a}.spdx.json" for i in release.IMAGES for a in release.ARCHES]
        for name in names:
            (given / "inventory" / name).write_text("{}")
        digests = {image: "sha256:" + "ab" * 32 for image in release.IMAGES}
        (given / "images/digests.json").write_text(json.dumps(digests))
        for name, part in parts.items():
            (given / "parts" / name).mkdir()
            for file in part["files"] if part["ready"] else []:
                (given / "parts" / name / file.format(version=version)).write_text("signed")
        return given

    def assemble(self, version, ready):
        parts = {n: {**p, "ready": ready} for n, p in release.read_parts().items()}
        out = self.place / "out"
        about = {"version": version, "commit": "c" * 40, "date": DATE, "repo": "Me/Aulora",
                 "notes": "What is new", "stores": STORES}
        release.assemble(self.given(version, parts), out, about, parts)
        return out

    def test_a_release_has_everything(self):
        out = self.assemble("2.0.0", ready=True)
        server = json.loads((out / "aulora-server.json").read_text())
        self.assertEqual(server["images"]["server"], "ghcr.io/me/aulora-server@sha256:" + "ab" * 32)
        self.assertEqual(set(server), {"format", "version", "commit", "publishedAt", "notes", "images"})
        apps = json.loads((out / "aulora-apps.json").read_text())
        self.assertEqual(apps["version"], "2.0.0")
        self.assertEqual(set(apps["platforms"]), {
            "darwin-aarch64", "darwin-x86_64", "windows-x86_64", "linux-x86_64", "linux-x86_64-deb",
        })
        base = "https://github.com/Me/Aulora/releases/download/aulora-2.0.0/"
        for entry in apps["platforms"].values():
            self.assertTrue(entry["url"].startswith(base) and entry["signature"])
            self.assertTrue((out / entry["url"].removeprefix(base)).is_file())
        page = (out / "aulora-apps.md").read_text()
        for name in re.findall(re.escape(base) + r"([^)]+)", page):
            self.assertTrue((out / name).is_file(), name)
        self.assertEqual(page.count(base), 5)
        self.assertIn(STORES["AULORA_IOS_PAGE"], page)
        self.assertIn(STORES["AULORA_ANDROID_PAGE"], page)
        release.sums(out, check=True)
        (out / "install.sh").write_text("another")
        with self.assertRaises(Refused):
            release.sums(out, check=True)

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
        # 1.x looks for this name in whatever is the latest release.
        self.assertFalse((out / "latest.json").exists())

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
