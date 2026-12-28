"""Joins a call as any app does, and prints every STUN and TURN server that LiveKit
names in its answer.

    join.py <address> <port>        with LIVEKIT_KEY and LIVEKIT_SECRET"""
import base64
import hashlib
import hmac
import json
import os
import re
import socket
import struct
import sys
import time

host, port = sys.argv[1], int(sys.argv[2])


def part(value):
    return base64.urlsafe_b64encode(value).rstrip(b"=")


may = {"room": f"aulora-test-{os.urandom(6).hex()}", "roomJoin": True}
now = int(time.time())
body = {"iss": os.environ["LIVEKIT_KEY"], "sub": "test", "nbf": now - 5, "exp": now + 60, "video": may}
signed = b".".join(part(json.dumps(one).encode()) for one in ({"alg": "HS256", "typ": "JWT"}, body))
tag = hmac.new(os.environ["LIVEKIT_SECRET"].encode(), signed, hashlib.sha256).digest()
token = (signed + b"." + part(tag)).decode()

connection = socket.create_connection((host, port), timeout=20)
connection.sendall(
    (
        f"GET /rtc?protocol=9&access_token={token} HTTP/1.1\r\nHost: {host}:{port}\r\n"
        "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n"
        f"Sec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\n\r\n"
    ).encode()
)
stream = connection.makefile("rb")
status = stream.readline()
assert b" 101 " in status, status
while stream.readline().strip():
    pass
while True:
    first, size = stream.read(2)
    if size == 126:
        size = struct.unpack(">H", stream.read(2))[0]
    elif size == 127:
        size = struct.unpack(">Q", stream.read(8))[0]
    answer = stream.read(size)
    # The first message with content is the answer. The others are pings.
    if first & 15 in (0, 1, 2):
        break
    assert first & 15 != 8, f"LiveKit closed the call: {answer!r}"
# In Protobuf the length stands before a name, and the next field follows without a gap.
named = re.finditer(rb"\n([\x05-\x7f])(?=(?:stun|turn)s?:)", answer, re.S)
for server in sorted({answer[one.end() : one.end() + one[1][0]] for one in named}):
    print(server.decode())
