"""The source of what our images contain beside our own programs.

Debian's and Alpine's packages are partly under the GPL and the LGPL, and whoever
hands them out has to hand out their source too. sources.lock.json names each package,
its licence, and every file of its source with a checksum.

    sources.py lock                       after another base image: writes the lock and
                                          the lists in deploy/licenses. Needs a network
    sources.py check [<image>=<archive>]  compares the lock with the Dockerfile and with
                                          images that were built. Needs none
    sources.py fetch <folder>             every file of the lock, checked
    sources.py pack <folder> <out.tar>    one archive of them for the release

An archive of an image is what `docker save` or an OCI export wrote. Nothing in an image
is ever run. docs/rust-redesign/releasing-2.md explains the whole.
"""
import concurrent.futures
import hashlib
import io
import json
import os
import pathlib
import re
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
DOCKERFILE = HERE.parent / "Dockerfile"
LOCK = HERE / "sources.lock.json"
LISTS = HERE.parent / "licenses"
IMAGES = ("proxy", "server", "tools")
ARCHES = ("amd64", "arm64")
# GitHub takes no larger file in a release.
LARGEST = 2 * 1024**3
WORKERS = 6

# Where a package says its licence only in prose, or in a word that names none. Read by
# hand in the copyright file or the recipe. A new version keeps its entry.
READ = {
    ("debian", "debian-archive-keyring"): ["GPL-2+", "public-domain"],
    ("debian", "gcc-14"): ["GPL-3+ with GCC-exception-3.1", "LGPL-2.1+"],
    ("debian", "gnutls28"): ["LGPL-2.1+", "GPL-3+"],
    ("debian", "krb5"): ["MIT", "BSD-3-Clause", "CC-BY-SA-3.0"],
    ("debian", "libgcrypt20"): ["LGPL-2.1+", "GPL-2+"],
    ("debian", "libksba"): ["LGPL-3+ or GPL-2+", "GPL-3+"],
    ("debian", "libtasn1-6"): ["LGPL-2.1+", "GPL-3+"],
    ("debian", "libxcrypt"): ["LGPL-2.1+"],
    ("debian", "libxslt"): ["MIT"],
    ("debian", "media-types"): ["public-domain"],
    ("alpine", "aom"): ["BSD-2-Clause", "AOM Patent License 1.0"],
    ("alpine", "libmd"): ["BSD-3-Clause", "BSD-2-Clause", "ISC", "Beerware", "public-domain"],
    ("nginx", "nginx"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-acme"): ["Apache-2.0"],
    ("nginx", "nginx-module-geoip"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-image-filter"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-njs"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-xslt"): ["BSD-2-Clause"],
}
# Packages of nginx.org name no recipe. The version of a module follows that of nginx.
NGINX = "https://nginx.org/download/nginx-{nginx}.tar.gz"
UPSTREAM = {
    "nginx-module-acme": "https://github.com/nginx/nginx-acme/releases/download/v{own}/nginx-acme-{own}.tar.gz",
    "nginx-module-njs": "https://github.com/nginx/njs/archive/refs/tags/{own}.tar.gz",
}
# What belongs to no package, by its path. A program or a library that isn't here stops
# the check. The other files are named so that people find their licence.
OWN = "Aulora itself. aulora-backend-licenses.txt of the release names what is in it"
LOOSE = {
    "proxy": {},
    "server": {
        "aulora": OWN,
        "usr/lib/aulora/libpdfium.so": "PDFium, BSD-3-Clause and others, with the texts in /licenses/pdfium",
    },
    "tools": {
        "aulora": OWN,
        "etc/ssl/certs/ca-certificates.crt": "The certificates of Debian's ca-certificates, MPL-2.0. The source "
        "archive has that package",
        "usr/local/bin/gosu": "gosu, Apache-2.0, from https://github.com/tianon/gosu. It comes with the image "
        "of Postgres, and nothing here uses it",
    },
}


class Refused(Exception):
    """Said without a trace, because it is no fault of this program."""


# What is in an image


def usual(path):
    """Debian has /lib as a link to /usr/lib, and its lists still name both."""
    path = path.strip("/").removeprefix("./")
    return re.sub(r"^(bin|sbin|lib|lib64)/", r"usr/\1/", path)


def wanted(path):
    return (
        path == "var/lib/dpkg/status"
        or path.startswith("var/lib/dpkg/status.d/")
        or (path.startswith("var/lib/dpkg/info/") and path.endswith(".list"))
        or path in ("lib/apk/db/installed", "usr/lib/apk/db/installed")
        or (path.startswith("usr/share/doc/") and path.endswith("/copyright"))
    )


class Tree:
    """The files that an image ends up with: the lists of packages, and which are programs."""

    def __init__(self):
        self.text, self.links, self.programs = {}, {}, set()

    def drop(self, path, itself=True):
        for known in (self.text, self.links, self.programs):
            for one in [p for p in known if p.startswith(path + "/") or (itself and p == path)]:
                known.discard(one) if isinstance(known, set) else known.pop(one)

    def add(self, file):
        """One layer. What it removes is of the layers below, wherever that is written."""
        new = Tree()
        with tarfile.open(fileobj=file, mode="r:*") as tar:
            for member in tar:
                path = member.name.removeprefix("./").strip("/")
                folder, _, name = path.rpartition("/")
                if name == ".wh..wh..opq":
                    self.drop(folder, itself=False)
                elif name.startswith(".wh."):
                    self.drop(f"{folder}/{name[4:]}".strip("/"))
                elif member.issym():
                    self.drop(path)
                    new.links[path] = member.linkname
                elif member.islnk():
                    target = member.linkname.removeprefix("./").strip("/")
                    if target in new.programs or target in self.programs:
                        new.programs.add(path)
                elif member.isfile():
                    self.drop(path)
                    content = tar.extractfile(member)
                    if wanted(path):
                        new.text[path] = content.read().decode(errors="replace")
                    elif content.read(4) == b"\x7fELF":
                        new.programs.add(path)
        self.text |= new.text
        self.links |= new.links
        self.programs |= new.programs


def blob(digest):
    return "blobs/" + digest.replace(":", "/")


def saved(path):
    """An image that `docker save` or an OCI export wrote, and its processor."""
    with tarfile.open(path) as tar:
        read = lambda name: json.load(tar.extractfile(name))
        there = set(tar.getnames())
        if "index.json" in there:
            entry = read("index.json")
            while "layers" not in entry:
                images = [
                    m for m in entry["manifests"]
                    if m.get("platform", {}).get("os") != "unknown" and blob(m["digest"]) in there
                ]
                if len(images) != 1:
                    raise Refused(f"{path} holds {len(images)} images and not one")
                entry = read(blob(images[0]["digest"]))
            config, layers = blob(entry["config"]["digest"]), [blob(l["digest"]) for l in entry["layers"]]
        else:
            listed = read("manifest.json")
            if len(listed) != 1:
                raise Refused(f"{path} holds {len(listed)} images and not one")
            config, layers = listed[0]["Config"], listed[0]["Layers"]
        tree = Tree()
        for layer in layers:
            tree.add(tar.extractfile(layer))
        return tree, read(config)["architecture"]


def paragraphs(text):
    """Of Debian's control files. A line that begins with a space goes on with the last."""
    for block in re.split(r"\n\s*\n", text.strip()):
        found, last = {}, None
        for line in block.split("\n"):
            if line[:1] in (" ", "\t"):
                if last:
                    found[last] += "\n" + line.strip()
            elif ":" in line:
                last, value = line.split(":", 1)
                found[last] = value.strip()
        if found:
            yield found


def by_name(license):
    # Some differ only in this, and the order must not depend on chance.
    return license.lower(), license


def in_words(text):
    """The licences that a copyright file of Debian names, if a program can read it."""
    if not re.match(r"\s*Format(-Specification)?:", text):
        return []
    names = {p["License"].split("\n")[0].strip() for p in paragraphs(text) if "License" in p}
    # Alone these say only that somebody wrote something.
    if names <= {"ad-hoc", "custom", "other", "permissive", "verbatim", ""}:
        return []
    return sorted((name for name in names if name), key=by_name)


def debian(tree):
    if "var/lib/dpkg/status" in tree.text:
        listed = list(paragraphs(tree.text["var/lib/dpkg/status"]))
    else:
        listed = [
            p for path, text in sorted(tree.text.items())
            if path.startswith("var/lib/dpkg/status.d/") and not path.endswith(".md5sums")
            for p in paragraphs(text)
        ]
    for package in listed:
        if "Package" not in package or not package.get("Status", "installed").endswith("installed"):
            continue
        if package.get("Status", "").endswith("not-installed"):
            continue
        name = package["Package"]
        source, _, version = package.get("Source", name).partition(" ")
        version = version.strip("()") or package["Version"]
        folder = f"usr/share/doc/{name}"
        folder = f"usr/share/doc/{tree.links.get(folder, name)}"
        yield {
            "from": "postgresql" if "pgdg" in version else "debian",
            "name": source,
            "version": version,
            "package": name,
            "licences": in_words(tree.text.get(f"{folder}/copyright", "")),
        }


def alpine(tree):
    text = tree.text.get("lib/apk/db/installed") or tree.text.get("usr/lib/apk/db/installed") or ""
    for block in text.strip().split("\n\n"):
        # The letters of files come later and repeat, so the first of each counts.
        fields = {}
        for line in block.split("\n"):
            fields.setdefault(line[:1], line[2:])
        if "P" not in fields:
            continue
        license = fields.get("L", "")
        spdx = re.fullmatch(r"\(*[\w.+-]+\)*( (AND|OR|WITH) \(*[\w.+-]+\)*)*", license)
        known = spdx and not re.search(r"\b(custom|unknown|none|other)\b", license, re.I)
        yield {
            "from": "alpine" if fields.get("c") else "nginx",
            "name": fields.get("o", fields["P"]) if fields.get("c") else fields["P"],
            "version": fields["V"],
            "package": fields["P"],
            "licences": [license] if known else [],
            "commit": fields.get("c"),
        }


def packages(tree):
    found = [*debian(tree), *alpine(tree)]
    if not found:
        raise Refused("it has no list of its packages")
    for one in found:
        one["licences"] = READ.get((one["from"], one["name"]), one["licences"])
    return found


def loose(tree):
    """Programs and libraries that no package brought."""
    owned = set()
    for path, text in tree.text.items():
        if path.endswith(".list"):
            owned |= {usual(line) for line in text.split("\n")}
        elif path.endswith(".md5sums"):
            owned |= {usual(line.partition("  ")[2]) for line in text.split("\n")}
        elif path.endswith("apk/db/installed"):
            folder = ""
            for line in text.split("\n"):
                if line.startswith("F:"):
                    folder = line[2:]
                elif line.startswith("R:"):
                    owned.add(usual(f"{folder}/{line[2:]}"))
    return sorted(path for path in tree.programs if usual(path) not in owned)


# The lock


def key(one):
    return one["from"], one["name"], one["version"]


def bases(dockerfile):
    """What each of our images is made from."""
    found = {}
    for ref, name in re.findall(r"^FROM (\S+) AS (\w+)$", dockerfile, re.M):
        if name in IMAGES:
            if not re.search(r"@sha256:[0-9a-f]{64}$", ref):
                raise Refused(f"{name} is made from {ref}, which can change")
            found[name] = ref
    if set(found) != set(IMAGES):
        raise Refused(f"the Dockerfile has no {', '.join(sorted(set(IMAGES) - set(found)))}")
    return found


def files(source):
    """(name, size, digest, addresses) of everything that belongs to a source."""
    for part in source["parts"]:
        for name, (size, digest) in part["files"].items():
            yield name, size, digest, [at + urllib.parse.quote(name) for at in part["at"]]


def size(lock):
    return sum(size for source in lock["sources"] for _, size, _, _ in files(source))


def faults(lock, dockerfile):
    """What is wrong with the lock itself."""
    found = []
    if lock["bases"] != bases(dockerfile):
        found.append("the Dockerfile has other base images than the lock. Run sources.py lock")
    for source in lock["sources"]:
        name = " ".join(key(source))
        if not source["licences"]:
            found.append(f"{name}: nobody knows its licence. Read it, and add it to READ in sources.py")
        listed = list(files(source))
        if not listed:
            found.append(f"{name}: it has no source")
        for file, _, digest, at in listed:
            if not re.fullmatch(r"sha256:[0-9a-f]{64}|sha512:[0-9a-f]{128}", digest) or not at:
                found.append(f"{name}: {file} has no checksum or no address")
    if size(lock) > LARGEST * 0.95:
        found.append("the sources are too large for one file of a release")
    return found


def compare(image, tree, lock):
    """What an image has that the lock doesn't know."""
    known = {key(source): source for source in lock["sources"]}
    found = []
    for one in packages(tree):
        source = known.get(key(one))
        name = f"{image}: {one['package']} {one['version']}"
        if not source:
            found.append(f"{name} has no source in the lock. Run sources.py lock")
        elif one["package"] not in source["packages"].get(image, []):
            found.append(f"{name} isn't in the list of this image. Run sources.py lock")
        elif not one["licences"]:
            found.append(f"{name}: nobody knows its licence")
    found += [
        f"{image}: /{path} belongs to no package. Say in LOOSE what it is and under which licence"
        for path in loose(tree) if path not in LOOSE[image]
    ]
    return found


def listing(image, lock):
    """/licenses/packages.txt of an image."""
    rows = []
    for source in lock["sources"]:
        for package in source["packages"].get(image, []):
            rows.append((package, source))
    rows.sort(key=lambda row: (row[0], key(row[1])))
    where = {
        "alpine": "/licenses/common has the texts of the GPL, the LGPL and others. The texts of single "
        "packages are\nin the archive with the sources.",
        "debian": "/usr/share/doc/<package>/copyright has the licence of each in full, and\n"
        "/usr/share/common-licenses the texts that many share.",
    }["alpine" if any(s["from"] == "alpine" for _, s in rows) else "debian"]
    out = [
        f"What the image aulora-{image} contains beside Aulora",
        "",
        "Aulora itself is under the PolyForm Noncommercial License 1.0.0 or a commercial one. The packages",
        "below come unchanged from Debian, Alpine, PostgreSQL and nginx. Each is under its own licence and",
        "not under Aulora's, and nothing in Aulora's licence limits what those allow you.",
        "",
        where,
        "/licenses has the texts of fonts and libraries that belong to no package.",
        "",
        "Their source, with the scripts that build them, is a file of the same release that this image",
        "belongs to: aulora-sources-<version>.tar at https://github.com/chark1es/Aulora/releases",
        "The label org.opencontainers.image.version of the image says which version it is.",
        "",
    ]
    for package, source in rows:
        out.append(f"{package} {source['version']}")
        if source["name"] != package:
            out.append(f"    from the source {source['name']}")
        out.append(f"    {'; '.join(source['licences'])}")
    if LOOSE[image]:
        out += ["", "What belongs to no package:", ""]
        for path, what in LOOSE[image].items():
            out += [f"/{path}", f"    {what}"]
    return "\n".join(out) + "\n"


def write(lock):
    lines = json.dumps(lock, indent=1, ensure_ascii=False)
    # One line for each file, so that a person can read a change.
    lines = re.sub(r'": \[\n\s+(\d+),\n\s+("[^"]+")\n\s+\]', r'": [\1, \2]', lines)
    LOCK.write_text(lines + "\n")
    LISTS.mkdir(exist_ok=True)
    for image in IMAGES:
        (LISTS / f"{image}.txt").write_text(listing(image, lock))


def check(archives):
    lock = json.loads(LOCK.read_text())
    found = faults(lock, DOCKERFILE.read_text())
    for image in IMAGES:
        path = LISTS / f"{image}.txt"
        if not path.is_file() or path.read_text() != listing(image, lock):
            found.append(f"deploy/licenses/{image}.txt doesn't say what the lock says. Run sources.py lock")
    for argument in archives:
        image, _, path = argument.partition("=")
        if image not in IMAGES or not path:
            raise Refused(f"{argument!r} isn't <image>=<archive>")
        tree, arch = saved(path)
        wrong = compare(image, tree, lock)
        print(f"{image} for {arch}: {len(packages(tree))} packages, {len(wrong)} unknown")
        found += wrong
    if found:
        raise Refused("an image could go out without its licences or sources:\n- " + "\n- ".join(found))
    print(f"{len(lock['sources'])} sources with {size(lock) / 1e6:.0f} MB")


# The network


class SameHost(urllib.request.HTTPRedirectHandler):
    """The storage behind a registry refuses the registry's token."""

    def redirect_request(self, *args):
        new = super().redirect_request(*args)
        if new is not None:
            new.headers.pop("Authorization", None)
        return new


OPENER = urllib.request.build_opener(SameHost)


def ask(url, headers=None, method="GET"):
    """Tries again, because each of these servers is busy at times."""
    for wait in (2, 8, 20, None):
        try:
            request = urllib.request.Request(url, headers=headers or {}, method=method)
            return OPENER.open(request, timeout=90)
        except (OSError, urllib.error.URLError) as fault:
            gone = isinstance(fault, urllib.error.HTTPError) and fault.code in (401, 403, 404, 410)
            if gone or wait is None:
                raise
            time.sleep(wait)


def get(url, headers=None):
    with ask(url, headers) as answer:
        return answer.read()


def pull(ref, arch):
    """The files of a public image, checked against the digest in the Dockerfile."""
    name, digest = ref.split("@")
    name = name.rsplit(":", 1)[0]
    host, _, repo = name.partition("/")
    headers = {"Accept": ", ".join((
        "application/vnd.oci.image.index.v1+json",
        "application/vnd.oci.image.manifest.v1+json",
        "application/vnd.docker.distribution.manifest.list.v2+json",
        "application/vnd.docker.distribution.manifest.v2+json",
    ))}
    if "." not in host:
        repo = name if "/" in name else f"library/{name}"
        host = "registry-1.docker.io"
        token = json.loads(get(
            f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:{repo}:pull"
        ))
        headers["Authorization"] = f"Bearer {token['token']}"
    base = f"https://{host}/v2/{repo}"

    def manifest(digest):
        content = get(f"{base}/manifests/{digest}", headers)
        if f"sha256:{hashlib.sha256(content).hexdigest()}" != digest:
            raise Refused(f"{ref}: the registry answered with something else")
        return json.loads(content)

    entry = manifest(digest)
    if "manifests" in entry:
        platform = {"architecture": arch, "os": "linux"}
        one = [m for m in entry["manifests"] if platform.items() <= m["platform"].items()]
        entry = manifest(one[0]["digest"])
    tree = Tree()
    for layer in entry["layers"]:
        with tempfile.TemporaryFile() as file:
            store([f"{base}/blobs/{layer['digest']}"], layer["digest"], file, headers)
            file.seek(0)
            tree.add(file)
    return tree


def store(urls, digest, file, headers=None):
    """Writes the first answer that has the digest."""
    kind, _, want = digest.partition(":")
    said = []
    for url in urls:
        # A connection can end early without a word.
        for _ in range(3):
            try:
                file.seek(0)
                file.truncate()
                sum = hashlib.new(kind)
                with ask(url, headers) as answer:
                    while piece := answer.read(1 << 20):
                        sum.update(piece)
                        file.write(piece)
                if sum.hexdigest() == want:
                    return
                said.append(f"{url} is another file")
            except (OSError, urllib.error.URLError) as fault:
                said.append(f"{url}: {fault}")
                if isinstance(fault, urllib.error.HTTPError):
                    break
    raise Refused("; ".join(dict.fromkeys(said)))


def described(dsc):
    """The files of a Debian source, as the one who uploaded it signed them."""
    listed = re.search(r"^Checksums-Sha256:((?:\n [0-9a-f]{64} \d+ \S+)+)", dsc.decode(), re.M)
    if not listed:
        raise Refused("its description has no checksums")
    rows = (line.split() for line in listed[1].strip().split("\n"))
    return {name: [int(size), f"sha256:{digest}"] for digest, size, name in rows}


def with_dsc(name, dsc):
    return {name: [len(dsc), f"sha256:{hashlib.sha256(dsc).hexdigest()}"], **described(dsc)}


def pool(name):
    return f"pool/main/{name[:4] if name.startswith('lib') else name[0]}/{name}/"


def from_debian(source):
    name, version = source["name"], source["version"]
    path = urllib.parse.quote(f"{name}/{version}", safe="/:~+")
    listed = json.loads(get(f"https://snapshot.debian.org/mr/package/{path}/srcfiles?fileinfo=1"))
    plain = version.partition(":")[2] or version
    wanted = f"{name}_{plain}.dsc"
    for sha1, places in listed["fileinfo"].items():
        for place in places:
            if place["name"] != wanted or place["archive_name"] not in ("debian", "debian-security"):
                continue
            archive, at = place["archive_name"], place["path"].strip("/") + "/"
            old = f"https://snapshot.debian.org/archive/{archive}/{place['first_seen']}/{at}"
            dsc = get(old + urllib.parse.quote(wanted))
            if hashlib.sha1(dsc).hexdigest() != sha1:
                raise Refused(f"{wanted} isn't the file that the archive names")
            now = {
                "debian": "https://deb.debian.org/debian/",
                "debian-security": "https://security.debian.org/debian-security/",
            }[archive]
            return [{"at": [now + at, old], "files": with_dsc(wanted, dsc)}]
    raise Refused("the archive of Debian doesn't have it")


def from_postgresql(source):
    at = [
        f"https://{host}.postgresql.org/pub/repos/apt/{pool(source['name'])}"
        for host in ("apt-archive", "apt")
    ]
    wanted = f"{source['name']}_{source['version']}.dsc"
    return [{"at": at, "files": with_dsc(wanted, get(at[0] + urllib.parse.quote(wanted)))}]


def from_alpine(source):
    name, commit = source["name"], source["commit"]
    api = "https://gitlab.alpinelinux.org/api/v4/projects/alpine%2Faports/repository/tree"
    for part in ("main", "community"):
        try:
            tree, page = [], 1
            while page:
                url = f"{api}?path={part}/{name}&ref={commit}&recursive=true&per_page=100&page={page}"
                with ask(url) as answer:
                    tree += json.load(answer)
                    page = answer.headers.get("x-next-page")
            break
        except urllib.error.HTTPError as fault:
            if fault.code != 404:
                raise
    else:
        raise Refused(f"aports has no recipe for it at {commit}")
    own = f"{part}/{name}/"
    at = [
        f"https://gitlab.alpinelinux.org/alpine/aports/-/raw/{commit}/{own}",
        f"https://raw.githubusercontent.com/alpinelinux/aports/{commit}/{own}",
    ]
    recipe = {}
    for entry in tree:
        if entry["type"] == "blob":
            path = entry["path"].removeprefix(own)
            content = get(at[1] + urllib.parse.quote(path))
            # The name that Git has for this content, so the mirror can't differ.
            named = hashlib.sha1(b"blob %d\0" % len(content) + content).hexdigest()
            if named != entry["id"]:
                raise Refused(f"{path} differs between Alpine and its mirror")
            recipe[path] = content
    sums = re.search(rb'^sha512sums="([^"]*)"', recipe["APKBUILD"], re.M)
    outside = {}
    for line in (sums[1].decode().strip().split("\n") if sums else []):
        digest, _, file = line.strip().partition("  ")
        if file in recipe:
            if hashlib.sha512(recipe[file]).hexdigest() != digest:
                raise Refused(f"{file} isn't what the recipe expects")
        elif file:
            outside[file] = digest
    release = "v3.23"
    archives = [f"https://distfiles.alpinelinux.org/distfiles/{at}/" for at in (release, "edge")]
    parts = [{"at": at, "files": {
        path: [len(content), f"sha256:{hashlib.sha256(content).hexdigest()}"]
        for path, content in sorted(recipe.items())
    }}]
    if outside:
        found = {}
        for file, digest in sorted(outside.items()):
            with ask(archives[0] + urllib.parse.quote(file), method="HEAD") as answer:
                found[file] = [int(answer.headers["content-length"]), f"sha512:{digest}"]
        parts.append({"at": archives, "files": found})
    return parts


def from_nginx(source):
    version = source["version"].rpartition("-r")[0]
    nginx = ".".join(version.split(".")[:3])
    own = version.removeprefix(nginx + ".")
    urls = [NGINX.format(nginx=nginx)]
    if source["name"] in UPSTREAM:
        urls.append(UPSTREAM[source["name"]].format(own=own))
    parts = []
    for url in urls:
        content = get(url)
        folder, _, file = url.rpartition("/")
        digest = f"sha256:{hashlib.sha256(content).hexdigest()}"
        parts.append({"at": [folder + "/"], "files": {file: [len(content), digest]}})
    return parts


FROM = {
    "alpine": from_alpine,
    "debian": from_debian,
    "nginx": from_nginx,
    "postgresql": from_postgresql,
}


def renew():
    made = bases(DOCKERFILE.read_text())
    before = json.loads(LOCK.read_text())["sources"] if LOCK.is_file() else []
    before = {key(source): source["parts"] for source in before}
    both = [(image, arch) for image in IMAGES for arch in ARCHES]
    with concurrent.futures.ThreadPoolExecutor(WORKERS) as threads:
        trees = list(threads.map(lambda one: pull(made[one[0]], one[1]), both))
        found, wrong = {}, []
        for (image, _), tree in zip(both, trees):
            wrong += [f"{image}: /{path} belongs to no package" for path in loose(tree) if path not in LOOSE[image]]
            for one in packages(tree):
                source = found.setdefault(key(one), {**one, "packages": {}})
                names = source["packages"].setdefault(image, [])
                if one["package"] not in names:
                    names.append(one["package"])
                source["licences"] = sorted({*source["licences"], *one["licences"]}, key=by_name)

        def resolve(source):
            if key(source) in before:
                return before[key(source)]
            try:
                return FROM[source["from"]](source)
            except (Refused, OSError, urllib.error.URLError) as fault:
                wrong.append(f"{' '.join(key(source))}: {fault}")

        sources = [found[one] for one in sorted(found)]
        parts = list(threads.map(resolve, sources))
    if wrong:
        raise Refused("the lock stays as it is:\n- " + "\n- ".join(sorted(set(wrong))))
    listed = []
    for source, own in zip(sources, parts):
        entry = {name: source[name] for name in ("from", "name", "version", "licences")}
        if source.get("commit"):
            entry["commit"] = source["commit"]
        entry["packages"] = {image: sorted(names) for image, names in sorted(source["packages"].items())}
        listed.append({**entry, "parts": own})
    lock = {"format": 1, "bases": made, "sources": listed}
    write(lock)
    check([])


# The archive


def stored(folder, digest):
    return pathlib.Path(folder) / digest.replace(":", "-")


def matches(path, size, digest):
    if not path.is_file() or path.stat().st_size != size:
        return False
    kind, _, want = digest.partition(":")
    with open(path, "rb") as file:
        return hashlib.file_digest(file, kind).hexdigest() == want


def fetch(folder, lock):
    folder = pathlib.Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    every = {digest: (size, urls, f"{source['name']} {source['version']}: {name}")
             for source in lock["sources"] for name, size, digest, urls in files(source)}

    def one(item):
        digest, (size, urls, name) = item
        path = stored(folder, digest)
        if matches(path, size, digest):
            return None
        try:
            with open(path.with_suffix(".part"), "w+b") as file:
                store(urls, digest, file)
            path.with_suffix(".part").replace(path)
        except Refused as fault:
            return f"{name}: {fault}"

    with concurrent.futures.ThreadPoolExecutor(WORKERS) as threads:
        missing = [fault for fault in threads.map(one, every.items()) if fault]
    if missing:
        raise Refused("nothing goes out, because sources are missing:\n- " + "\n- ".join(missing))
    print(f"{len(every)} files of {len(lock['sources'])} sources")


ABOUT = """The source of what the images of Aulora {version} contain beside Aulora

This belongs to aulora-server, aulora-tools and aulora-proxy {version}. It has the source of every package
of Debian, Alpine, PostgreSQL and nginx in them, unchanged, as those projects publish it.

<where it is from>/<source>_<version>/ has the files of one source. For Debian and PostgreSQL these are a
description (.dsc), the original archive and the changes. `dpkg-source -x <name>.dsc` unpacks them, and
`dpkg-buildpackage` builds the package. For Alpine it is the recipe (APKBUILD), its patches and the
original archive, and `abuild` builds the package.

MANIFEST.json says which packages of which image were made from each, under which licence, and where every
file came from. `sha256sum --check SHA256SUMS` checks them.
"""


def pack(folder, out, lock, version):
    top = f"aulora-sources-{version}"
    sums = []
    with tarfile.open(out, "w", format=tarfile.PAX_FORMAT) as tar:
        def put(name, size, file):
            # Nothing of this machine or this day, so that a second run writes the same.
            info = tarfile.TarInfo(f"{top}/{name}")
            info.size, info.mode = size, 0o644
            tar.addfile(info, file)

        def text(name, content):
            content = content.encode()
            put(name, len(content), io.BytesIO(content))

        text("README.txt", ABOUT.format(version=version))
        text("MANIFEST.json", json.dumps({"version": version, **lock}, indent=1, ensure_ascii=False) + "\n")
        for source in lock["sources"]:
            where = f"{source['from']}/{source['name']}_{source['version'].replace(':', '%3a')}"
            for name, size, digest, _ in files(source):
                path = stored(folder, digest)
                if not matches(path, size, digest):
                    raise Refused(f"{source['name']} {source['version']}: {name} is missing or damaged")
                with open(path, "rb") as file:
                    sum = hashlib.file_digest(file, "sha256").hexdigest()
                    file.seek(0)
                    put(f"{where}/{name}", size, file)
                sums.append(f"{sum}  {where}/{name}\n")
        text("SHA256SUMS", "".join(sorted(sums, key=lambda line: line[66:])))
    if os.path.getsize(out) >= LARGEST:
        raise Refused("the archive is too large for a release on GitHub")
    verify(out, lock, version)
    print(f"{out}: {os.path.getsize(out) / 1e6:.0f} MB")


def verify(path, lock, version):
    """That an archive has every source of the lock and nothing else."""
    top = f"aulora-sources-{version}"
    left = {}
    for source in lock["sources"]:
        where = f"{top}/{source['from']}/{source['name']}_{source['version'].replace(':', '%3a')}"
        for name, _, digest, _ in files(source):
            left[f"{where}/{name}"] = digest
    own = {f"{top}/{name}" for name in ("README.txt", "MANIFEST.json", "SHA256SUMS")}
    with tarfile.open(path) as tar:
        for member in tar:
            content = tar.extractfile(member)
            if member.name == f"{top}/MANIFEST.json":
                if json.load(content) != {"version": version, **lock}:
                    raise Refused("the manifest in the sources isn't that of these images")
            if member.name in own:
                own.remove(member.name)
                continue
            digest = left.pop(member.name, None)
            if not digest:
                raise Refused(f"{member.name} doesn't belong into the sources")
            kind, _, want = digest.partition(":")
            sum = hashlib.new(kind)
            while piece := content.read(1 << 20):
                sum.update(piece)
            if sum.hexdigest() != want:
                raise Refused(f"{member.name} is damaged")
    if left or own:
        raise Refused(f"the sources lack {', '.join(sorted([*left, *own])[:20])}")


def main(args):
    match args:
        case ["lock"]:
            renew()
        case ["check", *archives]:
            check(archives)
        case ["fetch", folder]:
            fetch(folder, json.loads(LOCK.read_text()))
        case ["pack", folder, out]:
            pack(folder, out, json.loads(LOCK.read_text()), os.environ["VERSION"])
        case _:
            raise Refused(__doc__)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Refused as reason:
        print(f"::error::{str(reason).replace(chr(10), '%0A')}" if "GITHUB_ACTIONS" in os.environ
              else f"error: {reason}", file=sys.stderr)
        sys.exit(1)
