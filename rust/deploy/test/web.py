"""Compares what the proxy sends with what the web client's bundler wants sent.

    web.py <address> <the bundler's output> [<that of the version before>]

The bundler writes headers.json next to the files. Every file has to come with exactly
those headers, each once. More headers are fine, and a second policy isn't."""
import http.client
import json
import pathlib
import sys
import urllib.parse

address = urllib.parse.urlsplit(sys.argv[1])
folder = pathlib.Path(sys.argv[2])
wanted = json.loads((folder / "headers.json").read_text())
PAGES = {"index.html": "/", "guest.html": "/call/guest"}
AGAIN = {"If-Modified-Since": "Fri, 31 Dec 2100 00:00:00 GMT"}


def get(path, headers=()):
    connection = http.client.HTTPConnection(address.hostname, address.port, timeout=20)
    connection.request("GET", path, headers=dict(headers))
    answer = connection.getresponse()
    body = answer.read()
    found = {}
    for name, value in answer.getheaders():
        found.setdefault(name.lower(), []).append(value)
    connection.close()
    return answer.status, found, body


def group(name):
    return "assets/" if name.startswith("assets/") else name


def compare(path, name):
    status, found, body = get(path)
    assert status == 200, f"{path}: {status}"
    assert body == (folder / name).read_bytes(), f"{path} isn't {name}"
    for header, value in wanted[group(name)].items():
        if name == "guest.html" and header == "permissions-policy":
            # Guests share no screen, and the proxy says so already.
            value = value.replace("display-capture=(self)", "display-capture=()")
        assert found.get(header) == [value], f"{path}: {header} is {found.get(header)} and not {value!r}"
    if not name.startswith("assets/"):
        # Whatever a browser still has, it gets the file of now.
        again = get(path, AGAIN)[0]
        assert "etag" not in found and again == 200, f"{path}: a browser would keep an old one"


names = [
    file.relative_to(folder).as_posix() for file in sorted(folder.rglob("*"))
    if file.is_file() and file.name != "headers.json"
]
assert set(map(group, names)) == set(wanted), "headers.json and the files don't fit together"
for name in names:
    compare(PAGES.get(name, f"/{name}"), name)
# Addresses inside the client.
for path in ("/chat", "/settings?tab=devices"):
    compare(path, "index.html")

gone = ["/assets/part-gone.0123456789abcdef.wasm"]
if len(sys.argv) > 3:
    before = pathlib.Path(sys.argv[3])
    old = [f"/{file.relative_to(before).as_posix()}" for file in (before / "assets").iterdir()]
    gone += [path for path in old if not (folder / path[1:]).exists()]
    assert len(gone) > 1, "both versions have the same files, so this proves nothing"
for path in gone:
    # A tab of before asks for these. It must hear so, and not find the page instead of a
    # program. A browser that remembered this would miss the file for a year.
    status, found, body = get(path)
    assert status == 404 and b"Aulora" not in body, f"{path}: {status}"
    assert found.get("cache-control") == ["no-store"], f"{path}: {found.get('cache-control')}"
print(f"{len(names)} files are sent as the client wants, and {len(gone)} that are gone say so")
