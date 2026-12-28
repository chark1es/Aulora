"""A 1.x client in short: the messages that release 1.9.1 sends, as recorded in
crates/legacy/fixtures, over TLS and through the proxy. It asks for the public
settings, tries to write, and waits until the workspace has another name."""
import base64
import json
import os
import socket
import ssl
import struct
import sys

host, port, authority, name = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
context = ssl.create_default_context(cafile=authority)
plain = socket.create_connection(("127.0.0.1", port), timeout=60)
connection = context.wrap_socket(plain, server_hostname=host)
key = base64.b64encode(os.urandom(16)).decode()
connection.sendall(
    (
        f"GET /api/1.48.0/sync HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: Upgrade\r\n"
        f"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\n\r\n"
    ).encode()
)
stream = connection.makefile("rb")
status = stream.readline()
assert b" 101 " in status, status
while stream.readline().strip():
    pass


def send(message):
    data = json.dumps(message).encode()
    mask = os.urandom(4)
    size = bytes([0x80 | len(data)]) if len(data) < 126 else b"\xfe" + struct.pack(">H", len(data))
    masked = bytes(byte ^ mask[i % 4] for i, byte in enumerate(data))
    connection.sendall(b"\x81" + size + mask + masked)


def receive(kind):
    """The next message of this kind. The others are pings."""
    while True:
        first, size = stream.read(2)
        if size == 126:
            size = struct.unpack(">H", stream.read(2))[0]
        elif size == 127:
            size = struct.unpack(">Q", stream.read(8))[0]
        data = stream.read(size)
        assert first != 0x88, f"the server closed the socket: {data!r}"
        if first == 0x81:
            message = json.loads(data)
            if message["type"] == kind:
                return message


send(
    {
        "type": "Connect",
        "sessionId": "00000000-0000-4000-8000-000000000000",
        "connectionCount": 0,
        "lastCloseReason": "InitialConnect",
        "clientTs": 0,
    }
)
query = {"type": "Add", "queryId": 0, "udfPath": "server:publicConfig", "args": [{}]}
send({"type": "ModifyQuerySet", "baseVersion": 0, "newVersion": 1, "modifications": [query]})
config = receive("Transition")["modifications"][0]["value"]
assert config["clientVersion"]["minClientVersion"] == "2.0.0", config
assert config["convexUrl"] == f"https://{host}:{port}", config["convexUrl"]
send({"type": "Mutation", "requestId": 1, "udfPath": "messages:send", "args": [{}]})
answer = receive("MutationResponse")
assert answer["success"] is False and "Aulora 2.0" in json.dumps(answer), answer
print("refused", flush=True)
while config["name"] != name:
    config = receive("Transition")["modifications"][0]["value"]
print("renamed", flush=True)
