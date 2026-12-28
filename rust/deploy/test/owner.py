"""Claims a new server with its setup token and prints the session's token."""
import json
import sys
import urllib.request

site, token = sys.argv[1:]
claim = {
    "token": token,
    "workspace": "Test team",
    "email": "owner@example.com",
    "name": "Owner",
    "password": "a long synthetic password 7391",
    "device": {"name": "CI", "platform": "linux"},
}
request = urllib.request.Request(
    f"{site}/v2/setup/claim",
    json.dumps(claim).encode(),
    {"content-type": "application/json"},
)
with urllib.request.urlopen(request, timeout=30) as answer:
    session = json.load(answer)
print(session["token"])
