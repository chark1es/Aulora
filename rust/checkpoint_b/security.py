"""Session certificate, pairing codes, agent credentials and secret files.

A pairing code is 100 bits: 60 bits of the control certificate's SHA-256 and a
40-bit one-time secret. The desktop checks the certificate against the code
before it sends anything, so a machine in the middle can't present its own.
"""
import getpass
import hashlib
import hmac
import ipaddress
import json
import os
import secrets
import ssl
import sys
import tempfile
import time
from pathlib import Path

from . import procs

ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"  # Crockford, no I L O U
PREFIX_BITS = 60
SECRET_BITS = 40
CODE_LENGTH = (PREFIX_BITS + SECRET_BITS) // 5
# There is no lockout. The Host takes one attempt a second from each address and
# a code lives 15 minutes, so one address gets 900 guesses at a 40-bit secret,
# and a whole /24 of them about one chance in five million. A lockout would let
# anyone on the LAN block the session.
CODE_LIFETIME = 15 * 60


class PairingError(ValueError):
    pass


def restrict(path):
    """Owner-only access. Mode bits mean little on Windows, so set the ACL."""
    if sys.platform == "win32":
        inherit = "(OI)(CI)" if path.is_dir() else ""
        procs.run(["icacls", path, "/inheritance:r", "/grant:r",
                   f"{getpass.getuser()}:{inherit}F"], check=True, capture_output=True)
    else:
        path.chmod(0o700 if path.is_dir() else 0o600)


def private_directory(path):
    path.mkdir(parents=True, exist_ok=True)
    restrict(path)
    return path


def write_secret(path, text):
    """Replace atomically. A crash leaves the old file or the new one."""
    descriptor, temporary = tempfile.mkstemp(dir=path.parent, suffix=".part")  # mode 0600
    with os.fdopen(descriptor, "w") as stream:
        stream.write(text)
    if sys.platform == "win32":
        restrict(Path(temporary))
    os.replace(temporary, path)


def read_json(path):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        raise SystemExit(f"{path} is unreadable. Delete it and pair again.") from None


def make_certificate(directory, address, name="cert"):
    """A self-signed leaf for one IP address, like the harness makes for 127.0.0.1."""
    cert, key = directory / f"{name}.pem", directory / f"{name}-key.pem"
    address = ipaddress.ip_address(address)
    write_secret(key, "")
    procs.run(
        ["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-x509", "-days", "7",
         "-subj", "/CN=aulora-checkpoint-b", "-addext", f"subjectAltName=IP:{address}",
         "-addext", "basicConstraints=critical,CA:FALSE",
         "-keyout", key, "-out", cert],
        check=True, capture_output=True)
    restrict(key)
    return cert, key


def prefix(pem):
    digest = hashlib.sha256(ssl.PEM_cert_to_DER_cert(pem)).digest()
    return int.from_bytes(digest[:8], "big") >> (64 - PREFIX_BITS)


def new_secret():
    return secrets.randbits(SECRET_BITS)


def encode_code(pem, secret):
    value = prefix(pem) << SECRET_BITS | secret
    letters = [ALPHABET[value >> shift & 31] for shift in range((CODE_LENGTH - 1) * 5, -1, -5)]
    return "-".join("".join(letters[i:i + 5]) for i in range(0, CODE_LENGTH, 5))


def decode_code(code):
    letters = code.upper().replace("-", "").replace(" ", "")
    letters = letters.translate(str.maketrans("ILO", "110"))
    if len(letters) != CODE_LENGTH or set(letters) - set(ALPHABET):
        raise PairingError("that is not a pairing code. Type all 20 characters shown on the Host.")
    value = 0
    for letter in letters:
        value = value << 5 | ALPHABET.index(letter)
    return value >> SECRET_BITS, value & (1 << SECRET_BITS) - 1


def pinned_context(pem, code):
    """A TLS context that trusts only the certificate the code names."""
    expected, secret = decode_code(code)
    if not hmac.compare_digest(str(prefix(pem)), str(expected)):
        raise PairingError(
            "the Host's certificate does not match this code. Check the code first: one "
            "mistyped character does this, and so does a code from an earlier start of the "
            "Host. Then check the address. If both are right and it happens again, something "
            "between you and the Host may be intercepting: stop.")
    return trusting(pem), secret


def trusting(pem):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(cadata=pem)
    return context


def hashed(value):
    return hashlib.sha256(value.encode()).hexdigest()


class Pairing:
    """One-time codes per desktop slot, and the credentials they buy."""

    def __init__(self, path=None, clock=time.monotonic):
        self.path = path
        self.clock = clock
        self.codes = {}
        self.agents = read_json(path) if path and path.exists() else {}

    def offer(self, slot, pem, lifetime=CODE_LIFETIME):
        secret = new_secret()
        self.codes[slot] = (hashed(str(secret)), self.clock() + lifetime)
        return encode_code(pem, secret)

    def redeem(self, slot, secret):
        offered = self.codes.get(slot)
        if not offered or not hmac.compare_digest(offered[0], hashed(str(secret))):
            raise PairingError("wrong or already used code")
        if self.clock() > offered[1]:
            del self.codes[slot]
            raise PairingError("this code expired. Restart the host for a new one.")
        del self.codes[slot]
        token = secrets.token_hex(32)
        self.agents[slot] = hashed(token)
        self.save()
        return token

    def slot(self, token):
        digest = hashed(token)
        return next((slot for slot, known in self.agents.items()
                     if hmac.compare_digest(known, digest)), None)

    def forget(self, slot):
        self.agents.pop(slot, None)
        self.save()

    def save(self):
        if self.path:
            write_secret(self.path, json.dumps(self.agents))
