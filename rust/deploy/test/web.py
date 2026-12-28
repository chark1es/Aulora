"""Compares what the proxy sends with what the web client's bundler wants sent.

    web.py <address> <the client of now> [<the one before> ...]

The bundler writes headers.json next to the files, and an image has it one folder up.
Every file has to come with exactly those headers, each once. More headers are fine, and a
second policy isn't. Files of the versions before have to be there still."""
import http.client
import json
import pathlib
import sys
import urllib.parse

address = urllib.parse.urlsplit(sys.argv[1])
folder, *before = map(pathlib.Path, sys.argv[2:])
lists = [place / "headers.json" for place in (folder, folder.parent)]
wanted = json.loads(next(file for file in lists if file.is_file()).read_text())
PAGES = {"index.html": "/", "guest.html": "/call/guest"}
AGAIN = {"If-Modified-Since": "Fri, 31 Dec 2100 00:00:00 GMT"}
TYPES = {
    ".wasm": "application/wasm", ".js": "text/javascript", ".css": "text/css", ".ttf": "font/ttf",
    ".svg": "image/svg+xml", ".png": "image/png",
}
# What a browser says that it can unpack, and which copy it then gets. The proxy may only
# send what was asked for, so the last ones get the file as it is.
PACKED = [
    ("gzip, deflate, br, zstd", "br", ".br"), ("br", "br", ".br"), ("gzip, deflate", "gzip", ".gz"),
    ("zstd", None, ""), ("vbr", None, ""),
]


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


def files(place):
    """Without the packed copies, which have no addresses."""
    return [
        file.relative_to(place).as_posix() for file in sorted(place.rglob("*"))
        if file.is_file() and file.name != "headers.json" and file.suffix not in (".br", ".gz")
    ]


def sent(path, file, headers, asked=()):
    """One answer, which has to be this file with these headers."""
    status, found, body = get(path, asked)
    assert status == 200, f"{path}: {status}"
    assert body == file.read_bytes(), f"{path} isn't {file}"
    for header, value in headers.items():
        assert found.get(header) == [value], f"{path}: {header} is {found.get(header)} and not {value!r}"
    return found


def compare(path, name):
    headers = dict(wanted[group(name)])
    if name == "guest.html":
        # Guests share no screen, and the proxy says so already.
        policy = headers["permissions-policy"]
        headers["permissions-policy"] = policy.replace("display-capture=(self)", "display-capture=()")
    found = sent(path, folder / name, headers)
    # Whatever a browser still has, it gets the file of now.
    again = get(path, AGAIN)[0]
    assert "etag" not in found and again == 200, f"{path}: a browser would keep an old one"


def asset(place, name):
    """Of any version. Returns how many packed copies it has."""
    file = place / name
    headers = {
        **wanted["assets/"], "content-type": TYPES[file.suffix],
        # Anything between here and the browser keeps one copy for each kind of browser.
        "vary": "Accept-Encoding",
    }
    copies = 0
    assert "content-encoding" not in sent(f"/{name}", file, headers), f"{name} is packed for nobody"
    for asked, encoding, ending in PACKED:
        copy = place / f"{name}{ending}"
        there = bool(ending) and copy.is_file()
        found = sent(f"/{name}", copy if there else file, headers, {"Accept-Encoding": asked})
        # A copy that isn't there: a bundle of the test, and then the file comes as it is.
        said = found.get("content-encoding")
        assert said == ([encoding] if there else None), f"{name} for {asked}: {said}"
        copies += there
    return copies


names = files(folder)
assert set(map(group, names)) == set(wanted), "headers.json and the files don't fit together"
assets = [name for name in names if name.startswith("assets/")]
for name in names:
    if name not in assets:
        compare(PAGES.get(name, f"/{name}"), name)
# Addresses inside the client.
for path in ("/chat", "/settings?tab=devices"):
    compare(path, "index.html")
copies = [asset(folder, name) for name in assets]
if folder.parent / "headers.json" in lists and not (folder / "headers.json").is_file():
    # The client of an image. The bundles of the test have no copies.
    assert set(copies) == {3}, "a file has no copy in Brotli or none in gzip"

old = 0
for place in before:
    # A tab of before asks for these, and has nobody else to ask.
    left = [name for name in files(place) if name.startswith("assets/") and name not in assets]
    assert left, f"{place} has the same files, so this proves nothing"
    for name in left:
        asset(place, name)
    old += len(left)

for path in ("/assets/part-gone.0123456789abcdef.wasm", f"/{assets[0]}.br", f"/{assets[0]}.gz", "/assets/"):
    # A tab must hear that a file is gone, and not find the page instead of a program. A
    # browser that remembered this would miss the file for a year.
    status, found, body = get(path)
    assert status == 404 and b"Aulora" not in body, f"{path}: {status}"
    assert found.get("cache-control") == ["no-store"], f"{path}: {found.get('cache-control')}"
print(f"{len(names)} files are sent as the client wants, {old} of versions before are there, and what is gone says so")
