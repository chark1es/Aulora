"""Bind evidence to the span of Git history in which its build was current.

A build's span starts with the one commit that names it in `current.txt`
and ends at every later commit that names another build. The retained pair
and every superseded series may change only inside that span. Walks use
`--full-history` and `--topo-order`, so neither merge simplification nor
commit dates can hide a change. Each later build transition is itself part
of the walk after the span, so an edit made in the commit that supersedes
a build fails too.
"""
import json
import subprocess
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
REPORT = "evidence/m0b"
CURRENT = f"{REPORT}/current.txt"
LEDGER = f"{REPORT}/attempts.json"
# The paired build's ledger entry records the Git tree of each top-level
# sender directory under this key. No other build may record one.
TREE = "tree"
OUTSIDE = "retained pair changed outside its build's series"
FROZEN = "superseded series changed after its build stopped being current"


def git(*args, cwd=ROOT):
    return subprocess.check_output(["git", *args], cwd=cwd).decode().strip()


def is_ancestor(older, newer, repo=ROOT):
    return subprocess.run(["git", "merge-base", "--is-ancestor", older, newer], cwd=repo).returncode == 0


def tracked(commit, path, repo=ROOT):
    """Object ID of a path under rust/ at a commit, or a clean error if absent."""
    try:
        return git("rev-parse", "--verify", "--quiet", f"{commit}:rust/{path}", cwd=repo)
    except subprocess.CalledProcessError:
        raise ValueError(f"{path} is missing in {commit}") from None


def touching(*args, repo=ROOT):
    # --full-history follows every parent of a merge, so a change made on a
    # side branch is listed even when the merge result matches that branch.
    # --topo-order keeps parents after children whatever the commit dates say.
    return git("rev-list", "--full-history", "--topo-order", *args, cwd=repo).split()


def after(end, *paths, head="HEAD", repo=ROOT):
    """Commits from `end` on that change a path: `end` itself and every
    commit reachable from `head` but not from a parent of `end`."""
    return touching(head, f"^{end}^@", "--", *paths, repo=repo)


def parents(commit, repo=ROOT):
    return git("rev-list", "--parents", "-n", "1", commit, cwd=repo).split()[1:]


def listing(commit, path, repo=ROOT):
    """Names and object IDs directly under a directory, empty if absent."""
    out = git("ls-tree", commit, "--", f"{path}/", cwd=repo)
    return {line.split("\t")[1].rsplit("/", 1)[-1]: line.split()[2] for line in out.splitlines()}


def blob(oid, repo=ROOT):
    return subprocess.check_output(["git", "cat-file", "blob", oid], cwd=repo)


def archived_as(pair, trial, repo=ROOT):
    """Whether an archived trial holds exactly a top-level capture: every
    other file by object ID, and every CSV byte for byte in traces.zip."""
    traces = {name: oid for name, oid in pair.items() if name.endswith(".csv")}
    rest = {name: oid for name, oid in pair.items() if name not in traces}
    if "traces.zip" in rest or trial != rest | {"traces.zip": trial.get("traces.zip")}:
        return False
    with ZipFile(BytesIO(blob(trial["traces.zip"], repo))) as archive:
        names = archive.namelist()
        return (len(names) == len(set(names)) == len(traces) and set(names) == set(traces)
                and all(archive.read(name) == blob(oid, repo) for name, oid in traces.items()))


def ledger_at(commit, repo=ROOT):
    try:
        return json.loads(git("show", f"{commit}:rust/{LEDGER}", cwd=repo))
    except subprocess.CalledProcessError:
        return {}


def transitions(head="HEAD", repo=ROOT):
    """Every commit that changed current.txt, oldest first, with its build."""
    changes = touching("--reverse", head, "--", CURRENT, repo=repo)
    return [(c, git("show", tracked(c, CURRENT, repo), cwd=repo)) for c in changes]


def span_ends(build, history, error, repo=ROOT):
    """The commit that made `build` current, and every later transition.

    The build must have become current exactly once, and every later
    transition on any branch must descend from that commit.
    """
    starts = [commit for commit, name in history if name == build]
    if len(starts) != 1:
        raise ValueError(error)
    start = starts[0]
    later = [c for c, _ in history if c != start and not is_ancestor(c, start, repo)]
    if not all(is_ancestor(start, c, repo) for c in later):
        raise ValueError(error)
    return start, later


def verify_retained(trees, paired, history=True, repo=ROOT, head="HEAD"):
    """Bind the top-level sender directories to the ledger and to Git history.

    `head` must hold exactly the recorded trees. With full history, the
    paired build must have become current exactly once. Every commit that
    changed either directory or current.txt since then must descend from
    that commit, and at least one directory change must exist. For every
    later build that became current, each parent of that commit must hold
    the recorded trees, and no commit from that transition on, including
    the transition itself, may change them. A pair can then only enter or
    change while its own series is current.
    """
    for sender, tree in sorted(trees.items()):
        if tracked(head, f"{REPORT}/{sender}", repo) != tree:
            raise ValueError(f"retained pair changed in {sender}")
    if not history:
        print("Shallow checkout. Checked retained pair trees, history unavailable.")
        return
    # Pathspecs are relative to the rust/ working directory.
    pair = [f"{REPORT}/{s}" for s in sorted(trees)]
    start, ends = span_ends(paired, transitions(head, repo), OUTSIDE, repo)
    changed = touching(head, "--", *pair, repo=repo)
    later = [c for c in changed if c == start or not is_ancestor(c, start, repo)]
    if not later or not all(is_ancestor(start, c, repo) for c in later):
        raise ValueError(OUTSIDE)
    for end in ends:
        held = all(tracked(p, f"{REPORT}/{s}", repo) == tree
                   for p in parents(end, repo) for s, tree in sorted(trees.items()))
        if not held or after(end, *pair, head=head, repo=repo):
            raise ValueError(OUTSIDE)


def without_tree(entry):
    """A ledger entry without the retained-pair tree record, which enters
    and leaves under the pair's own rules."""
    if entry is None:
        return None
    return {sender: {k: v for k, v in trials.items() if k != TREE} for sender, trials in entry.items()}


def archival(commit, build, repo=ROOT):
    """Whether `commit` archives the build's retained pair, and nothing else.

    Its parent recorded the pair's trees for this build, and that record
    passes the pair rule at the parent. The commit drops the record and adds
    one trial directory per sender, named by its retained trial number and
    holding exactly the recorded capture, with its CSV files in traces.zip.
    No other trial directory changes.
    """
    parent = parents(commit, repo)
    if len(parent) != 1:
        return False
    before, now = ledger_at(parent[0], repo).get(build), ledger_at(commit, repo).get(build)
    if not before or not all(TREE in trials for trials in before.values()):
        return False
    trees = {sender: trials[TREE] for sender, trials in before.items()}
    if now != without_tree(before):
        return False
    try:
        verify_retained(trees, build, True, repo, parent[0])
    except ValueError:
        return False
    for sender in trees:
        path = f"{REPORT}/supplemental/{build[:8]}/{sender}"
        old, new = listing(parent[0], path, repo), listing(commit, path, repo)
        name = str(before[sender]["retained"])
        if name in old or new != old | {name: new.get(name)} or not archived_as(
                listing(parent[0], f"{REPORT}/{sender}", repo), listing(commit, f"{path}/{name}", repo), repo):
            return False
    return True


def frozen_series(build, ledger, history, repo=ROOT, head="HEAD"):
    """A superseded build's trial directories and ledger entry stay as they
    were when it stopped being current, apart from one archival of its pair.
    """
    _, ends = span_ends(build, history, FROZEN, repo)
    series = f"{REPORT}/supplemental/{build[:8]}"
    expected = without_tree(ledger[build])
    archived = set()
    for end in ends:
        for commit in after(end, series, head=head, repo=repo):
            if not archival(commit, build, repo):
                raise ValueError(f"{FROZEN}: {build[:8]}")
            archived.add(commit)
        for commit in after(end, LEDGER, head=head, repo=repo):
            entry = without_tree(ledger_at(commit, repo).get(build))
            if entry != expected or any(without_tree(ledger_at(p, repo).get(build)) != expected
                                        for p in parents(commit, repo)):
                raise ValueError(f"{FROZEN}: {build[:8]}")
        if any(without_tree(ledger_at(p, repo).get(build)) != expected for p in parents(end, repo)):
            raise ValueError(f"{FROZEN}: {build[:8]}")
    if len(archived) > 1:
        raise ValueError(f"{FROZEN}: {build[:8]}")


def verify_superseded(ledger, current, history=True, repo=ROOT, head="HEAD"):
    """Freeze every series whose build has been current and was superseded.

    Builds that were never current predate current.txt. Their series trees
    are pinned instead.
    """
    if not history:
        print("Shallow checkout. Superseded series history unavailable.")
        return
    builds = transitions(head, repo)
    named = {name for _, name in builds}
    for build in ledger:
        if build != current and build in named:
            frozen_series(build, ledger, builds, repo, head)
