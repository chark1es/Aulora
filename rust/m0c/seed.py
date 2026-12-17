import base64
import hmac
import json
import secrets
from urllib.parse import parse_qs, urlparse
from urllib.request import Request, urlopen

from fixture import NOW, PROVIDER, canonical, plaintext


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
    proof = {"password": password}
    if user["totp"]:
        cookie = "; ".join(c.split(";")[0] for c in headers.get_all("set-cookie"))
        if user["id"] == "user001":
            req = Request(url + "convex/token", headers={"Cookie": cookie})
            with urlopen(req, timeout=60) as response:
                stack.owner_token = json.load(response)["token"]
        data, _ = post(
            url + "two-factor/enable",
            {"password": password},
            Origin=stack.site,
            Cookie=cookie,
        )
        spent, unused = data["backupCodes"][:2]
        post(
            url + "two-factor/verify-backup-code",
            {"code": spent},
            Origin=stack.site,
            Cookie=cookie,
        )
        otp = code(data["totpURI"])
        post(
            url + "two-factor/verify-totp",
            {"code": otp},
            Origin=stack.site,
            Cookie=cookie,
        )
        proof.update(otp=otp, spent=spent, unused=unused)
    stack.keys[user["id"]] = proof
    return result["user"]["id"]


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


def accounts(stack, fixture):
    ids = {}
    for user in fixture["accounts"]:
        name = user["id"]
        if "subject" in user:
            uid = call(
                stack,
                "linked",
                "action",
                token=ridgeline(user, stack.oidc_secret),
            )
        else:
            uid = local(stack, user)
        ids[name] = uid
        if user["moderator"] or user["administrator"]:
            call(
                stack,
                "members:attachRolesFromAuth",
                userId=uid,
                roleNames=["moderator" if user["moderator"] else "administrator"],
            )
    return ids


def ban_members(stack, fixture, ids):
    for user in fixture["accounts"]:
        ban = user.get("ban")
        if not ban:
            continue
        args = {"userId": ids[user["id"]], "reason": ban["reason"]}
        if "expiresAt" in ban:
            args["durationMs"] = ban["expiresAt"] - ban["at"]
        result, _ = post(
            stack.env["CONVEX_SELF_HOSTED_URL"] + "/api/mutation",
            {"path": "members:ban", "args": args, "format": "json"},
            Authorization="Bearer " + stack.owner_token,
        )
        if result["status"] != "success":
            raise RuntimeError("owner ban failed")


def seed(stack, fixture):
    stack.reset = int(call(stack, "clock"))
    if abs(stack.reset - NOW) > 2:
        raise ValueError("wrong source clock")
    call(stack, "initialize")
    ids = accounts(stack, fixture)

    def selected(flag):
        return [ids[u["id"]] for u in fixture["accounts"] if u[flag]]

    resource = call(
        stack,
        "resources",
        owners=selected("owner"),
        readers=selected("private"),
        denied=list(ids.values())[22:42],
        implicit=selected("implicitEveryone")[0],
        removed=[ids[u["id"]] for u in fixture["accounts"] if "ban" in u],
    )
    ban_members(stack, fixture, ids)
    stack.digests = {}
    placement = {}
    files = {}
    bodies = {}
    for kind, dest in (("file", files), ("body", bodies)):
        for i, row in enumerate(fixture["files" if kind == "file" else "bodies"]):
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
    return dict(ids=ids, files=files, bodies=bodies, placement=placement, **resource)
