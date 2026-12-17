"""Canonical, credential-free Identity-100."""

import json
from datetime import datetime
from hashlib import sha256
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLOCK = "2026-12-16T12:00:00Z"
NOW = int(datetime.fromisoformat(CLOCK).timestamp()) * 1000
EXPIRY = NOW + 3600000
SEED = "identity-100-v14"
PROVIDER = {"name": "Ridgeline", "issuer": "https://oidc.example.test"}


def canonical(value):
    return json.dumps(
        value, separators=(",", ":"), sort_keys=True, ensure_ascii=False
    ).encode()


def account(i):
    name = f"user{i:03}"
    user = {
        "id": name,
        "email": f"{name}@example.test",
        "owner": i <= 2,
        "totp": i <= 10,
        "moderator": 4 <= i <= 19 or i == 81,
        "administrator": i == 3,
        "implicitEveryone": i == 4,
        "private": (3 <= i <= 22 and i != 20) or i == 81,
    }
    if i == 9:
        user["legacy"] = True
    if i == 10:
        user.update(failures=5, lockedUntil=NOW + 300000)
    if i == 11:
        user["pending"] = True
    if i in (58, 59, 60):
        user["nonmember"] = {58: "kick", 59: "expired", 60: "invite"}[i]
    if i == 81:
        user["staleMembership"] = True
    if i == 60:
        user["unicodePassword"] = True
    if i > 60:
        user["subject"] = f"ridge-{i}"
    if i > 80:
        user["ban"] = {"reason": f"fixture-{i}", "at": NOW}
        if i > 90:
            user["ban"]["expiresAt"] = EXPIRY
    return user


def plaintext(name):
    return f"{SEED}/{name}".encode()


def records(kind, count):
    for i in range(1, count + 1):
        name = f"{kind}{i:03}"
        yield {
            "id": name,
            "version": str(1 if i <= count // 2 else 2),
            "digest": sha256(plaintext(name)).hexdigest(),
            "channel": "channel" if i <= 20 else "restricted",
        }


def download_denial(actor, resource, reason):
    return {
        "group": "attachment", "user": actor, "at": NOW,
        "resource": resource, "denial": reason,
    }


def cases():
    for group, start in (
        ("role", 1),
        ("override", 3),
        ("private", 3),
    ):
        actors = [*range(start, start + 38), 82, 83]
        actors[actors.index(20)] = 81  # Active ban with otherwise valid grants.
        for n, actor in enumerate(actors):
            yield {"group": group, "user": actor, "at": NOW, "resource": n % 20}
    for n in range(20):
        yield {"group": "attachment", "user": 23 + n, "at": NOW, "resource": n}
    for n in range(18):
        yield download_denial(23 + n, n + 20, "Not a channel member")
    yield download_denial(81, 0, "You are banned from this workspace")
    yield download_denial(43, 1, "Missing permission")
    for i in range(10):
        for user, at in (
            (81 + i, NOW),
            (71 + i, NOW),
            (91 + i, EXPIRY - 1000),
            (91 + i, EXPIRY + 1000),
        ):
            yield {"group": "ban", "user": user, "at": at, "resource": 0}


def generate():
    return {
        "seed": SEED,
        "clock": CLOCK,
        "provider": PROVIDER,
        "cases": list(cases()),
        "accounts": [account(i) for i in range(1, 101)],
        "bodies": list(records("body", 100)),
        "files": list(records("file", 50)),
    }


def verified():
    data = generate()
    payload = canonical(data)
    if (HERE.parent / "evidence/m0c/fixture.json").read_bytes() != payload:
        raise ValueError("archive fixture mismatch")
    digest = sha256(payload).hexdigest()
    if digest != (HERE / "fixture.sha256").read_text().strip():
        raise ValueError("fixture digest mismatch")
    return data, digest


if __name__ == "__main__":
    print(verified()[1])
