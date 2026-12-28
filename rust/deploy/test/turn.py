"""Asks the call relay for permission to reach peers, as anyone in a call can.
turn.py <relay> <secret> <address>... prints each address with the relay's
answer: 200, or the number of its refusal."""
import base64
import hashlib
import hmac
import os
import socket
import struct
import sys
import time

COOKIE = 0x2112A442
relay, secret, *peers = sys.argv[1:]
connection = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
connection.settimeout(3)
connection.connect((relay, 3478))
name = f"{int(time.time()) + 300}:ci"
password = base64.b64encode(hmac.new(secret.encode(), name.encode(), hashlib.sha1).digest())


def attribute(kind, value):
    return struct.pack(">HH", kind, len(value)) + value + b"\0" * (-len(value) % 4)


def ask(kind, body, key=None):
    identity = os.urandom(12)
    length = len(body) + (24 if key else 0)
    message = struct.pack(">HHI", kind, length, COOKIE) + identity + body
    if key:
        message += attribute(0x0008, hmac.new(key, message, hashlib.sha1).digest())
    for _ in range(4):
        connection.send(message)
        try:
            answer = connection.recv(2048)
        except TimeoutError:
            continue
        if answer[8:20] == identity:
            break
    else:
        sys.exit("the relay is silent")
    found, rest = {}, answer[20:]
    while rest:
        kind, size = struct.unpack(">HH", rest[:4])
        found[kind] = rest[4 : 4 + size]
        rest = rest[4 + size + (-size % 4) :]
    status = found[0x0009][2] * 100 + found[0x0009][3] if 0x0009 in found else 200
    return status, found


transport = attribute(0x0019, b"\x11\0\0\0")
status, found = ask(0x0003, transport)
assert status == 401, status
realm, nonce = found[0x0014], found[0x0015]
key = hashlib.md5(b":".join([name.encode(), realm, password])).digest()
signed = attribute(0x0006, name.encode()) + attribute(0x0014, realm) + attribute(0x0015, nonce)
status, _ = ask(0x0003, transport + signed, key)
assert status == 200, f"no address at the relay: {status}"
for peer in peers:
    raw = struct.unpack(">I", socket.inet_aton(peer))[0] ^ COOKIE
    address = struct.pack(">BBHI", 0, 1, 7882 ^ (COOKIE >> 16), raw)
    status, _ = ask(0x0008, attribute(0x0012, address) + signed, key)
    print(peer, status)
