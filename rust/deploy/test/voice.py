"""Knocks at the transcriber through the proxy, with a ticket that is none. Only
the transcriber itself answers that with the close code 4401."""
import base64
import json
import os
import socket
import ssl
import sys

host, port, authority = sys.argv[1], int(sys.argv[2]), sys.argv[3]
context = ssl.create_default_context(cafile=authority)
plain = socket.create_connection(("127.0.0.1", port), timeout=20)
connection = context.wrap_socket(plain, server_hostname=host)
key = base64.b64encode(os.urandom(16)).decode()
connection.sendall(
    (
        f"GET /transcribe/ws HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: Upgrade\r\n"
        f"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
    ).encode()
)
stream = connection.makefile("rb")
status = stream.readline()
assert b" 101 " in status, status
while stream.readline().strip():
    pass
hello = json.dumps({"type": "auth", "token": "synthetic.ticket"}).encode()
mask = os.urandom(4)
masked = bytes(byte ^ mask[at % 4] for at, byte in enumerate(hello))
# A whole text frame. Clients have to mask theirs.
connection.sendall(bytes([0x81, 0x80 | len(hello)]) + mask + masked)
kind, length = stream.read(2)
body = stream.read(length)
assert kind == 0x88, (kind, body)
code = int.from_bytes(body[:2], "big")
assert code == 4401, (code, body[2:])
print("the transcriber answers, and wants a real ticket")
