"""Inventory the native archive, bind fixture IDs, then ask the old server."""

import json
from base64 import b64encode
from datetime import UTC, datetime
from hashlib import sha256
from zipfile import ZipFile

from fixture import PROVIDER, canonical
from seed import call, post
from source import REV, TAG

AUTH = "_components/betterAuth/"


def check(test, reason):
    if not test:
        raise ValueError(reason)


def number(value):
    parsed = float(value)
    return int(parsed) if parsed.is_integer() else parsed


def inventory(archive):
    tables = {}
    objects = {}
    for name in archive.namelist():
        table, _, leaf = name.rpartition("/")
        if leaf == "documents.jsonl":
            tables[table] = [
                json.loads(line, parse_float=number)
                for line in archive.read(name).splitlines()
            ]
        elif table == "_storage" and leaf and leaf != "generated_schema.jsonl":
            objects[leaf.split(".")[0]] = archive.read(name)
    check(len(objects) == len(tables["_storage"]) == 50, "wrong file inventory")
    for row in tables["_storage"]:
        body = objects[row["_id"]]
        check(
            len(body) == row["size"]
            and b64encode(sha256(body).digest()).decode() == row["sha256"],
            "corrupt storage object",
        )
    return tables, objects


def index(rows, field):
    result = {row[field]: row for row in rows}
    check(len(result) == len(rows), "duplicate " + field)
    return result


def identities(tables, refs):
    users = index(tables[AUTH + "user"], "_id")
    credentials = index(tables[AUTH + "account"], "userId")
    factors = index(tables[AUTH + "twoFactor"], "userId")
    members = index(tables["members"], "userId")
    bans = {}
    for ban in sorted(tables["bans"], key=lambda b: b["_id"]):
        bans.setdefault(ban["userId"], []).append(ban)
    (server,) = tables["server"]
    check(
        users.keys()
        == credentials.keys()
        == set(refs["ids"].values()),
        "identity join",
    )
    check(
        factors.keys() <= users.keys()
        and members.keys() | bans.keys() <= users.keys(),
        "orphan protection",
    )
    check(
        server["ownerId"] in server["ownerIds"]
        and set(server["ownerIds"]) <= users.keys(),
        "owners",
    )
    for name, uid in refs["ids"].items():
        yield {
            "id": name,
            "uid": uid,
            "email": users[uid]["email"],
            "owner": uid in server["ownerIds"],
            "enabled": users[uid].get("twoFactorEnabled", False),
            "factor": factors.get(uid),
            "member": uid in members,
            "roles": members[uid]["roleIds"] if uid in members else [],
            "credential": credentials[uid],
            "bans": bans.get(uid, []),
        }


def records(tables, objects, refs):
    for kind, table in (("bodies", "messages"), ("files", "files")):
        rows = index(tables[table], "_id")
        check(set(refs[kind].values()) == rows.keys(), "record inventory")
        for name, rid in refs[kind].items():
            row = rows[rid]
            check(row["channelId"] == refs["placement"][name], "wrong channel")
            if kind == "files":
                row["bytes"] = b64encode(objects.pop(row["storageId"])).decode()
            yield {"id": name, "kind": kind, "data": row}
    check(not objects, "unreferenced storage")


REFERENCES = ("replyToId", "threadRootId", "systemTargetId")
TIMESTAMPS = ("deletedAt", "editedAt", "pinnedAt")
MESSAGE_ARRAYS = (
    "attachmentIds", "mentionUserIds", "broadcastDirectUserIds",
    "mentionChannelIds", "mentionCategoryIds", "replyParticipantIds",
)


def record_inventory(tables, refs):
    inventory = {}
    for kind, table in (("bodies", "messages"), ("files", "files")):
        rows = index(tables[table], "_id")
        for name, rid in refs[kind].items():
            fields = {key: value for key, value in rows[rid].items() if isinstance(value, list)
                      or (kind == "bodies" and key in REFERENCES + TIMESTAMPS)}
            inventory[name] = [kind, rid, fields]
    return inventory


def logical_links(tables, refs):
    files = {rid: name for name, rid in refs["files"].items()}
    bodies = {rid: name for name, rid in refs["bodies"].items()}
    users = {rid: name for name, rid in refs["ids"].items()}
    links = {}
    for row in tables["messages"]:
        fields = {"attachmentIds": [files[key] for key in row["attachmentIds"]]}
        for key in MESSAGE_ARRAYS[1:]:
            if key in row:
                fields[key] = [users.get(uid, uid) for uid in row[key]]
        fields.update({name: bodies[row[name]] for name in REFERENCES if name in row})
        fields.update({name: row[name] for name in TIMESTAMPS if name in row})
        links[bodies[row["_id"]]] = fields
    return links


def inventory_counts(tables):
    counts = {key: len(value) for key, value in tables.items() if value}
    counts["server.ownerIds"] = len(tables["server"][0]["ownerIds"])
    for name in ("categories", "channels"):
        counts[name + ".overrides"] = sum(len(row["overrides"]) for row in tables[name])
    for name in MESSAGE_ARRAYS:
        counts["messages." + name] = sum(len(row.get(name, [])) for row in tables["messages"])
    for name in REFERENCES + TIMESTAMPS:
        counts["messages." + name] = sum(name in row for row in tables["messages"])
    return counts


def export(stack, refs, digest):
    check(
        json.loads((stack.path / "package.json").read_text())["version"] == "1.9.1",
        "unsupported version",
    )
    archive = stack.path / "snapshot.zip"
    stack.cli("export", "--include-file-storage", "--path", str(archive))
    with ZipFile(archive) as zipped:
        tables, objects = inventory(zipped)
    counts = inventory_counts(tables)
    check(counts[AUTH + "session"] > 0, "no source sessions")
    stack.source_records = record_inventory(tables, refs)
    stack.source_links = logical_links(tables, refs)
    manifest = {
        "version": 1,
        "tag": TAG,
        "revision": REV,
        "fixture": digest,
        "provider": PROVIDER,
        "snapshot": sha256(archive.read_bytes()).hexdigest(),
        "counts": counts,
        "recordArrays": sha256(canonical(stack.source_records)).hexdigest(),
        "externalObjects": 0,
        "storage": "Convex local",
        "component": "typed-lockout-fields",
    }
    policies = {
        t: tables[t] for t in ("roles", "categories", "channels", "channelMembers")
    }
    data = {
        "manifest": manifest,
        "accounts": list(identities(tables, refs)),
        "policy": policies,
        "records": list(records(tables, objects, refs)),
    }
    removed = {row["uid"] for row in data["accounts"] if row["bans"] and not row["member"]}
    check(all(m["userId"] not in removed for m in policies["channelMembers"]), "ban did not detach")
    stack.ban_times = {
        row["id"]: [ban["at"] for ban in row["bans"]]
        for row in data["accounts"] if row["bans"]
    }
    payload = canonical(data)
    (stack.path / "export.json").write_bytes(payload)
    manifest = manifest | {"sha256": sha256(payload).hexdigest()}
    (stack.path / "manifest.json").write_bytes(canonical(manifest))
    return manifest


def attachment(stack, uid, fid, denial):
    # Every (fileId,userId) pair is distinct. No synthetic query arguments.
    token = "Convex " + stack.env["CONVEX_SELF_HOSTED_ADMIN_KEY"]
    args = {
        "path": "files:authorizeDownload",
        "args": {"fileId": fid, "userId": uid},
        "format": "json",
    }
    result, _ = post(
        stack.env["CONVEX_SELF_HOSTED_URL"] + "/api/query", args, Authorization=token
    )
    if denial:
        check(
            result["status"] == "error" and denial in result["errorMessage"],
            "unexpected download error",
        )
        return False
    check(result["status"] == "success" and result["value"], "download failed")
    return True


def answers(stack, refs, fixture):
    result = {}
    last = None
    for i, case in sorted(enumerate(fixture["cases"]), key=lambda pair: pair[1]["at"]):
        uid = refs["ids"][f"user{case['user']:03}"]
        at, group = case["at"], case["group"]
        if last is not None and last != at:
            stack.set_clock(
                datetime.fromtimestamp(at / 1000, UTC).strftime("%Y-%m-%d %H:%M:%S")
            )
        last = at
        if group == "attachment":
            fid = list(refs["files"].values())[case["resource"]]
            reply = {
                "at": call(stack, "clock"),
                "allow": attachment(stack, uid, fid, case.get("denial")),
                "fresh": "distinct arguments",
            }
        else:
            channel = refs["restricted" if group == "private" else "channel"]
            reply = call(stack, "judge", userId=uid, group=group, channelId=channel)
            reply["fresh"] = "mutation"
        check(
            abs(reply["at"] - at) <= 2, f"source clock drift {i}: {reply['at']} vs {at}"
        )
        result[i] = {
            "case": case,
            "source": int(reply["at"]),
            "allow": reply["allow"],
            "fresh": reply["fresh"],
        }
    return [result[i] for i in range(len(result))]
