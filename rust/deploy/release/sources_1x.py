"""The source of what the images of Aulora 1.x contain beside Aulora. PREPARED ONLY: no
workflow runs this, and it publishes nothing and changes no image and no release.

    sources_1x.py lock <version> [<commit>]   writes sources-<version>.lock.json from the images
                                              on ghcr.io, or from those of a commit that has no
                                              version yet. Needs a network
    sources_1x.py check <version>             whether the lock has a gap. Needs none
    sources_1x.py fetch <version> <folder>    every file of the lock, checked
    sources_1x.py pack <version> <folder> <out.tar>

It reads the images and starts none. sources.py does the work, and
docs/rust-redesign/releasing-2.md explains it.
"""
import base64
import concurrent.futures
import hashlib
import io
import json
import pathlib
import re
import sys
import tomllib
import urllib.error
import urllib.parse
import zipfile

import sources
from sources import Refused

HERE = pathlib.Path(__file__).resolve().parent
IMAGES = ("backup", "bot-runner", "push-relay", "setup", "smtp-gateway", "transcriber", "web")
REGISTRY = "ghcr.io/chark1es/aulora-"
MC, BUN = "usr/local/bin/mc", "usr/local/bin/bun"

# As READ in sources.py. These come from Debian 12, from Alpine and from nginx.org.
READ = {
    ("alpine", "aom"): ["BSD-2-Clause", "AOM Patent License 1.0"],
    ("alpine", "libmd"): ["BSD-3-Clause", "BSD-2-Clause", "ISC", "Beerware", "public-domain"],
    ("debian", "base-files"): ["GPL-2+"],
    ("debian", "gcc-12"): ["GPL-3+ with GCC-exception-3.1", "LGPL-2.1+"],
    ("debian", "glibc"): ["LGPL-2.1+", "GPL-2"],
    ("debian", "gnutls28"): ["LGPL-2.1+", "GPL-3+"],
    ("debian", "libgcrypt20"): ["LGPL-2.1+", "GPL-2+"],
    ("debian", "libselinux"): ["public-domain", "LGPL-2.1+", "GPL-2"],
    ("debian", "libsemanage"): ["LGPL-2.1+", "GPL-2"],
    ("debian", "libtasn1-6"): ["LGPL-2.1+", "GPL-3+"],
    ("debian", "python3-defaults"): ["PSF-2.0"],
    ("debian", "python3-stdlib-extensions"): ["PSF-2.0"],
    ("debian", "python3.11"): ["PSF-2.0"],
    ("debian", "rtmpdump"): ["GPL-2+", "LGPL-2.1+"],
    ("debian", "setuptools"): ["MIT", "Apache-2.0"],
    ("nginx", "nginx-module-acme"): ["Apache-2.0"],
    ("nginx", "nginx-module-geoip"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-image-filter"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-njs"): ["BSD-2-Clause"],
    ("nginx", "nginx-module-xslt"): ["BSD-2-Clause"],
}
# The version of a module begins with that of nginx.
MODULES = {
    "nginx-module-acme": "https://github.com/nginx/nginx-acme/releases/download/v{own}/nginx-acme-{own}.tar.gz",
    "nginx-module-njs": "https://github.com/nginx/njs/archive/refs/tags/{own}.tar.gz",
}
# Programs that belong to no package. Whatever isn't here stops the lock.
LOOSE = [
    (r"usr/local/bin/mc", "The MinIO client in the edition of pgsty, AGPL-3.0"),
    (r"usr/local/bin/bun", "Bun, MIT, with JavaScriptCore (LGPL-2) and TinyCC (LGPL-2.1) inside"),
    (r"usr/local/bin/generate_key", "A program of the Convex backend, FSL-1.1-Apache-2.0"),
    (r"usr/local/bin/node", "Node.js, MIT and others"),
    (r"usr/local/(bin/python3|lib/(libpython3|python3)).*", "Python, PSF-2.0, and its packages"),
    (r".*/node_modules/(@esbuild|esbuild)/.*", "esbuild, MIT"),
    (r".*/node_modules/@rolldown/.*", "Rolldown, MIT"),
    (r".*/node_modules/lightningcss-[^/]+/.*", "Lightning CSS, MPL-2.0"),
]
# What Bun says about itself in scripts/build/deps at its tag, and what of WebKit it builds.
BUNS = {
    "1.4.4": {
        "webkit": "d6375c72affe0f70222cdcb45012b10f0bf3a9d5",
        "tinycc": "05f0fafaa3be31e31d7b4b5c17dc60f62c991171",
    },
}
WEBKIT = "CMakeLists.txt,Source/CMakeLists.txt,Source/JavaScriptCore,Source/WTF,Source/bmalloc,Source/cmake"
# The crates in the Cargo.lock of Lightning CSS 1.33.0 that are under the MPL too. crates.io
# names a permissive licence, or a choice of one, for all others.
MPL = ("cbindgen", "colored", "cssparser", "cssparser-color", "cssparser-macros", "dtoa-short", "serde-detach")


def path_of(version):
    if not re.fullmatch(r"1\.\d+\.\d+", version):
        raise Refused(f"{version!r} isn't a version such as 1.9.1")
    return HERE / f"sources-{version}.lock.json"


def modules(program):
    """The version control's name for a Go program, and its modules, as the compiler wrote them."""
    at = program.find(b"\xff Go buildinf:")
    if at < 0:
        raise Refused("the MinIO client doesn't say what it is made of")
    texts, at = [], at + 32
    for _ in range(2):
        size = shift = 0
        while True:
            byte = program[at]
            size, shift, at = size | (byte & 127) << shift, shift + 7, at + 1
            if byte < 128:
                break
        texts.append(program[at : at + size])
        at += size
    found, revision = [], None
    for line in texts[1][16:-16].decode().split("\n"):
        kind, *rest = line.split("\t")
        if kind == "dep":
            found.append(rest)
        elif kind == "=>":
            # Another one was taken in place of the last.
            found[-1] = rest
        elif kind == "build" and rest[0].startswith("vcs.revision="):
            revision = rest[0].partition("=")[2]
    return revision, [tuple(one[:3]) for one in found]


def sum_of(content):
    """As go.sum has it: the checksum of a list of checksums."""
    with zipfile.ZipFile(io.BytesIO(content)) as archive:
        lines = "".join(
            f"{hashlib.sha256(archive.read(name)).hexdigest()}  {name}\n" for name in sorted(archive.namelist())
        )
    return "h1:" + base64.b64encode(hashlib.sha256(lines.encode()).digest()).decode()


def described(content):
    return [len(content), f"sha256:{hashlib.sha256(content).hexdigest()}"]


def module(one):
    name, version, wanted = one
    # A capital letter gets a sign in front, because some disks don't tell them apart.
    path = "/@v/".join(re.sub(r"[A-Z]", lambda m: "!" + m[0].lower(), part) for part in (name, version)) + ".zip"
    content = sources.get("https://proxy.golang.org/" + urllib.parse.quote(path))
    if sum_of(content) != wanted:
        raise Refused(f"{name} {version} isn't what the program was made from")
    return path, described(content)


def from_go(source):
    revision, listed = source["revision"], source["modules"]
    at, archive = "https://github.com/pgsty/mc/archive/", f"{revision}.tar.gz"
    with concurrent.futures.ThreadPoolExecutor(sources.WORKERS) as threads:
        found = dict(threads.map(module, listed))
    return [
        {"at": [at], "files": {archive: described(sources.get(at + archive))}},
        {"at": ["https://proxy.golang.org/"], "files": dict(sorted(found.items()))},
    ]


def from_bun(source):
    commits = BUNS[source["version"]]
    parts = []
    for folder, name in (
        ("bun/archive/refs/tags", f"bun-v{source['version']}.tar.gz"),
        ("tinycc/archive", f"{commits['tinycc']}.tar.gz"),
    ):
        at = f"https://github.com/oven-sh/{folder}/"
        parts.append({"at": [at], "files": {name: described(sources.get(at + name))}})
    at = f"git+https://github.com/oven-sh/WebKit.git#{commits['webkit']}:{WEBKIT}"
    with sources.tempfile.TemporaryFile() as file:
        sources.commit(at, file)
        file.seek(0)
        digest = hashlib.file_digest(file, "sha256").hexdigest()
        size = file.seek(0, 2)
    return [*parts, {"at": [at], "files": {f"WebKit-{commits['webkit']}.tar": [size, f"sha256:{digest}"]}}]


def from_lightningcss(source):
    at = "https://github.com/parcel-bundler/lightningcss/archive/refs/tags/"
    name = f"v{source['version']}.tar.gz"
    content = sources.get(at + name)
    with sources.tarfile.open(fileobj=io.BytesIO(content)) as tar:
        file = next(m for m in tar if re.fullmatch(r"[^/]+/Cargo\.lock", m.name))
        crates = tomllib.loads(tar.extractfile(file).read().decode())["package"]
    files = {}
    for crate in crates:
        if crate["name"] in MPL:
            path = f"{crate['name']}/{crate['name']}-{crate['version']}.crate"
            crated = described(sources.get("https://static.crates.io/crates/" + path))
            if crated[1] != f"sha256:{crate['checksum']}":
                raise Refused(f"{path} isn't what Lightning CSS was made from")
            files[path] = crated
    if {path.partition("/")[0] for path in files} != set(MPL):
        raise Refused("Lightning CSS has other crates now. Read their licences again")
    return [
        {"at": [at], "files": {name: described(content)}},
        {"at": ["https://static.crates.io/crates/"], "files": files},
    ]


def from_nginx(source):
    version = source["version"].rpartition("-r")[0]
    nginx = ".".join(version.split(".")[:3])
    urls = [f"{sources.NGINX}nginx-{nginx}.tar.gz"]
    if source["name"] in MODULES:
        urls.append(MODULES[source["name"]].format(own=version.removeprefix(nginx + ".")))
    parts = []
    for url in urls:
        folder, _, file = url.rpartition("/")
        parts.append({"at": [folder + "/"], "files": {file: described(sources.get(url))}})
    return parts


def beside(trees):
    """Sources of programs that no list of packages names, by what the programs say themselves."""
    found = {}

    def add(origin, name, version, licences, image, package, **more):
        entry = found.setdefault((origin, name, version), {
            "from": origin, "name": name, "version": version, "licences": licences, "packages": {}, **more,
        })
        names = entry["packages"].setdefault(image, [])
        if package not in names:
            names.append(package)
        return entry

    for image, tree in trees:
        if MC in tree.kept:
            revision, listed = modules(tree.kept[MC])
            entry = add("github", "mc", revision[:12], ["AGPL-3.0"], image, "mc", revision=revision, modules=set())
            entry["modules"] |= set(listed)
        if BUN in tree.kept:
            fits = [v for v, commits in BUNS.items() if commits["webkit"].encode() in tree.kept[BUN]]
            if len(fits) != 1:
                raise Refused(f"{image} has another Bun. Read its LICENSE.md, and add its commits to BUNS")
            add("github", "bun", fits[0], ["MIT", "LGPL-2", "LGPL-2.1"], image, "bun")
        for path in tree.programs:
            version = re.search(r"/(lightningcss-[^/@]+)@([\d.]+)/", path)
            if version:
                add("github", "lightningcss", version[2], ["MPL-2.0"], image, version[1])
        for entry in sources.BESIDE:
            if image in entry["packages"]:
                if not any("/numpy.libs/libgfortran-" in path for path in tree.programs):
                    raise Refused(f"{image} has another numpy. Look for its libraries again")
                found[sources.key(entry)] = entry
    for entry in found.values():
        if "modules" in entry:
            entry["modules"] = sorted(entry["modules"])
    return list(found.values())


def digest_of(image, tag):
    repo = f"chark1es/aulora-{image}"
    token = json.loads(sources.get(f"https://ghcr.io/token?scope=repository:{repo}:pull"))["token"]
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json",
    }
    try:
        with sources.ask(f"https://ghcr.io/v2/{repo}/manifests/{tag}", headers) as answer:
            return f"sha256:{hashlib.sha256(answer.read()).hexdigest()}"
    except urllib.error.HTTPError as fault:
        raise Refused(f"there is no public image {repo}:{tag} ({fault.code})") from fault


def faults(lock):
    found = [] if set(lock["bases"]) == set(IMAGES) else ["it doesn't name the seven images"]
    return found + sources.gaps(lock)


def renew(version, commit=None):
    path = path_of(version)
    tag = f"sha-{commit}" if commit else version
    bases = {image: f"{REGISTRY}{image}:{version}@{digest_of(image, tag)}" for image in IMAGES}
    before = []
    # What one version has is mostly in the next one too.
    for known in (sources.LOCK, *sorted(HERE.glob("sources-1.*.lock.json"))):
        before += json.loads(known.read_text())["sources"]
    both = [(image, arch) for image in IMAGES for arch in sources.ARCHES]
    with concurrent.futures.ThreadPoolExecutor(sources.WORKERS) as threads:
        pulled = list(threads.map(lambda one: sources.pull(bases[one[0]], one[1]), both))
        trees = [(image, tree) for (image, _), tree in zip(both, pulled)]
        wrong = [
            f"{image}: /{program} belongs to no package"
            for image, tree in trees for program in sources.loose(tree)
            if not any(re.fullmatch(pattern, program) for pattern, _ in LOOSE)
        ]
        packages = [([image], sources.packages(tree)) for image, tree in trees]
        listed = sources.gather(packages, beside(trees), before, wrong, threads)
    lock = {"format": 1, "bases": bases, "sources": listed}
    found = faults(lock)
    if found:
        raise Refused("the lock stays as it is:\n- " + "\n- ".join(found))
    path.write_text(sources.written(lock))
    said(lock)


def said(lock):
    print(f"{len(lock['sources'])} sources with {sources.size(lock) / 1e6:.0f} MB")


def main(args):
    match args:
        case ["lock", version, *commit] if len(commit) < 2:
            renew(version, *commit)
        case ["check", version]:
            lock = json.loads(path_of(version).read_text())
            found = faults(lock)
            if found:
                raise Refused("\n- ".join(["the lock has gaps:", *found]))
            said(lock)
        case ["fetch", version, folder]:
            sources.fetch(folder, json.loads(path_of(version).read_text()))
        case ["pack", version, folder, out]:
            sources.pack(folder, out, json.loads(path_of(version).read_text()), version)
        case _:
            raise Refused(__doc__)


sources.READ.update(READ)
sources.KEEP.update({MC, BUN})
sources.FROM["nginx"] = from_nginx
sources.FROM["github"] = lambda source: {"mc": from_go, "bun": from_bun, "lightningcss": from_lightningcss}[
    source["name"]
](source)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except Refused as reason:
        print(f"error: {reason}", file=sys.stderr)
        sys.exit(1)
