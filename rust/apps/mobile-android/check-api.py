#!/usr/bin/env python3
"""Compares every binding to one of Android's own classes with the SDK's table of what
came when, without a device. A member that doesn't exist, has another signature, or is
newer than the oldest Android that the app runs on and not marked as such would
otherwise fail on a phone.

Usage: apps/mobile-android/check-api.py [<oldest API level>]

Without a level it takes `min_api` from ndk.sh. With a lower one, it lists what that
version would need.
"""

import os
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCES = ["src/android", "../../crates/ui-android/src/android", "device/android.rs"]
PRIMITIVES = {
    "jboolean": "Z", "jbyte": "B", "jchar": "C", "jshort": "S",
    "jint": "I", "jlong": "J", "jfloat": "F", "jdouble": "D",
}
# What the jni crate names itself.
KNOWN = {
    "JString": "java/lang/String", "JObject": "java/lang/Object",
    "JCharSequence": "java/lang/CharSequence", "JList": "java/util/List",
}
MARK = re.compile(r"#\[jni\(requires = since\((\d+)\)\)\]")
# Only for Clippy.
ALLOW = re.compile(r"#\[allow\([^\]]*\)\]")
OPEN, CLOSE = "([{", ")]}"


def oldest():
    if len(sys.argv) > 1:
        return int(sys.argv[1])
    return int(re.search(r"^min_api=(\d+)$", (HERE / "ndk.sh").read_text(), re.M)[1])


def table():
    """Every class with its level, its parents and its members, each with a level."""
    home = Path(os.environ.get("ANDROID_HOME") or Path.home() / "Android/Sdk")
    level = lambda path: [int(n) for n in re.findall(r"\d+", path.parent.parent.name)]
    files = sorted(home.glob("platforms/android-*/data/api-versions.xml"), key=level)
    if not files:
        sys.exit(f"check-api.py: no api-versions.xml in {home}/platforms")
    classes = {}
    for one in ET.parse(files[-1]).getroot().iter("class"):
        since = int(float(one.get("since", 1)))
        of = lambda tag: {
            entry.get("name"): max(since, int(float(entry.get("since", 1))))
            for entry in one.findall(tag)
            if not entry.get("removed")
        }
        parents = of("extends") | of("implements")
        classes[one.get("name")] = (since, parents, of("method") | of("field"))
    return files[-1], classes


def group(text, start):
    """The end of the brackets that open at `start`."""
    depth = 0
    for at in range(start, len(text)):
        depth += (text[at] in OPEN) - (text[at] in CLOSE)
        if depth == 0:
            return at
    raise ValueError(f"brackets stay open after: {text[start:start + 60]}")


def split(text):
    """The parts between the commas that aren't in brackets."""
    parts, depth, last = [], 0, 0
    for at, char in enumerate(text):
        depth += (char in OPEN) - (char in CLOSE)
        if char == "," and depth == 0:
            parts.append(text[last:at])
            last = at + 1
    return [part.strip() for part in parts + [text[last:]] if part.strip()]


def sections(body):
    return {
        found[1]: split(body[found.end():group(body, found.end() - 1)])
        for found in re.finditer(r"(\w+)\s*(?:= )?\{", body)
        if found[1] in ("is_instance_of", "constructors", "methods", "fields")
    }


def mark(text):
    found = MARK.search(text)
    return int(found[1]) if found else 0


def camel(name):
    first, *rest = name.split("_")
    return first + "".join(word.capitalize() for word in rest)


def descriptor(kind, names):
    kind = kind.strip()
    if kind.endswith("[]"):
        return "[" + descriptor(kind[:-2], names)
    return PRIMITIVES.get(kind) or f"L{names[kind]};"


def signature(text, names):
    """`(a: jint) -> View` as JNI writes it."""
    end = group(text, 0)
    params = [descriptor(part.split(":")[1], names) for part in split(text[1:end])]
    returns = text[end + 1:].strip().removeprefix("->").strip()
    return f"({''.join(params)}){descriptor(returns, names) if returns else 'V'}"


def member(kind, text, names):
    """What a line binds, as the table names it."""
    text = ALLOW.sub("", MARK.sub("", text)).strip().removeprefix("static ").strip()
    inner = re.fullmatch(r"(?:fn )?(\w+)\s*\{(.*)\}", text, re.S)
    if inner:
        java = re.search(r'\bname = "([^"]+)"', inner[2])[1]
        if kind == "fields":
            return java
        sig = next(part for part in split(inner[2]) if part.startswith("sig = "))
        return java + signature(sig.removeprefix("sig = "), names)
    if kind == "fields":
        return camel(text.split(":")[0].strip())
    name, rest = re.fullmatch(r"fn (\w+)\s*(\(.*)", text, re.S).groups()
    java = "<init>" if kind == "constructors" else camel(name)
    return java + signature(rest, names)


def main():
    minimum = oldest()
    source, classes = table()

    def lookup(java, wanted):
        """The level from which `java` has the member, itself or from a parent."""
        since, parents, members = classes[java]
        found = [members[wanted]] if wanted in members else []
        if not wanted.startswith("<init>"):
            for parent, joined in parents.items():
                inherited = lookup(parent, wanted) if parent in classes else None
                if inherited:
                    found.append(max(since, joined, inherited))
        return min(found, default=None)

    def is_a(java, wanted):
        since, parents, _ = classes[java]
        if java == wanted:
            return since
        paths = [
            max(joined, above)
            for parent, joined in parents.items()
            if parent in classes and (above := is_a(parent, wanted))
        ]
        return min(paths, default=None)

    files = []
    for path in SOURCES:
        path = (HERE / path).resolve()
        files += sorted(path.glob("*.rs")) if path.is_dir() else [path]
    texts = {path: re.sub(r"//[^\n]*", "", path.read_text()) for path in files}
    problems, bound, checked = [], 0, 0

    def judge(where, declared, own, needed):
        # What is as old as the app's minimum needs no mark.
        if needed > max(declared, minimum):
            problems.append(f"{where} came with API {needed}, and isn’t marked")
        elif own and own != needed:
            problems.append(f"{where} is marked for API {own}, and came with {needed}")

    # The test APK has names of its own, and the app shares those of the crate.
    device = {path: text for path, text in texts.items() if "device" in path.parts}
    shared = {path: text for path, text in texts.items() if path not in device}
    for texts in (shared, device):
        names = dict(KNOWN)
        for text in texts.values():
            for rust, java in re.findall(r'(\w+) => "([\w.$]+)"', text):
                java = java.replace(".", "/")
                if names.setdefault(rust, java) != java:
                    problems.append(f"{rust} is both {names[rust]} and {java}")
        for path, text in texts.items():
            for start in re.finditer(r"\bbind! \{", text):
                body = text[start.end():group(text, start.end() - 1)]
                head = re.match(r'\s*((?:#\[[^\n]*?\]\s*)*)(\w+) => "([^"]+)",', body)
                java = head[3].replace(".", "/")
                bound += 1
                if java not in classes:
                    problems.append(f"{path.name}: Android has no {head[3]}")
                    continue
                own = mark(head[1])
                judge(f"{path.name}: {head[3]}", own, own, classes[java][0])
                for kind, lines in sections(body[head.end():]).items():
                    for line in lines:
                        checked += 1
                        if kind == "is_instance_of":
                            wanted, needed = names[line], is_a(java, names[line])
                        else:
                            wanted = member(kind, line, names)
                            needed = lookup(java, wanted)
                        where = f"{path.name}: {head[3]}, {wanted}"
                        if needed is None:
                            problems.append(f"{where} doesn’t exist")
                        else:
                            marked = mark(line)
                            judge(where, max(own, marked), marked, needed)
    # A parser that finds nothing would find no problem either.
    if bound < 50 or checked < 200:
        problems.append(f"only {bound} classes and {checked} members were found")
    for problem in problems:
        print(f"check-api.py: {problem}", file=sys.stderr)
    if problems:
        sys.exit(1)
    print(f"{bound} classes and {checked} members fit Android from API {minimum} on,"
          f" by {source.parent.parent.name}")


main()
