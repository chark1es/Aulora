"""A small client for the tests: sign-in, second factor, commands, queries."""
import base64
import hashlib
import hmac
import json
import os
import struct
import sys
import time
import urllib.error
import urllib.request

PASSWORD = os.environ.get("CI_PASSWORD", "a long synthetic password 7391")
EMAIL = "owner@example.com"


class Refused(Exception):
    def __init__(self, status, body):
        super().__init__(f"HTTP {status}: {body}")
        self.status = status


class Client:
    def __init__(self, site, token=None):
        self.site, self.token = site, token

    def post(self, path, body):
        headers = {"content-type": "application/json"}
        if self.token:
            headers["authorization"] = f"Bearer {self.token}"
        request = urllib.request.Request(self.site + path, json.dumps(body).encode(), headers)
        try:
            with urllib.request.urlopen(request, timeout=60) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as error:
            raise Refused(error.code, error.read().decode()) from None

    def sign_in(self, secret=None):
        answer = self.post("/v2/auth/sign-in", {"email": EMAIL, "password": PASSWORD})
        if answer["type"] == "factor":
            answer = self.post(
                "/v2/auth/factor", {"challenge": answer["challenge"], "code": code(secret)}
            )
        self.token = answer["token"]
        return self.token

    def command(self, name, args):
        now = int(time.time() * 1000)
        call = {"op": f"ci-{time.time_ns()}", "epoch": now, "name": name, "args": args}
        return self.post("/v2/command", call)

    def content(self, file):
        opened = self.query("files.open", {"file": file})
        with urllib.request.urlopen(self.site + opened["url"], timeout=60) as answer:
            content = answer.read()
        assert content, "an empty document"
        return hashlib.sha256(content).hexdigest()

    def query(self, name, args=None):
        return self.post(f"/v2/query/{name}", args or {})


def code(secret):
    """RFC 6238 with SHA-1, six digits and 30 seconds."""
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    digest = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    start = digest[-1] & 15
    number = struct.unpack(">I", digest[start : start + 4])[0] & 0x7FFFFFFF
    return f"{number % 1_000_000:06}"


def updated(client, action, done, version=None, minutes=8):
    """Asks for one operation and waits for its end, as the app does."""
    request = {"action": action, **({"version": version} if version else {})}
    until = time.time() + minutes * 60
    while True:
        try:
            client.command("operations.request_update", request)
            break
        except Refused as error:
            # The watcher may be looking for a release by itself right now.
            if error.status != 409 or time.time() > until:
                raise
            time.sleep(3)
    while time.time() < until:
        time.sleep(3)
        try:
            state = client.query("operations.updates")
        except (Refused, OSError):
            continue  # It is away while it is updated.
        print(state["phase"], state.get("step"), flush=True)
        if state.get("error"):
            sys.exit(f"the update failed: {state['error']}")
        if done(state):
            return
    sys.exit(f"{action} took too long")


def main():
    site, what, *rest = sys.argv[1:]
    client = Client(site)
    if what == "enroll":
        # A fresh session counts as confirmed.
        client.sign_in()
        secret = client.post("/v2/auth/factor/enroll", {})["secret"]
        client.post("/v2/auth/factor/enable", {"code": code(secret)})
        print(secret)
    elif what == "sign-in":
        # A code works once, and the one before may have been this one.
        time.sleep(31)
        print(client.sign_in(rest[0]))
    elif what == "addon":
        client.token, addon, enabled = rest
        client.command("access.set_addon", {"addon": addon, "enabled": enabled == "on"})
    elif what == "try-summaries":
        # As the form does before it is saved.
        client.token, address, key = rest
        form = {"provider": "openai_compatible", "baseUrl": address, "key": key, "model": "m"}
        try:
            client.post("/v2/transcription/test", form)
        except Refused as error:
            sys.exit(str(error))
    elif what == "make-file":
        # An empty document. It prints the digest of what the server gives back.
        client.token, file = rest
        once = {"save": f"ci-{time.time_ns()}", "epoch": int(time.time() * 1000)}
        new = {"file": file, "once": once, "name": "Later.docx", "format": "docx"}
        client.post("/v2/files/new", {**new, "place": {"kind": "private"}})
        print(client.content(file))
    elif what == "query-file":
        client.token, file = rest
        print(json.dumps(client.query("files.open", {"file": file})["file"]))
    elif what == "open-file":
        client.token, file = rest
        print(client.content(file))
    elif what == "password":
        print(client.sign_in())
    elif what == "alive":
        client.token = rest[0]
        print(client.query("identity.me")["email"])
    elif what == "new-codes":
        client.token = rest[0]
        assert len(client.post("/v2/auth/factor/codes", {})["codes"]) == 10
    elif what == "backup":
        client.token = rest[0]
        wanted = client.command("operations.request_backup", {})
        for _ in range(60):
            time.sleep(2)
            found = [b for b in client.query("operations.backups") if b["id"] == wanted]
            if found and found[0]["state"] not in ("requested", "running"):
                sys.exit(None if found[0]["state"] == "succeeded" else str(found[0]))
        sys.exit("nobody made the backup")
    elif what == "update":
        client.token, version = rest
        updated(client, "check", lambda s: s["latestVersion"] == version and s["phase"] == "idle")
        updated(client, "download", lambda s: s["phase"] == "ready")
        try:
            client.command("operations.request_update", {"action": "install", "version": "0.0.1"})
            sys.exit("it installs a version that nobody was shown")
        except Refused as error:
            assert error.status == 409, error
        installed = lambda s: s["currentVersion"] == version and s["phase"] == "idle"
        updated(client, "install", installed, version)
    else:
        sys.exit(f"unknown: {what}")


# load.py imports this file.
if __name__ == "__main__":
    main()
