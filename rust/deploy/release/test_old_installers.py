"""Releases of 2.x must stay invisible to 1.x. This runs the installers and the updater
of the published 1.x releases, taken from their tags, in a repository that has 2.x too.

It needs Git with the tags v1.*, bash, Node 22.18 or newer, and pwsh. Without pwsh it
leaves out install.ps1, but never in CI.
"""
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

import release

KNOWN = {"v1.7.0", "v1.7.1", "v1.8.0", "v1.9.0", "v1.9.1"}
NEW = ("aulora-2.0.0-rc.1", "aulora-2.0.0", "aulora-2.10.0", "server-stable", "server-beta",
       "apps-stable")
WORK = """
const [file, channel, releases, latest] = process.argv.slice(2);
const { loadPublishedRelease, planWorkspaceUpdate } = await import(file);
const answer = (body) => new Response(JSON.stringify(body));
const found = await loadPublishedRelease({
  manifestUrl: "https://example.com/latest.json",
  githubRepo: "o/r",
  channel,
  fetchImpl: async (url) => {
    if (url.endsWith("latest.json")) return new Response("", { status: 503 });
    if (url.endsWith("/releases/latest")) return answer(JSON.parse(latest));
    return answer(JSON.parse(releases));
  },
});
const { gitTag, updateAvailable } = planWorkspaceUpdate({
  sourceVersion: "1.0.0", channel, manifest: found.manifest, githubRelease: found.githubRelease,
});
console.log(JSON.stringify({ gitTag, updateAvailable }));
"""


def run(*args, cwd=None, **more):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("AULORA_", "GIT_"))}
    who = {f"GIT_{role}_{what}": "test@example.com" for role in ("AUTHOR", "COMMITTER")
           for what in ("NAME", "EMAIL")}
    env |= who | {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_SYSTEM": os.devnull}
    done = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, **more)
    if done.returncode:
        raise AssertionError(f"{args}: {done.stdout}{done.stderr}")
    return done.stdout.strip()


def old(tag, path):
    return run("git", "-C", str(release.ROOT), "show", f"{tag}:{path}")


def olds():
    """Every release of 1.x whose installer looks for tags."""
    tags = run("git", "-C", str(release.ROOT), "tag", "--list", "v1.*").split()
    return [t for t in tags if release.VERSION.fullmatch(t[1:]) and (1, 7) <= release.parse(t[1:])[:2]]


def until_docker(script, call, end):
    """The installer up to the point where it has its version. What follows needs Docker."""
    begin = script.index(call) + len(call)
    return script[:script.index(end, begin)] + "\n"


class Installers(unittest.TestCase):
    def setUp(self):
        place = tempfile.TemporaryDirectory()
        self.addCleanup(place.cleanup)
        self.place = pathlib.Path(place.name)
        self.assertLessEqual(KNOWN, set(olds()), "fetch the tags v1.* first")

    def installed(self, name, tag, script, command, extra=()):
        """Runs it on main, after 1.x and 2.x were released, and says where it ended."""
        place = self.place / name
        source, clone = place / "source", place / "clone"
        source.mkdir(parents=True)
        run("git", "init", "-q", "-b", "main", cwd=source)
        for text, tags in ((tag, ["v1.0.0", tag]), ("2.x", [*NEW, *extra]), ("later", [])):
            (source / script[0]).write_text(script[1])
            (source / "about").write_text(text)
            run("git", "add", "-A", cwd=source)
            run("git", "commit", "-q", "-m", text, cwd=source)
            for one in tags:
                run("git", "tag", one, cwd=source)
        run("git", "clone", "-q", "--no-local", str(source), str(clone))
        run(*command, str(clone / script[0]), cwd=clone)
        return (clone / "about").read_text()

    def check(self, path, call, end, command):
        for tag in olds():
            with self.subTest(tag):
                script = (path, until_docker(old(tag, path), call, end))
                self.assertEqual(self.installed(f"{tag}-is", tag, script, command), tag)
                # Otherwise this test would prove nothing.
                wrong = self.installed(f"{tag}-was", tag, script, command, ["v2.0.0"])
                self.assertEqual(wrong, "2.x")

    def test_install_sh_stays_on_1x(self):
        self.check("install.sh", "\nensure_release_checkout\n", "command -v docker", ["bash"])

    def test_install_ps1_stays_on_1x(self):
        if not shutil.which("pwsh") and "CI" not in os.environ:
            self.skipTest("there is no pwsh here")
        command = ["pwsh", "-NoProfile", "-File"]
        self.check("install.ps1", "\nInitialize-ReleaseCheckout\n", "\n", command)

    def test_the_updater_stays_on_1x(self):
        work = self.place / "ask.mjs"
        work.write_text(WORK)
        for tag in olds():
            file = self.place / f"{tag}.ts"
            file.write_text(old(tag, "packages/core/src/updates.ts"))

            def offered(channel, tags, latest):
                about = [{"tag_name": t, "prerelease": "-rc" in t} for t in tags]
                answer = run("node", str(work), file.as_uri(), channel, json.dumps(about),
                             json.dumps({"tag_name": latest}))
                return json.loads(answer.splitlines()[-1])
            with self.subTest(tag):
                stays = {"gitTag": tag, "updateAvailable": True}
                self.assertEqual(offered("stable", [], tag), stays)
                self.assertEqual(offered("beta", [*NEW, tag, "v1.0.0"], tag), stays)
                # Even if somebody marks 2.x as the latest by mistake, it isn't offered.
                nothing = {"gitTag": None, "updateAvailable": False}
                self.assertEqual(offered("stable", [], "aulora-2.0.0"), nothing)
                wrong = {"gitTag": "v2.0.0-rc.1", "updateAvailable": True}
                self.assertEqual(offered("beta", ["v2.0.0-rc.1", tag], tag), wrong)


class Names(unittest.TestCase):
    def test_nothing_of_ours_uses_a_tag_or_an_address_of_1x(self):
        """The scripts and the workflows that send people somewhere."""
        root = release.ROOT
        files = [root / f".github/workflows/rust-{name}.yml" for name in ("release", "deploy")]
        files += [root / f"rust/deploy/{name}" for name in ("install.sh", "install.ps1")]
        for path in files:
            text = path.read_text()
            # The workflow may ask GitHub which one is the latest, to see that it is 1.x.
            wrong = re.findall(r"(?<!\$GH_REPO/)releases/latest|\bv2\.0|refs/tags/v2|download/v\$", text)
            self.assertEqual(wrong, [], path.name)
        # The only `--latest` gives the place back to 1.x.
        found = re.findall(r"gh release edit \S+.* --latest(?!=false)", files[0].read_text())
        self.assertEqual(found, ['gh release edit "$BEFORE" --latest'])

    def test_apps_are_out_before_servers_lead_there(self):
        text = (release.ROOT / ".github/workflows/rust-release.yml").read_text()
        steps = ["Publish", "Tell the apps", "Tell the servers", "1.x still finds 1.x"]
        places = [text.index(f"      - name: {step}\n") for step in steps]
        self.assertEqual(places, sorted(places))
        # A preview reaches only the servers that asked for one, and no app.
        servers = text[places[2]:places[3]]
        self.assertIn('if [ "$PRERELEASE" = false ]; then\n            tell server-stable ', servers)
        # Every version goes to server-beta, so that comes after the block above and not in it. But
        # never an older one than what is there: `release.py out` says so in BETA.
        block = (r'\n {10}fi\n {10}#[^\n]+\n {10}if \[ "\$BETA" = true \]; then\n'
                 r"            tell server-beta ")
        self.assertRegex(servers, block)
        self.assertIn("BETA: ${{ steps.before.outputs.beta }}\n", servers)
        for feed in ("server-stable", "server-beta"):
            self.assertEqual(servers.count(f"tell {feed} "), 1, feed)
        self.assertIn("if: needs.plan.outputs.prerelease == 'false'", text[places[1]:places[2]])
        # These two addresses are built into 1.9.2.
        self.assertIn("download/apps-stable/latest.json", text)
        self.assertIn('at=https://github.com/$GH_REPO/releases\n', text)
        self.assertIn('"$at/tag/apps-stable"', text)


if __name__ == "__main__":
    unittest.main()
