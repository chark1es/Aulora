import base64
import hmac
import json
import secrets
from urllib.parse import parse_qs, urlparse
from urllib.request import Request, urlopen

from fixture import CLOCK, NOW, PROVIDER, SPECIAL, canonical, plaintext


def post(url, data, **headers):
    req = Request(
        url, json.dumps(data).encode(), {"Content-Type": "application/json", **headers}
    )
    with urlopen(req, timeout=60) as response:
        return json.load(response), response.headers


def call(stack, function, kind="mutation", **args):
    url = stack.env["CONVEX_SELF_HOSTED_URL"] + "/api/" + kind
    path = function if ":" in function else "identity:" + function
    token = "Convex " + stack.env["CONVEX_SELF_HOSTED_ADMIN_KEY"]
    result, _ = post(
        url, {"path": path, "args": args, "format": "json"}, Authorization=token
    )
    if result["status"] != "success":
        raise RuntimeError("failed " + path)
    return result["value"]


def code(uri):
    key = parse_qs(urlparse(uri).query)["secret"][0]
    digest = hmac.digest(
        base64.b32decode(key + "=" * (-len(key) % 8)),
        (NOW // 30000).to_bytes(8),
        "sha1",
    )
    offset = digest[-1] & 15
    return f"{(int.from_bytes(digest[offset : offset + 4]) & 0x7FFFFFFF) % 1000000:06}"


def local(stack, user):
    url = stack.site + "/api/auth/"
    password = secrets.token_hex(20)
    if user.get("unicodePassword"):
        password += "Ｆéﬃ"
    result, headers = post(
        url + "sign-up/email",
        {"email": user["email"], "name": user["id"], "password": password},
    )
    cookie = "; ".join(c.split(";")[0] for c in headers.get_all("set-cookie"))
    if user["id"] == "user001":
        req = Request(url + "convex/token", headers={"Cookie": cookie})
        with urlopen(req, timeout=60) as response:
            stack.owner_token = json.load(response)["token"]
    stack.keys[user["id"]] = {"password": password}
    return result["user"]["id"], cookie


def enroll(stack, user, uid, cookie):
    def submit(endpoint, **data):
        url = stack.site + "/api/auth/two-factor/" + endpoint
        return post(url, data, Origin=stack.site, Cookie=cookie)[0]

    proof = stack.keys[user["id"]]
    data = submit("enable", password=proof["password"])
    spent, unused = data["backupCodes"][:2]
    proof.update(otp=code(data["totpURI"]), unused=unused)
    if user.get("pending"):
        proof["pending"] = True
        return
    submit("verify-backup-code", code=spent)
    submit("verify-totp", code=proof["otp"])
    proof["spent"] = spent
    if user.get("legacy"):
        call(stack, "factorShape", userId=uid, update={"verified": None})
    if "failures" in user:
        call(stack, "factorShape", userId=uid, update={
            "failedVerificationCount": user["failures"], "lockedUntil": user["lockedUntil"]
        })


def ridgeline(user, secret):
    """Local synthetic issuer. Sign a short-lived, audience-bound OIDC ID token."""

    def encode(data):
        return base64.urlsafe_b64encode(data).rstrip(b"=")

    now = NOW // 1000
    header = encode(canonical({"alg": "HS256", "typ": "JWT"}))
    claims = encode(
        canonical(
            {
                "iss": PROVIDER["issuer"],
                "sub": user["subject"],
                "aud": "identity",
                "iat": now,
                "exp": now + 60,
                "email_verified": True,
                "email": user["email"],
                "name": user["id"],
            }
        )
    )
    body = header + b"." + claims
    return (body + b"." + encode(hmac.digest(secret.encode(), body, "sha256"))).decode()


def owner_mutation(stack, path, **args):
    result, _ = post(
        stack.env["CONVEX_SELF_HOSTED_URL"] + "/api/mutation",
        {"path": path, "args": args, "format": "json"},
        Authorization="Bearer " + stack.owner_token,
    )
    if result["status"] != "success":
        raise RuntimeError("owner mutation failed " + path)
    return result["value"]


def signups(stack, users):
    ids = {}
    cookies = {}
    for user in users:
        name = user["id"]
        if "subject" not in user and user.get("nonmember") != "invite":
            ids[name], cookies[name] = local(stack, user)
    call(stack, "owners", owners=[ids[u["id"]] for u in users if u["owner"]])
    expired, = [ids[u["id"]] for u in users if u.get("nonmember") == "expired"]
    owner_mutation(stack, "members:ban", userId=expired, durationMs=1000)
    for user in users:
        if user.get("ban", {}).get("at", NOW) < NOW:
            issue_ban(stack, ids[user["id"]], user["ban"])
    stack.set_clock(CLOCK)
    stack.reset = int(call(stack, "clock"))
    if abs(stack.reset - NOW) > 2:
        raise ValueError("wrong source clock")
    call(stack, "prune", userId=expired)
    return ids, cookies


def accounts(stack, users):
    ids, cookies = signups(stack, users)
    for user in users:
        name = user["id"]
        if "subject" in user:
            token = ridgeline(user, stack.oidc_secret)
            ids[name] = call(stack, "linked", "action", token=token)
        if user["totp"] or user.get("pending"):
            enroll(stack, user, ids[name], cookies[name])
        if user["moderator"] or user["administrator"]:
            call(
                stack, "members:attachRolesFromAuth", userId=ids[name],
                roleNames=["moderator" if user["moderator"] else "administrator"],
            )
    owner_mutation(stack, "server:updateSettings", inviteOnly=True)
    invited, = [u for u in users if u.get("nonmember") == "invite"]
    ids[invited["id"]], _ = local(stack, invited)
    return {u["id"]: ids[u["id"]] for u in users}


def issue_ban(stack, uid, ban):
    args = {"userId": uid, "reason": ban["reason"]}
    if "expiresAt" in ban:
        args["durationMs"] = ban["expiresAt"] - ban["at"]
    owner_mutation(stack, "members:ban", **args)


def remove_members(stack, users, ids, channel):
    for user in users:
        uid = ids[user["id"]]
        if user.get("nonmember") == "kick":
            owner_mutation(stack, "members:kick", userId=uid)
        ban = user.get("ban")
        if not ban or ban["at"] < NOW:
            continue
        issue_ban(stack, uid, ban)
        if user.get("staleMembership"):
            call(stack, "staleMembership", userId=uid, channelId=channel)


def seed(stack, fixture):
    call(stack, "initialize")
    users = fixture["accounts"]
    ids = accounts(stack, users)
    resource = call(
        stack,
        "resources",
        readers=[ids[u["id"]] for u in users if u["private"] and "ban" not in u],
        denied=[ids[f"user{i:03}"] for i in range(23, 43)],
        implicit=next(ids[u["id"]] for u in users if u["implicitEveryone"]),
        removed=[ids[u["id"]] for u in users if u.get("ban", {}).get("at") == NOW],
        noView=ids["user043"],
        moderator=ids["user004"],
        privateDeny=ids["user023"],
        nonmember=ids["user060"],
        categoryAdmin=ids["user021"],
        channelAdmin=ids["user022"],
    )
    remove_members(stack, users, ids, resource["restricted"])
    return records(stack, fixture, ids, resource)


def message_history(stack, channel, bodies, placement):
    def send(name, **args):
        return owner_mutation(stack, "messages:send", channelId=channel,
                              body=plaintext(name).decode(), **args)

    root = send("draft")
    reply = send("reply", replyToId=root)
    thread = send("thread", threadRootId=root)
    owner_mutation(stack, "messages:edit", messageId=root, body=plaintext("root").decode())
    owner_mutation(stack, "messages:remove", messageId=reply)
    owner_mutation(stack, "messages:pin", messageId=root)
    history = call(stack, "history", root=root, reply=reply, thread=thread)
    stack.history_times = {}
    for name, result in zip(SPECIAL, history, strict=True):
        if result["times"]:
            times = result["times"]
            if any(type(value) not in (float, int) or int(value) != value for value in times.values()):
                raise ValueError("non-integral history timestamp")
            stack.history_times[name] = {key: int(value) for key, value in times.items()}
        bodies[name] = result["id"]
        placement[name] = channel
        stack.digests[name] = result["digest"]


def records(stack, fixture, ids, resource):
    stack.digests = {}
    placement = {}
    files = {}
    bodies = {}
    for kind, dest in (("file", files), ("body", bodies)):
        for i, row in enumerate(fixture["files" if kind == "file" else "bodies"]):
            if row["id"] in SPECIAL:
                continue
            args = {
                "version": row["version"],
                "plain": plaintext(row["id"]).decode(),
                "authorId": ids["user003"],
                "channelId": resource[row["channel"]],
            }
            if kind == "body":
                args["attachmentIds"] = list(files.values())[i : i + 1]
            result = call(
                stack, kind, "action" if kind == "file" else "mutation", **args
            )
            if result["digest"] != row["digest"]:
                raise ValueError("source digest mismatch")
            placement[row["id"]] = args["channelId"]
            dest[row["id"]] = result["id"]
            stack.digests[row["id"]] = result["digest"]
    message_history(stack, resource["channel"], bodies, placement)
    return dict(ids=ids, files=files, bodies=bodies, placement=placement, **resource)
