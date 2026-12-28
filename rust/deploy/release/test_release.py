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

import release
from release import Refused

DATE = "2026-12-28T00:00:00Z"


def facts(**changes):
    parts = {name: {**part, "ready": True} for name, part in release.read_parts().items()}
    return {
        "version": "2.0.0", "tag": "v2.0.0", "ref": "refs/tags/v2.0.0", "confirmed": "v2.0.0",
        "on_main": True, "published": ["v1.9.1", "v2.0.0-rc.1"], "notes": True,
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
            ({"published": ["v2.0.1"]}, "only go up"),
            ({"published": ["v2.0.0"]}, "nobody may change"),
            ({"notes": False}, "release-notes-v2.0.0.md"),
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

    def test_a_preview_may_lack_parts(self):
        rc = {"version": "2.0.0-rc.2", "tag": "v2.0.0-rc.2", "ref": "refs/tags/v2.0.0-rc.2",
              "confirmed": "v2.0.0-rc.2", "parts": release.read_parts(), "last_1x": None}
        plan, _ = release.decide(facts(**rc))
        self.assertEqual((plan["publish"], plan["prerelease"], plan["parts"]), (True, True, []))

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
        names = [f"{p}{end}" for p in ("aulora-backend", "aulora-operator")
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

    def assemble(self, version, ready, old="1.9.2"):
        parts = {n: {**p, "ready": ready} for n, p in release.read_parts().items()}
        out = self.place / "out"
        about = {"version": version, "commit": "c" * 40, "date": DATE, "repo": "Me/Aulora",
                 "notes": "What is new"}
        release.assemble(self.given(version, parts), out, about, parts, old)
        return out

    def test_a_release_has_everything_and_1x_servers_stay(self):
        out = self.assemble("2.0.0", ready=True)
        server = json.loads((out / "aulora-server.json").read_text())
        self.assertEqual(server["images"]["server"], "ghcr.io/me/aulora-server@sha256:" + "ab" * 32)
        self.assertEqual(set(server), {"format", "version", "commit", "publishedAt", "notes", "images"})
        latest = json.loads((out / "latest.json").read_text())
        self.assertEqual(latest["version"], "2.0.0")
        self.assertEqual(latest["workspace"], {"version": "1.9.2", "gitTag": "v1.9.2"})
        self.assertEqual(len(latest["platforms"]), 4)
        self.assertTrue(all(p["url"].startswith("https://") for p in latest["platforms"].values()))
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

    def test_a_preview_reaches_nobody_by_itself(self):
        out = self.assemble("2.0.0-rc.1", ready=True)
        self.assertFalse((out / "latest.json").exists())
        self.assertTrue((out / "preview.json").exists())

    def test_what_is_missing_stops_it(self):
        with self.assertRaisesRegex(Refused, "at once"):
            self.assemble("2.0.0", ready=False)

    def test_without_the_last_1x_no_app_is_updated(self):
        with self.assertRaisesRegex(Refused, "offered 2.0"):
            self.assemble("2.0.0", ready=True, old=None)

    def crate(self, name, license, files):
        folder = self.place / name
        folder.mkdir()
        for file, text in files.items():
            (folder / file).write_text(text)
        return {"name": name, "version": "1.0.0", "license": license, "source": "registry",
                "manifest_path": str(folder / "Cargo.toml")}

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
        with self.assertRaisesRegex(Refused, "d 1.0.0"):
            release.notices([*crates, self.crate("d", "MIT", {})])
        listed = release.bill(crates, "aulora", "2.0.0", {("a", "1.0.0"): "ff"})["components"]
        self.assertEqual(listed[0]["licenses"], [{"expression": "MIT OR Apache-2.0"}])
        self.assertEqual(listed[0]["hashes"], [{"alg": "SHA-256", "content": "ff"}])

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


if __name__ == "__main__":
    unittest.main()
