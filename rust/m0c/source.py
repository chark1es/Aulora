"""Disposable tagged source. Only loopback ports are published."""

import base64
import os
import secrets
import shutil
import subprocess
import sys
import time
from contextlib import contextmanager
from datetime import UTC, datetime
from pathlib import Path
from urllib.request import urlopen

from fixture import HERE, NOW, PROVIDER
from seed import call

ROOT = HERE.parents[1]
TAG = "v1.9.1"
REV = "2eac65994ff083c7218125af9ad9dea2b892b382"


def dependencies(path):
    # v1.9.1's Better Auth writes two lockout fields missing from its component.
    # Extend only this disposable install, using the plugin's actual field types.
    schema = path / "node_modules/@convex-dev/better-auth/dist/component/schema.js"
    text = schema.read_text()
    marker = "twoFactor: defineTable({"
    if text.count(marker) != 1:
        raise ValueError("unexpected auth schema")
    # Bun may hardlink installed files to its cache. Replace, never write through.
    schema.unlink()
    schema.write_text(
        text.replace(
            marker,
            marker
            + """
        failedVerificationCount: v.optional(v.number()),
        lockedUntil: v.optional(v.union(v.null(), v.number())),""",
        )
    )


def project(tmp):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT)

    if git("rev-parse", TAG + "^{}").decode().strip() != REV:
        raise ValueError("unexpected source")
    # Source and dependencies both come from the tag, never from the checkout.
    # Bun needs every workspace manifest to accept the tagged lockfile.
    archive = git("archive", REV, "package.json", "bun.lock", "apps", "packages")
    subprocess.run(["tar", "xf", "-"], cwd=tmp, input=archive, check=True)
    # The Convex CLI needs no lifecycle scripts. HOME keeps the cache disposable.
    subprocess.run(
        [
            "bun",
            "install",
            "--frozen-lockfile",
            "--ignore-scripts",
            "--filter",
            "@aulora/convex",
        ],
        cwd=tmp,
        env={"PATH": os.environ["PATH"], "HOME": str(tmp)},
        check=True,
    )
    path = tmp / "packages/convex"
    dependencies(path)
    shutil.copy(HERE / "identity.ts", path / "convex/identity.ts")
    return path


class Stack:
    def __init__(self, tmp, reference):
        self.reference = reference
        self.path = project(tmp)
        clock = tmp / "clock"
        clock.mkdir()
        # The non-MT build races on shared timestamp buffers in Convex workers.
        library = "libfaketimeMT.so.1"
        override = os.environ.get("FAKETIME_LIB")
        path = Path(override) if override else next(
            Path("/usr/lib").glob(f"*/faketime/{library}"), None
        )
        if not path or path.name != library or not path.is_file():
            raise ValueError(f"set FAKETIME_LIB to the path of {library}")
        shutil.copy(path, clock)
        self.clock = clock / "time"
        self.clock.write_text("2026-12-16 11:59:00")
        self.pg = secrets.token_hex(24)
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": str(tmp),
            "CLOCK_DIR": str(clock),
            "PG_PASSWORD": self.pg,
            "INSTANCE_SECRET": secrets.token_hex(32),
        }
        self.name = "identity" + secrets.token_hex(6)
        self.oidc_secret = secrets.token_hex(32)
        self.keys = {
            "auth": secrets.token_hex(32),
            "kek": base64.b64encode(os.urandom(32)).decode(),
        }

    def compose(self, *args, timeout=None):
        cmd = ["docker", "compose", "-p", self.name, "-f", HERE / "compose.yaml", *args]
        return subprocess.check_output(
            cmd, env=os.environ | self.env, text=True, timeout=timeout
        ).strip()

    def cli(self, *args):
        result = subprocess.run(
            ["node_modules/.bin/convex", *args],
            env=self.env,
            cwd=self.path,
            check=False,
            capture_output=True,
            text=True,
        )
        if result.returncode:
            raise RuntimeError(f"Convex {args[0]} failed")
        return result.stdout

    def start(self):
        if self.reference:
            self.reference.prepare(self)
        self.compose("up", "-d")

        def address(service, port):
            return self.compose("port", service, str(port))

        pg = address("pg", 5432)
        self.db = f"postgres://postgres:{self.pg}@{pg}/postgres"
        url = "http://" + address("convex", 3210)
        self.site = "http://" + address("convex", 3211)
        if self.reference:
            self.reference.forward([pg, url[7:], self.site[7:]])
        for _ in range(60):
            try:
                with urlopen(url + "/version", timeout=2):
                    break
            except OSError:
                time.sleep(1)
        else:
            raise RuntimeError("Convex unavailable")
        key = self.compose(
            "exec", "-T", "convex", "./generate_admin_key.sh"
        ).splitlines()[-1]
        self.env.update(CONVEX_SELF_HOSTED_URL=url, CONVEX_SELF_HOSTED_ADMIN_KEY=key)
        self.deploy()
        # Start two seconds early to exercise a genuine expiry before export.
        self.set_clock(datetime.fromtimestamp(NOW / 1000 - 2, UTC).strftime("%Y-%m-%d %H:%M:%S"))

    def set_clock(self, stamp):
        value = stamp.replace("T", " ").rstrip("Z")
        expected = int(
            datetime.fromisoformat(value).replace(tzinfo=UTC).timestamp() * 1000
        )
        for attempt in range(2):
            # Rename in the guest so Docker Desktop cannot delay a bind mount update.
            self.compose(
                "exec",
                "-T",
                "convex",
                "sh",
                "-ec",
                'echo "$1" > /tmp/next-clock && mv /tmp/next-clock /tmp/identity-clock',
                "sh",
                value,
                timeout=5,
            )
            current = int(call(self, "clock", timeout=5))
            if abs(current - expected) <= 2:
                return current
            if attempt == 0:
                print(
                    f"retrying clock reset: Convex returned {current}, expected {expected}",
                    file=sys.stderr,
                )
                time.sleep(0.1)
        raise ValueError(
            f"clock reset failed after 2 attempts: Convex returned {current}, expected {expected}"
        )

    def deploy(self):
        env = {
            "BETTER_AUTH_SECRET": self.keys["auth"],
            "AULORA_ENCRYPTION_KEY": self.keys["kek"],
            "SITE_URL": self.site,
            "CONVEX_SITE_URL": "http://127.0.0.1:3211",
            "OIDC_ISSUER": PROVIDER["issuer"],
            "OIDC_DISPLAY_NAME": PROVIDER["name"],
            "OIDC_CLIENT_ID": "identity",
            "OIDC_DISCOVERY_URL": PROVIDER["issuer"]
            + "/.well-known/openid-configuration",
            "OIDC_CLIENT_SECRET": self.oidc_secret,
        }
        path = self.path / "settings"
        path.write_text("".join(f"{k}={v}\n" for k, v in env.items()))
        self.cli("env", "set", "--from-file", str(path))
        self.cli("env", "set", "BOT_JWT_PUBLIC_JWK", " ")
        self.cli("deploy", "--yes", "--typecheck", "disable", "--codegen", "disable")


@contextmanager
def source(tmp, reference):
    stack = Stack(tmp, reference)
    try:
        stack.start()
        yield stack
    finally:
        try:
            stack.compose("down", "-v", "--timeout", "2")
        finally:
            if reference and hasattr(reference, "directory"):
                reference.close()
