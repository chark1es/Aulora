import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from attempts import fresh, selection


class Selection(unittest.TestCase):
    def test_failure_warning_and_slower_first_clean(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (fresh(root) / "database.csv").touch()
            for warned, latency, attempts in [(True, 1, 1100), (False, 10, 1101),
                                              (False, 120, 1100), (False, 80, 1100)]:
                out = fresh(root)
                self.assertFalse((out / "database.csv").exists())
                (out / "build.json").touch()
                signal = {"warned": warned, "contended": False, "instrumentation_ready": True}
                report = {"attempts": attempts, "contention": signal, "p95_ms_including_error": latency}
                (out / "report.json").write_text(json.dumps(report))
            result = selection(root)
            self.assertEqual(result["retained"], 4)
            self.assertEqual((result["completed"], result["total"]), (4, 5))
            self.assertEqual(result["p95_ms"], [1, 10, 120, 80])
            self.assertEqual(result["median_p95_ms"], 45)


class Driver(unittest.IsolatedAsyncioTestCase):
    async def test_wait_for_last_screen_on_both_clients(self):
        import asyncio
        from run import drain_screens
        from reduce import ViewportOverflow

        with TemporaryDirectory() as tmp:
            paths = [Path(tmp) / member for member in ("mira", "theo")]
            prefix = "delivery,last,1000,1\ninsert,last,999,1000\n"
            paint = "visible,1,1,42,last\npaint,42,2\n"
            screen = "screen,1,1,42,3\n"
            paths[0].write_text(prefix + paint + screen)
            paths[1].write_text(prefix)
            with self.assertRaisesRegex(ViewportOverflow, "theo.*unpainted.*last"):
                await drain_screens(paths, {"last"}, .02)
            paths[1].write_text(prefix + paint + "screen,1,1,41,3\nscreen,1,1,42,")
            with self.assertRaisesRegex(TimeoutError, "theo.*last.*42"):
                await drain_screens(paths, {"last"}, .02)
            asyncio.get_running_loop().call_later(.02, paths[1].write_text, prefix + paint + screen)
            await drain_screens(paths, {"last"}, 1)

    async def test_failed_enqueue_aborts_wait(self):
        from run import wait_for

        with TemporaryDirectory() as tmp:
            sender = Path(tmp) / "mira"
            sender.write_text("entry,m0b-v12-0033,42\ndriver-error,outbox full\n")
            with self.assertRaisesRegex(RuntimeError, "workload driver failed"):
                await wait_for(lambda: False, 1, sender)


class Archives(unittest.TestCase):
    def test_rewritten_ledger_and_zip_fail(self):
        from shutil import copytree
        from zipfile import ZipFile

        from provenance import REPORT, ROOT, verify_series

        root = ROOT / REPORT
        ledger = json.loads((root / "attempts.json").read_text())
        revision = next(rev for rev in ledger if rev.startswith("10b4e6c8"))
        trials = ledger[revision]["mira"]
        path = Path("supplemental") / revision[:8] / "mira"
        with TemporaryDirectory() as tmp:
            dest = Path(tmp)
            copytree(root / path, dest / path)
            verify_series(dest, revision, "mira", trials, False)
            with self.assertRaisesRegex(ValueError, "ledger mismatch"):
                verify_series(dest, revision, "mira", trials | {"retained": 1}, False)
            with ZipFile(dest / path / "1/traces.zip", "a") as archive:
                archive.writestr("extra.csv", "extra")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                verify_series(dest, revision, "mira", trials, False)



class RetainedPair(unittest.TestCase):
    """The top-level pair follows the ledger record and its own series."""

    def setUp(self):
        import os
        import subprocess

        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name) / "rust"
        self.report = self.repo / "evidence/m0b"
        self.report.mkdir(parents=True)
        env = os.environ | {"GIT_AUTHOR_NAME": "m0b", "GIT_AUTHOR_EMAIL": "m0b@example.invalid",
                            "GIT_COMMITTER_NAME": "m0b", "GIT_COMMITTER_EMAIL": "m0b@example.invalid",
                            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        def run(*args, date=None):
            dated = env | ({"GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date} if date else {})
            return subprocess.run(["git", *args], cwd=self.repo, env=dated, check=True,
                                  stdout=subprocess.PIPE, text=True).stdout.strip()
        self.run = run
        self.run("init", "-q", "-b", "main", tmp.name)

    def commit(self, current=None, date=None, **files):
        if current:
            (self.report / "current.txt").write_text(current + "\n")
        for name, text in files.items():
            path = self.report / name.replace("__", "/")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        self.run("add", "-A")
        self.run("commit", "-q", "--allow-empty", "-m", "evidence", date=date)
        return self.trees()

    def trees(self):
        if not (self.report / "mira").exists():
            return None
        return {sender: self.run("rev-parse", f"HEAD:rust/evidence/m0b/{sender}") for sender in ("mira", "theo")}

    def verify(self, trees, paired, history=True):
        from provenance import verify_retained

        verify_retained(trees, paired, history, self.repo)

    def test_pair_that_moved_with_its_record_passes(self):
        old, new, later = "a" * 40, "b" * 40, "c" * 40
        first = self.commit(old, mira__report="old mira", theo__report="old theo")
        moved = self.commit(new, mira__report="new mira", theo__report="new theo")
        self.verify(moved, new)
        self.assertEqual(self.commit(later, notes="unpaired build"), moved)
        self.verify(moved, new)
        # The old pair is no longer present, so its record fails.
        with self.assertRaisesRegex(ValueError, "changed in mira"):
            self.verify(first, old)

    def test_modified_pair_fails_with_or_without_a_new_record(self):
        paired, later = "a" * 40, "c" * 40
        trees = self.commit(paired, mira__report="mira", theo__report="theo")
        self.commit(later, notes="unpaired build")
        edited = self.commit(theo__report="edited theo")
        with self.assertRaisesRegex(ValueError, "changed in theo"):
            self.verify(trees, paired)
        # Updating the record with the edit cannot hide it from history.
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(edited, paired)
        # Nor can naming the paired build current again for that commit.
        self.commit(paired, theo__report="edited again")
        restored = self.commit(later)
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(restored, paired)
        # Without history, only the record binds the trees.
        self.verify(restored, paired, history=False)

    def test_record_that_does_not_match_fails(self):
        from provenance import retained_trees

        paired, later = "a" * 40, "c" * 40
        trees = self.commit(paired, mira__report="mira", theo__report="theo")
        self.commit(later, notes="unpaired build")
        with self.assertRaisesRegex(ValueError, "changed in mira"):
            self.verify(trees | {"mira": trees["theo"]}, paired)
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(trees, later)
        summary = {"retained": 1, "attempts": [], "completed": 1, "total": 1}
        ledger = {paired: {s: summary | {"tree": trees[s]} for s in trees}, later: {s: summary for s in trees}}
        self.assertEqual(retained_trees(ledger, paired), (trees, {paired: {s: summary for s in trees},
                                                                  later: {s: summary for s in trees}}))
        for broken in ({paired: ledger[paired] | {"theo": summary}, later: ledger[later]},
                       {paired: ledger[paired], later: ledger[later] | {"mira": summary | {"tree": trees["mira"]}}},
                       {paired: ledger[paired] | {"theo": summary | {"tree": "THEO"}}, later: ledger[later]}):
            with self.assertRaisesRegex(ValueError, "tree"):
                retained_trees(broken, paired)

    PAIRED, LATER = "a" * 40, "c" * 40

    def side_branch_edit(self, date=None):
        """Fork while the pair is current, supersede it on main, then merge an edit."""
        self.commit("0" * 40, notes="before")
        self.commit(self.PAIRED, mira__report="mira", theo__report="theo")
        self.run("branch", "side")
        self.commit(self.LATER, notes="unpaired build")
        self.run("checkout", "-q", "side")
        self.commit(theo__report="edited theo", date=date)
        self.run("checkout", "-q", "main")
        self.run("merge", "-q", "--no-edit", "side")
        return self.trees()

    def test_merge_from_a_side_branch_forked_inside_the_span_fails(self):
        edited = self.side_branch_edit()
        # Default log simplification follows the side branch through the merge.
        last = self.run("log", "-1", "--format=%H", "HEAD", "--", "evidence/m0b/theo")
        self.assertEqual(last, self.run("rev-parse", "side"))
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(edited, self.PAIRED)

    def test_backdated_commits_cannot_reorder_the_span(self):
        edited = self.side_branch_edit(date="2001-01-01T00:00:00")
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(edited, self.PAIRED)
        # A later build dated before the pair began still ends its span.
        self.setUp()
        self.commit("0" * 40, notes="before")
        trees = self.commit(self.PAIRED, mira__report="mira", theo__report="theo")
        self.run("branch", "build")
        self.run("checkout", "-q", "build")
        self.commit(self.LATER, date="2001-01-01T00:00:00")
        self.run("checkout", "-q", "main")
        self.verify(trees, self.PAIRED)
        edited = self.commit(theo__report="edited theo")
        self.run("merge", "-q", "--no-edit", "build")
        self.assertEqual(self.trees(), edited)
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(edited, self.PAIRED)

    def test_pair_that_changes_inside_its_span_then_a_later_build_passes(self):
        self.commit("0" * 40, notes="before")
        self.commit(self.PAIRED, mira__report="first mira", theo__report="first theo")
        trees = self.commit(theo__report="second theo")
        self.commit(self.LATER, notes="unpaired build")
        self.assertEqual(self.commit(notes="more notes"), trees)
        self.verify(trees, self.PAIRED)

    def test_edit_in_the_commit_that_supersedes_the_pair_fails(self):
        self.commit(notes="before")
        self.commit(self.PAIRED, mira__report="mira", theo__report="theo")
        # One commit names a later build, swaps the report and the record.
        swapped = self.commit(self.LATER, theo__report="swapped theo")
        with self.assertRaisesRegex(ValueError, "outside its build's series"):
            self.verify(swapped, self.PAIRED)

    def test_commit_without_a_current_build_is_a_clean_error(self):
        trees = self.commit(self.PAIRED, mira__report="mira", theo__report="theo")
        self.report.joinpath("current.txt").unlink()
        self.commit(notes="lost the current build")
        with self.assertRaisesRegex(ValueError, "current.txt is missing"):
            self.verify(trees, self.PAIRED)


class SupersededSeries(RetainedPair):
    """A superseded build's trials and ledger entry are frozen."""

    OLD, NEW = "a" * 40, "c" * 40
    SERIES = "supplemental__aaaaaaaa__mira__1__"

    def ledger(self, **entries):
        return {"attempts.json": json.dumps(entries)}

    def entry(self, total=1, **mira):
        return {"mira": {"total": total, "retained": None} | mira, "theo": {"total": 0, "retained": None}}

    def check(self, current=None):
        from provenance import verify_superseded

        ledger = json.loads((self.report / "attempts.json").read_text())
        verify_superseded(ledger, current or self.NEW, True, self.repo)

    def two_builds(self):
        self.commit(notes="before")
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 120"}, **self.ledger(**{self.OLD: self.entry()}))
        self.commit(self.NEW, **self.ledger(**{self.OLD: self.entry(), self.NEW: self.entry(0)}))
        self.check()

    def test_edited_superseded_supplemental_trial_fails(self):
        self.two_builds()
        # The trial, its digest and the summary are rewritten consistently.
        self.commit(**{self.SERIES + "report.json": "p95 80", self.SERIES + "build.json": "digest"},
                    **self.ledger(**{self.OLD: self.entry(p95=[80]), self.NEW: self.entry(0)}))
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            self.check()

    def test_edited_superseded_ledger_summary_fails(self):
        self.two_builds()
        self.commit(**self.ledger(**{self.OLD: self.entry(retained=1), self.NEW: self.entry(0)}))
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            self.check()
        # Nor may the commit naming the next build change it.
        self.setUp()
        self.commit(notes="before")
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 120"}, **self.ledger(**{self.OLD: self.entry()}))
        self.commit(self.NEW, **{self.SERIES + "report.json": "p95 80"},
                    **self.ledger(**{self.OLD: self.entry(p95=[80]), self.NEW: self.entry(0)}))
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            self.check()

    def test_change_inside_the_span_passes(self):
        self.commit(notes="before")
        self.commit(self.OLD, **{self.SERIES + "report.json": "p95 120"}, **self.ledger(**{self.OLD: self.entry()}))
        self.commit(**{self.SERIES + "report.json": "p95 80", "supplemental__aaaaaaaa__mira__2__report.json": "2"},
                    **self.ledger(**{self.OLD: self.entry(2, p95=[80])}))
        self.commit(self.NEW, **self.ledger(**{self.OLD: self.entry(2, p95=[80]), self.NEW: self.entry(0)}))
        self.commit(notes="later notes")
        self.check()
        self.check(self.OLD)

    def archive(self, csv):
        """Pair on the old build, then the new build archives it."""
        from zipfile import ZipFile

        self.commit(notes="before")
        pair = {f"{s}__{name}": f"{s} {name}" for s in ("mira", "theo") for name in ("x.csv", "report.json")}
        trees = self.commit(self.OLD, **pair)
        old = {s: {"total": 1, "retained": 1, "tree": trees[s]} for s in trees}
        self.commit(**self.ledger(**{self.OLD: old}))
        for sender in ("mira", "theo"):
            trial = self.report / f"supplemental/aaaaaaaa/{sender}/1"
            trial.mkdir(parents=True)
            (trial / "report.json").write_text(f"{sender} report.json")
            with ZipFile(trial / "traces.zip", "w") as archive:
                archive.writestr("x.csv", csv if sender == "theo" else f"{sender} x.csv")
        for sender in ("mira", "theo"):
            for name in ("x.csv", "report.json"):
                (self.report / sender / name).write_text(f"new {sender} {name}")
        # One commit names the new build, archives the old pair and moves
        # the record, as the README says to stage it.
        self.run("add", "-A")
        staged = self.run("write-tree")
        trees = {s: self.run("rev-parse", f"{staged}:rust/evidence/m0b/{s}") for s in ("mira", "theo")}
        superseded = {s: {"total": 1, "retained": 1} for s in trees}
        self.commit(self.NEW, **self.ledger(**{
            self.OLD: superseded, self.NEW: {s: {"total": 1, "retained": 1, "tree": trees[s]} for s in trees}}))
        self.assertEqual(self.trees(), trees)

    def test_archived_pair_must_hold_the_recorded_capture(self):
        self.archive("theo x.csv")
        self.check()
        self.setUp()
        self.archive("rewritten theo x.csv")
        with self.assertRaisesRegex(ValueError, "superseded series changed"):
            self.check()


class Gate(unittest.TestCase):
    def test_only_pinned_cpu_tick_fractions_count(self):
        from unittest.mock import patch
        from quiet import busy_cpus, cpu_ticks

        rows = """cpu 123456 0 0 0
cpu0 250 0 0 250 0 0 0 0 200 0
cpu1 350 0 0 100 50 0 0 0 0 0
cpu2 500 0 0 0 0 0 0 0 0 0"""
        with patch("quiet.Path.read_text", return_value=rows):
            self.assertEqual(busy_cpus([(0, 0), (0, 0)], cpu_ticks()), 1.2)

    def test_nested_quota_and_affinity_limit_capacity(self):
        from unittest.mock import patch
        from quiet import cpu_capacity

        with TemporaryDirectory() as tmp, patch("quiet.os.sched_getaffinity", return_value={0, 1}):
            root = Path(tmp)
            (root / "a/b").mkdir(parents=True)
            member = root / "membership"
            member.write_text("0::/a/b")
            (root / "a/b/cpu.max").write_text("max 100000")
            self.assertEqual(cpu_capacity(root, member), 2)
            (root / "a/cpu.max").write_text("150000 100000")
            self.assertEqual(cpu_capacity(root, member), 1.5)

    def test_admits_first_jointly_quiet_sample_after_build(self):
        from unittest.mock import patch
        from quiet import quiet_window
        from provenance import verify_gate

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.cpu_capacity", return_value=14),
                  patch("quiet.os.getloadavg", side_effect=[(8.8,), (7,)]),
                  patch("quiet.time.monotonic", side_effect=[0, 0, 5, 5, 10]),
                  patch("quiet.time.sleep"),
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(0, 500)] * 2] * 2)):
                environment = quiet_window(out)
            self.assertEqual(environment["load1"], [8.8, 7])
            (out / "build.json").write_text(json.dumps({"environment": environment}))
            verify_gate(out, {"complete": True})

    @staticmethod
    def timeout_clock():
        windows = [t for start in range(0, 155, 5) for t in (start, start + 5)]
        return [0, *windows, 155.1, 155.1, 160]

    def test_busy_host_vetoes_even_idle_client_cpus(self):
        from unittest.mock import patch
        from provenance import verify_gate
        from quiet import HostBusy, quiet_window

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.cpu_capacity", return_value=14),
                  patch("quiet.os.getloadavg", return_value=(13, 0, 0)),
                  patch("quiet.time.monotonic", side_effect=self.timeout_clock()),
                  patch("quiet.time.sleep"),
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(0, 500)] * 2] * 31)):
                with self.assertRaises(HostBusy):
                    quiet_window(out)
            row = {"complete": False, "failure": "HostBusy"}
            verify_gate(out, row)
            with self.assertRaises(ValueError):
                verify_gate(out, row | {"complete": True})
            (out / "traces.zip").touch()
            with self.assertRaises(ValueError):
                verify_gate(out, row)

    def test_legacy_timeout_rejects_traces_without_git_history(self):
        from shutil import copytree
        from provenance import REPORT, ROOT, legacy_timeout

        with TemporaryDirectory() as tmp:
            out = Path(tmp) / "1"
            copytree(ROOT / REPORT / "supplemental/3650b9c8/mira/1", out)
            row = {"complete": False, "failure": "TimeoutError", "window": True}
            legacy_timeout(out, row)
            (out / "traces.json").touch()
            with self.assertRaises(ValueError):
                legacy_timeout(out, row)

    def test_timeout_waits_out_remaining_budget(self):
        from unittest.mock import patch
        from provenance import verify_gate
        from quiet import quiet_window

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            with (patch("quiet.os.getloadavg", return_value=(0, 0, 0)),
                  patch("quiet.time.monotonic", side_effect=self.timeout_clock()),
                  patch("quiet.time.sleep") as sleep,
                  patch("quiet.cpu_ticks", side_effect=[[(0, 0)] * 2, [(500, 0)] * 2] * 31)):
                with self.assertRaises(TimeoutError):
                    quiet_window(out)
                self.assertAlmostEqual(sleep.call_args.args[0], 4.9)
            gate = json.loads((out / "gate.json").read_text())
            self.assertEqual((gate["sampled"], gate["elapsed"]), (155, 160))
            verify_gate(out, {"complete": False, "failure": "TimeoutError"})

    def test_timeout_rejects_incomplete_or_discontinuous_samples(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            for count, sampled in ((1, 5), (20, 100), (20, 155), (31, 160)):
                gate = SETUP | {"host_cpus": 2, "load1": [3] * count, "samples": [2] * count,
                                "sampled": sampled, "elapsed": 160}
                (out / "gate.json").write_text(json.dumps(gate))
                with self.subTest(count=count, sampled=sampled), self.assertRaises(ValueError):
                    verify_gate(out, {"complete": False, "failure": "HostBusy"})

    def test_timeout_requires_full_window_and_no_quiet_sample(self):
        from provenance import verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError"}
            for samples, elapsed in (([1.21] * 31, 159.99), ([1.2, 2], 160), ([2, 1.1], 10),
                                     ([2, 1.1], 160), ([2.01], 160), ([2], 5)):
                gate = SETUP | {"host_cpus": 2, "load1": [1] * len(samples), "samples": samples, "elapsed": elapsed}
                (out / "gate.json").write_text(json.dumps(gate))
                with self.subTest(gate=gate), self.assertRaises(ValueError):
                    verify_gate(out, row)

    def test_timeout_after_admission_requires_bound_backend_trace(self):
        from zipfile import ZipFile
        from provenance import archived_digest, verify_gate
        from quiet import SETUP

        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            row = {"complete": False, "failure": "TimeoutError"}
            gate = SETUP | {"host_cpus": 2, "load1": [1, 1], "samples": [2, 1.2], "elapsed": 10}
            (out / "gate.json").write_text(json.dumps(gate))
            with ZipFile(out / "traces.zip", "w") as archive:
                archive.writestr("backend.csv", "123,clock,456\n")
            manifest = out / "traces.json"
            manifest.write_text(json.dumps(archived_digest(out)))
            verify_gate(out, row)
            manifest.write_text("{}")
            with self.assertRaisesRegex(ValueError, "digest"):
                verify_gate(out, row)
            with ZipFile(out / "traces.zip", "w") as archive:
                archive.writestr("backend.csv", "")
            manifest.write_text(json.dumps(archived_digest(out)))
            with self.assertRaisesRegex(ValueError, "clock"):
                verify_gate(out, row)

    def test_quiet_host_pins_both_clients(self):
        from unittest.mock import patch

        from quiet import docker_client
        from seed import sql

        with patch.dict("os.environ", M0B_QUIET="1", DATABASE_URL="postgres:///fixture"):
            prefix = ["taskset", "-c", "0,1"]
            with patch("seed.subprocess.check_output", return_value="1\n") as command:
                self.assertEqual(sql("SELECT 1"), ["1"])
                self.assertEqual(command.call_args.args[0][:4], prefix + ["psql"])
            self.assertEqual(docker_client(["/bin/docker"]), prefix + ["env", "GOMAXPROCS=1", "/bin/docker"])
