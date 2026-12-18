"""Reconcile the sanitized report independently of the import process."""

import re
from collections import Counter
from hashlib import sha256

from fixture import NOW, PROVIDER, canonical, verified
from snapshot import AUTH, MESSAGE_ARRAYS, REFERENCES, TIMESTAMPS, check
from source import REV, TAG

BUILD = ["cargo", "build", "--locked", "--release", "-p", "aulora-import"]

POLICY_COUNTS = {"roles": 3, "categories": 1, "channels": 2, "channelMembers": 21}

COUNTS = {
    "bans": 21,
    "bodies": 104,
    "files": 50,
    "identities": 100,
    "members": 77,
    "local": 60,
    "linked": 40,
    "owners": 2,
    "factors": 11,
    "sessions": 0,
    "duplicates": 0,
}


def expected_user(user, times):
    local = "subject" not in user
    ban = user.get("ban")
    if ban:
        (issued,) = times[user["id"]]
        check(abs(issued - ban["at"]) <= 2, "unexpected ban time")
        duration = ban.get("expiresAt", ban["at"]) - ban["at"]
        ban = ban | {"at": issued, "expiresAt": issued + duration if duration else None}
    member = user.get("staleMembership", False) or not (ban or user.get("nonmember"))
    roles = [] if not member or user["implicitEveryone"] else ["@everyone"]
    state = "verified" if user["totp"] else "disabled"
    if user.get("pending"):
        state = "pending"
    roles.extend(role for role in ("moderator", "administrator") if user[role])
    return {
        "id": user["id"],
        "email": user["email"],
        "owner": user["owner"],
        "bans": [ban] if ban else [],
        "member": member,
        "issuer": None if local else PROVIDER["issuer"],
        "subject": user.get("subject"),
        "roles": roles,
        "totp": user["totp"],
        "passwordVerified": local,
        "source_legacy": user.get("legacy", False),
        "factorState": state,
        "failures": user.get("failures", 0) if state != "disabled" else None,
        "lockedUntil": user.get("lockedUntil"),
        "recovery": "preserved" if state != "disabled" else None,
    }


def valid_digest(value):
    return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)


def validate_export(manifest, digest):
    check(
        manifest["tag"] == TAG
        and manifest["revision"] == REV
        and manifest["version"] == 1,
        "wrong version",
    )
    check(manifest["component"] == "typed-lockout-fields", "wrong schema")
    check(
        manifest["fixture"] == digest and manifest["provider"] == PROVIDER,
        "wrong fixture",
    )
    expected = {
        "bans": 21,
        "members": 77,
        "auditLog": 24,
        "memberRoles": 94,
        "server.ownerIds": 2,
        "categories.overrides": 23,
        "channels.overrides": 27,
        "messages": COUNTS["bodies"],
        **{"messages." + name: 1 for name in REFERENCES + TIMESTAMPS},
        **{"messages." + field: {"attachmentIds": 50, "replyParticipantIds": 1}.get(field, 0)
           for field in MESSAGE_ARRAYS},
        "files": 50,
        "_storage": 50,
        AUTH + "user": 100,
        AUTH + "account": 100,
        AUTH + "twoFactor": 11,
        AUTH + "session": 60,
        **POLICY_COUNTS,
    }
    check(expected.items() <= manifest["counts"].items(), "wrong inventory")
    for field in ("sha256", "snapshot", "recordArrays"):
        check(valid_digest(manifest.get(field)), "invalid digest")


def validate_payload(data, digest):
    manifest = data["manifest"]
    check(manifest["fixture"] == digest, "wrong fixture")
    for kind, size in POLICY_COUNTS.items():
        rows = data["policy"].get(kind)
        check(isinstance(rows, list) and len(rows) == size, "wrong fixture inventory for " + kind)
    check(len(data["accounts"]) == COUNTS["identities"], "wrong account count")
    check(len(data["records"]) == COUNTS["bodies"] + COUNTS["files"], "wrong record count")


def validate_import(report):
    digest = report["export"]["sha256"]
    check(
        report["interrupted"] == 50 and report["rejects"] == [],
        "unexpected import results",
    )
    rejected = report.get("rejectedInput")
    check(isinstance(rejected, list) and len(rejected) == 2, "missing negative probes")
    events = rejected[0].get("events")
    check(isinstance(events, list) and len(events) == 1, "wrong rejection log")
    changed = events[0].get("input")
    check(valid_digest(changed) and changed != digest, "wrong rejected digest")
    check(
        rejected == [
            {"events": [{"input": changed, "mode": "resume"}], "cursor": 50, "error": error}
            for error in ("input digest mismatch", "changed export")
        ],
        "changed input was not rejected at both gates",
    )

    def log(mode, start, end):
        events = [{"input": digest, "mode": mode}, {"start": start}]
        return events + [{"committed": min(n + 10, end)} for n in range(start, end, 10)]

    check(
        report["logs"]
        == [
            log("interrupt", 0, 50),
            log("resume", 50, 254),
            log("resume", 254, 254),
            [{"input": digest, "mode": "verify"}],
        ],
        "digest or checkpoint mismatch",
    )


def validate_policy(report, fixture):
    groups = Counter()
    for old, new, case in zip(
        report["answers"], report["target"]["policy"], fixture["cases"], strict=True
    ):
        check(old["case"] == case and type(old["allow"]) is bool, "wrong case")
        check(abs(old["source"] - case["at"]) <= 2, "source time mismatch")
        if case["group"] == "attachment":
            check(old["allow"] == ("denial" not in case), "wrong download outcome")
        method = "distinct arguments" if case["group"] == "attachment" else "mutation"
        check(old["fresh"] == method, "missing fresh invocation")
        check(new == {"at": old["source"], "allow": old["allow"]}, "policy mismatch")
        groups[case["group"], old["allow"]] += 1
    check(len(groups) == 10 and set(groups.values()) == {20}, "unbalanced decisions")


def validate_build(build):
    check(isinstance(build, dict), "missing build")
    check(valid_digest(build.get("binary")), "invalid binary digest")
    check(build.get("command") == BUILD, "wrong command")
    check(build.get("platform") == "Linux", "wrong platform")
    for key, pattern in (
        ("kernel", r"[0-9]+[.][0-9]+[.][0-9]+[-+.a-zA-Z0-9_]*"),
        ("commit", r"[0-9a-f]{40}"),
        ("compiler", (r"rustc 1[.]100[.]0 [^\n]+\nbinary: rustc\ncommit-hash: [0-9a-f]{40}\n"
                     r"commit-date: [0-9-]+\nhost: [^\n]+-linux-[^\n]+\nrelease: 1[.]100[.]0\n"
                     r"LLVM version: [^\n]+\n")),
    ):
        value = build.get(key)
        check(isinstance(value, str) and re.fullmatch(pattern, value), "invalid " + key)


def expected_links(fixture, times):
    expected = {body["id"]: {"attachmentIds": [], "mentionUserIds": []} for body in fixture["bodies"]}
    for body, file in zip(fixture["bodies"], fixture["files"]):
        expected[body["id"]]["attachmentIds"].append(file["id"])
    for name in ("root", "reply", "thread"):
        expected[name].update(mentionChannelIds=[], mentionCategoryIds=[])
    expected["root"]["replyParticipantIds"] = ["user001"]
    expected["reply"]["replyToId"] = "root"
    expected["thread"]["threadRootId"] = "root"
    expected["notice"]["systemTargetId"] = "root"
    required = {"root": {"editedAt", "pinnedAt"}, "reply": {"deletedAt"}}
    check({key: set(fields) for key, fields in times.items()} == required, "history timestamps")
    for name, fields in times.items():
        check(all(type(value) is int and abs(value - NOW) <= 2 for value in fields.values()), "message timestamp")
        expected[name].update(fields)
    return expected


def expected_records(fixture, seed, links):
    # Use IDs returned by signup and creation, independently of the ZIP.
    for kind, source in (("ids", "accounts"), ("bodies", "bodies"), ("files", "files")):
        check(set(seed[kind]) == {item["id"] for item in fixture[source]}, "seed IDs")
    ids = seed["ids"] | seed["files"] | seed["bodies"]
    check(len(set(ids.values())) == sum(map(len, seed.values())), "duplicate native ID")
    records = {name: ["files", native, {}] for name, native in seed["files"].items()}
    for name, wanted in links.items():
        fields = {}
        for key, value in wanted.items():
            if key in MESSAGE_ARRAYS:
                fields[key] = [ids[item] for item in value]
            elif key in REFERENCES:
                fields[key] = ids[value]
            else:
                fields[key] = value
        records[name] = ["bodies", seed["bodies"][name], fields]
    return records


def validate_links(report, fixture):
    records = report["sourceRecords"]
    digest = sha256(canonical(records)).hexdigest()
    check(digest == report["export"]["recordArrays"] == report["target"]["recordArrays"],
          "record inventory mismatch")
    links = expected_links(fixture, report["historyTimes"])
    check(canonical(report["sourceLinks"]) == canonical(links), "source links")
    expected = expected_records(fixture, report["seedMap"], links)
    check(canonical(records) == canonical(expected), "message records")


def verify_run(report):
    fixture, digest = verified()
    validate_export(report["export"], digest)
    validate_import(report)
    validate_build(report.get("build"))
    clocks = report.get("clocks", {})
    check(
        clocks.get("source") == "libfaketime"
        and clocks.get("target") == "injected milliseconds"
        and type(clocks.get("reset")) is int
        and abs(clocks["reset"] - NOW) <= 2,
        "wrong clocks",
    )
    target = report["target"]
    check(
        target["clock"] == NOW and target["counts"] == COUNTS, "wrong clock or counts"
    )
    check(
        len(report["sourceBanTimes"]) == COUNTS["bans"]
        and target["accounts"] == [expected_user(u, report["sourceBanTimes"]) for u in fixture["accounts"]],
        "account mismatch",
    )
    check(
        report["sourceDigests"] == fixture["bodies"] + fixture["files"],
        "wrong source digests",
    )
    expected = {
        r["id"]: {"digest": r["digest"], "version": r["version"]}
        for r in report["sourceDigests"]
    }
    validate_links(report, fixture)
    check(target["digests"] == expected, "plaintext or version mismatch")
    validate_policy(report, fixture)
