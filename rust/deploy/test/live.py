"""Opens the live socket through the proxy and waits for the server's welcome."""
import base64
import json
import os
import socket
import sys

host, port, token = sys.argv[1], int(sys.argv[2]), sys.argv[3]
connection = socket.create_connection((host, port), timeout=20)
key = base64.b64encode(os.urandom(16)).decode()
connection.sendall(
    (
        f"GET /v2/sync HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: Upgrade\r\n"
        f"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n"
        f"Authorization: Bearer {token}\r\n\r\n"
    ).encode()
)
stream = connection.makefile("rb")
status = stream.readline()
assert b" 101 " in status, status
while stream.readline().strip():
    pass
head = stream.read(2)
length = head[1] & 0x7F
if length == 126:
    length = int.from_bytes(stream.read(2), "big")
welcome = json.loads(stream.read(length))
assert welcome.get("epoch") or "elcome" in json.dumps(welcome), welcome
print("the live socket works")
