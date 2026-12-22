"""Bind evidence to the span of Git history in which its build was current.

A build's span starts with the one commit that names it in `current.txt`
and ends at every later commit that names another build. The retained pair
and every superseded series may change only inside that span. Walks use
`--full-history` and `--topo-order`, so neither merge simplification nor
commit dates can hide a change. Each later build transition is itself part
of the walk after the span, so an edit made in the commit that supersedes
a build fails too.

A merge that keeps the evidence exactly as one parent had it, while no
other parent's side changed the evidence since it forked, changes nothing
in the evidence. The walks skip it, so merging the branch with `--no-ff`
onto a base without `current.txt` is not a second transition. Every
commit on either side is still walked.
"""
import json
import subprocess
from hashlib import sha256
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
REPEATED = "a build became current more than once"
APPENDED = "committed series changed inside its build's span"
MEASURED = "setup record held measured files"
UNSPANNED = "pinned series without a build span changed"
# Pre-gate setup failures of a registered series, beside the 1c8459db record.
SETUP = f"{REPORT}/xvfb"
# All a setup record may ever hold.
SETUP_FILES = ("cargo.json", "failure.txt")
SENDERS = ("mira", "theo")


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


def report_tree(commit, repo=ROOT):
    """The evidence directory's tree at a commit, or None without one."""
    found = subprocess.run(["git", "rev-parse", "--verify", "--quiet", f"{commit}:rust/{REPORT}"],
                           cwd=repo, capture_output=True, text=True)
    return found.stdout.strip() if found.returncode == 0 else None


def merge_base(one, other, repo=ROOT):
    found = subprocess.run(["git", "merge-base", one, other], cwd=repo, capture_output=True, text=True)
    return found.stdout.strip() if found.returncode == 0 else None


def quiet_merge(commit, heads, repo=ROOT):
    """Whether a merge holds the evidence exactly as one parent did, and
    every other parent holds it as its merge base with that parent did.
    Such a merge changes no evidence on any path through it."""
    if len(heads) < 2:
        return False
    tree = report_tree(commit, repo)
    for kept in heads:
        if report_tree(kept, repo) != tree:
            continue
        bases = [(head, merge_base(kept, head, repo)) for head in heads if head != kept]
        if all(report_tree(head, repo) == (base and report_tree(base, repo)) for head, base in bases):
            return True
    return False


def touching(*args, repo=ROOT):
    # --full-history follows every parent of a merge, so a change made on a
    # side branch is listed even when the merge result matches that branch.
    # --topo-order keeps parents after children whatever the commit dates say.
    walk = ("rev-list", "--full-history", "--topo-order")
    found = git(*walk, *args, cwd=repo).split()
    # The same walk lists its merges. Parent rewriting stays off.
    merges = git(*walk, "--min-parents=2", *args, cwd=repo).split()
    quiet = {commit for commit in merges if quiet_merge(commit, parents(commit, repo), repo)}
    return [commit for commit in found if commit not in quiet]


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
    found = subprocess.run(["git", "show", f"{commit}:rust/{LEDGER}"], cwd=repo, capture_output=True)
    return json.loads(found.stdout) if found.returncode == 0 else {}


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


def late_addition(path, blob, ends, head, repo=ROOT):
    """Whether, after a build's span, exactly one commit touched `path`,
    and it added exactly `blob`, which HEAD still holds."""
    commits = {commit for end in ends for commit in after(end, path, head=head, repo=repo)}
    return (tracked_or_none(head, path, repo) == blob and len(commits) == 1
            and all(tracked_or_none(commit, path, repo) == blob
                    and all(tracked_or_none(p, path, repo) is None for p in parents(commit, repo))
                    for commit in commits))


def frozen_series(build, ledger, history, repo=ROOT, head="HEAD", late=None):
    """A superseded build's trial directories and ledger entry stay as they
    were when it stopped being current, apart from one archival of its pair.

    `late` pins, by blob ID, a file that a later commit may add once to a
    frozen series. Only an addition of exactly that blob is allowed.
    """
    _, ends = span_ends(build, history, FROZEN, repo)
    series = f"{REPORT}/supplemental/{build[:8]}"
    # Setup failures and their operator log. Nothing may change them.
    setup = [f"{SETUP}/{build[:8]}/{name}" for name in ("mira", "theo", "operator.log")]
    late = late or {}
    setup = [path for path in setup if not (path in late and late_addition(path, late[path], ends, head, repo))]
    expected = without_tree(ledger[build])
    archived = set()
    for end in ends:
        for commit in after(end, series, head=head, repo=repo):
            if not archival(commit, build, repo):
                raise ValueError(f"{FROZEN}: {build[:8]}")
            archived.add(commit)
        if after(end, *setup, head=head, repo=repo) or any(
                tracked_or_none(p, path, repo) != tracked_or_none(head, path, repo)
                for p in parents(end, repo) for path in setup):
            raise ValueError(f"{FROZEN}: {build[:8]}")
        for commit in after(end, LEDGER, head=head, repo=repo):
            entry = without_tree(ledger_at(commit, repo).get(build))
            if entry != expected or any(without_tree(ledger_at(p, repo).get(build)) != expected
                                        for p in parents(commit, repo)):
                raise ValueError(f"{FROZEN}: {build[:8]}")
        if any(without_tree(ledger_at(p, repo).get(build)) != expected for p in parents(end, repo)):
            raise ValueError(f"{FROZEN}: {build[:8]}")
    if len(archived) > 1:
        raise ValueError(f"{FROZEN}: {build[:8]}")


def tracked_or_none(commit, path, repo=ROOT):
    try:
        return tracked(commit, path, repo)
    except ValueError:
        return None


def verify_superseded(ledger, current, history=True, repo=ROOT, head="HEAD", predates=(), pinned=(), late=None):
    """Freeze every series whose build has been current and was superseded.

    The builds come from history, not from the ledger, so deleting a
    superseded entry with its directory fails. Each build may become
    current once, including the current one. Builds whose series predate
    current.txt, named by prefix in `predates`, are pinned instead. A
    ledger entry that never became current must be current or pinned.
    """
    if not history:
        print("Shallow checkout. Superseded series history unavailable.")
        return
    builds = transitions(head, repo)
    names = [name for _, name in builds]
    if len(names) != len(set(names)):
        raise ValueError(REPEATED)
    for build in names:
        if build == current or build[:8] in predates:
            continue
        if build not in ledger:
            raise ValueError(f"{FROZEN}: {build[:8]} has no ledger entry")
        frozen_series(build, ledger, builds, repo, head, late)
    for build in ledger:
        if build != current and build not in names and build[:8] not in pinned:
            raise ValueError(f"unpinned series without a build span: {build[:8]}")


def series_paths(build):
    """A build's numbered trial and setup directories and its operator log."""
    short = build[:8]
    trials = [f"{REPORT}/supplemental/{short}/{sender}" for sender in SENDERS]
    setup = [f"{SETUP}/{short}/{sender}" for sender in SENDERS]
    return trials, setup, f"{SETUP}/{short}/operator.log"


def content(commit, path, repo=ROOT):
    oid = tracked_or_none(commit, path, repo)
    return None if oid is None else blob(oid, repo)


def appended(build, commit, parent, repo=ROOT):
    """Whether `commit` only adds to the series its parent held: no trial
    or setup directory is removed or changed, the operator log only grows,
    each sender's ledger rows only gain rows at the end, and a recorded
    retained-pair tree stays."""
    trials, setup, log = series_paths(build)
    for path in trials + setup:
        new = listing(commit, path, repo)
        if any(new.get(name) != oid for name, oid in listing(parent, path, repo).items()):
            return False
    old_log, new_log = content(parent, log, repo), content(commit, log, repo)
    if old_log is not None and (new_log is None or not new_log.startswith(old_log)):
        return False
    old, new = ledger_at(parent, repo).get(build), ledger_at(commit, repo).get(build)
    if old is None:
        return True
    if new is None:
        return False
    for sender, trials in old.items():
        rows, now = trials.get("attempts", []), new.get(sender, {})
        if now.get("attempts", [])[:len(rows)] != rows or (TREE in trials and now.get(TREE) != trials[TREE]):
            return False
    return True


def setup_entries(commit, build, repo=ROOT):
    """Every path ever under a build's setup directory at `commit`, split
    below the build into its parts."""
    out = git("ls-tree", "-r", "--full-name", "--name-only", commit, "--", f"{SETUP}/{build[:8]}/", cwd=repo)
    root = f"rust/{SETUP}/{build[:8]}/"
    return [path[len(root):].split("/") for path in out.splitlines()]


def only_setup_files(commit, build, repo=ROOT):
    """Whether the setup directory holds only setup records and the log."""
    return all(parts == ["operator.log"] or (len(parts) == 3 and parts[0] in SENDERS
                                             and parts[1].isdecimal() and parts[2] in SETUP_FILES)
               for parts in setup_entries(commit, build, repo))


def verify_series_history(history=True, repo=ROOT, head="HEAD", predates=(), unregistered=(), renumbered=None,
                          unspanned=()):
    """Each series is append-only while its build is current, the current
    build from its start through `head`.

    Within a span no commit may remove, renumber, reclassify or edit a
    committed trial or setup record, rewrite the operator log, or change a
    committed ledger row. The freeze covers everything after the span.
    Across all of history a setup path may never hold anything but a setup
    record's Cargo manifest and failure, so no gated or measured trial can
    pass through it. Series named by prefix in `predates` have no span, and
    those in `unregistered` hold pinned records from before the rule.
    `renumbered` names, by build prefix, the one commit from before the rule
    that registered earlier setup failures by renumbering a series. Pinned
    series that never became current, named by prefix in `unspanned`, never
    had a setup path, so no commit may touch one.
    """
    if not history:
        print("Shallow checkout. Series history unavailable.")
        return
    for prefix in sorted(unspanned):
        if touching(head, "--", f"{SETUP}/{prefix}", repo=repo):
            raise ValueError(f"{UNSPANNED}: {prefix} setup path")
    builds = transitions(head, repo)
    for build in dict.fromkeys(name for _, name in builds):
        if build[:8] in predates:
            continue
        start, ends = span_ends(build, builds, REPEATED, repo)
        trials, setup, log = series_paths(build)
        tips = [parent for end in ends for parent in parents(end, repo)] or [head]
        for commit in touching(*tips, f"^{start}^@", "--", *trials, *setup, log, LEDGER, repo=repo):
            if commit == (renumbered or {}).get(build[:8]) or any(is_ancestor(end, commit, repo) for end in ends):
                continue
            if not all(appended(build, commit, parent, repo) for parent in parents(commit, repo)):
                raise ValueError(f"{APPENDED}: {build[:8]}")
        if build[:8] in unregistered:
            continue
        for commit in touching(head, "--", f"{SETUP}/{build[:8]}", repo=repo):
            if not only_setup_files(commit, build, repo):
                raise ValueError(f"{MEASURED}: {build[:8]}")


def entry_digest(entry):
    """SHA-256 of a canonical ledger entry, or None without one."""
    return None if entry is None else sha256(json.dumps(entry, sort_keys=True).encode()).hexdigest()


def kept_since(changes, value, pinned, repo=ROOT):
    """Whether, among the commits that changed something, the first to hold
    `pinned` exists and every commit that is not its ancestor holds it too."""
    held = [commit for commit in changes if value(commit) == pinned]
    return bool(held) and all(value(commit) == pinned for commit in changes
                              if commit == held[0] or not is_ancestor(commit, held[0], repo))


def verify_unspanned(ledger, pins, history=True, repo=ROOT, head="HEAD"):
    """Pin the series that never became current, which no span freezes.

    `pins` maps each build prefix to the digest of its ledger entry and the
    tree of its supplemental directory. The ledger must hold exactly that
    entry and `head` no setup path for it. With full history, once a commit
    first held the entry or tree, no commit that is not its ancestor may
    hold anything else.
    """
    changes = touching("--reverse", head, "--", LEDGER, repo=repo) if history else []
    entries = {commit: ledger_at(commit, repo) for commit in changes}
    for prefix, (entry, tree) in sorted(pins.items()):
        builds = [build for build in ledger if build[:8] == prefix]
        if (len(builds) != 1 or entry_digest(ledger[builds[0]]) != entry
                or tracked_or_none(head, f"{SETUP}/{prefix}", repo) is not None):
            raise ValueError(f"{UNSPANNED}: {prefix}")
        if not history:
            continue
        series = f"{REPORT}/supplemental/{prefix}"
        trees = touching("--reverse", head, "--", series, repo=repo)
        if not kept_since(changes, lambda c, b=builds[0]: entry_digest(entries[c].get(b)), entry, repo) or not \
                kept_since(trees, lambda c: tracked_or_none(c, series, repo), tree, repo):
            raise ValueError(f"{UNSPANNED}: {prefix}")
