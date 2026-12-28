#!/usr/bin/env python3
"""Writes src/emoji.txt from the pinned files of Unicode, CLDR and gemoji.

    python3 data/generate.py <folder for the downloads>

It needs nothing but Python. To take a new release, change SOURCES, run it, and
read what changed. It stops if the skin tones don't follow the rules that
src/data.rs has for them, so the result always gives every emoji of Unicode.
"""

import collections
import hashlib
import json
import pathlib
import re
import sys
import unicodedata
import urllib.request
import xml.etree.ElementTree as xml

CLDR = "https://raw.githubusercontent.com/unicode-org/cldr/release-49-1/common/"
GEMOJI = "https://raw.githubusercontent.com/github/gemoji/ee6e06c648e85d601756b573d356327d4e51031d/"
SOURCES = {
    "emoji-test.txt": (
        "https://www.unicode.org/Public/18.0.0/emoji/emoji-test.txt",
        "8f3735cda1f92a779d78af67cf86066bb1f07143dc22f2ac29394d9bc57ab21a",
    ),
    "en.xml": (
        CLDR + "annotations/en.xml",
        "14d0e9bb5003c085250df4ac7bd7ba1e26d92e74174d7a3a2f42dc16e07fb155",
    ),
    "en-derived.xml": (
        CLDR + "annotationsDerived/en.xml",
        "a4a6c1a4c341d94179cb116623c5f44c47400a5bc55da483423ef7430ecf622e",
    ),
    "gemoji.json": (
        GEMOJI + "db/emoji.json",
        "b174ae2aeb321b52f64adb9ff412f966a7f338839d780784dd15dcad702c2dd6",
    ),
}
TONES = [chr(tone) for tone in range(0x1F3FB, 0x1F400)]
SHOWN_AS_EMOJI = "\ufe0f"
# Every device that runs Aulora draws these.
OLDEST = "5.0"
# Words that say nothing about a picture.
EMPTY = set("a an and as at by for in is it no of on or that the this to with".split()) - {"no"}


def download(folder):
    texts = {}
    for name, (url, digest) in SOURCES.items():
        path = folder / name
        if not path.exists():
            with urllib.request.urlopen(url, timeout=60) as answer:
                path.write_bytes(answer.read())
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            sys.exit(f"{path} isn't the pinned file")
        texts[name] = data.decode()
    return texts


def plain(emoji):
    """Without tones and without the mark that asks for a picture."""
    return "".join(c for c in emoji if c not in TONES and c != SHOWN_AS_EMOJI)


def folded(text):
    """Lowercase without accents, as src/search.rs reads what someone types."""
    text = unicodedata.normalize("NFD", text.lower())
    return "".join(c for c in text if not unicodedata.combining(c))


def words(text):
    return re.findall(r"[+-]?[0-9a-z]+", folded(text).replace("’", "").replace("'", ""))


def code(name):
    return "_".join(re.findall(r"[0-9a-z]+", folded(name)))


def one_tone(emoji, tone):
    """After the first character, in place of the mark if one follows."""
    rest = emoji[1:].removeprefix(SHOWN_AS_EMOJI)
    return emoji[0] + tone + rest


def two_tones(pair, first, second):
    return one_tone(pair, first) + second


def read_list(text):
    group, found = None, []
    for line in text.splitlines():
        if line.startswith("# group:"):
            group = line.removeprefix("# group:").strip()
        match = re.match(r"([0-9A-F ]+?)\s*; fully-qualified\s*# \S+ E(\S+) (.*)", line)
        if match:
            emoji = "".join(chr(int(c, 16)) for c in match[1].split())
            found.append((emoji, group, match[2], match[3]))
    return found


def read_names(*texts):
    names, keywords = {}, {}
    for text in texts:
        for entry in xml.fromstring(text).iter("annotation"):
            key = plain(entry.get("cp"))
            if len(key) == 0:
                continue
            into = names if entry.get("type") == "tts" else keywords
            into.setdefault(key, entry.text)
    return names, keywords


def main(folder):
    folder.mkdir(parents=True, exist_ok=True)
    texts = download(folder)
    everything = read_list(texts["emoji-test.txt"])
    names, keywords = read_names(texts["en.xml"], texts["en-derived.xml"])
    codes = {plain(e["emoji"]): e["aliases"] for e in json.loads(texts["gemoji.json"])}
    known = {emoji: version for emoji, _, version, _ in everything}
    base = [row for row in everything if not any(tone in row[0] for tone in TONES)]
    toned = collections.defaultdict(set)
    for emoji, *_ in everything:
        if any(tone in emoji for tone in TONES):
            toned[plain(emoji)].add(emoji)
    # Two people of one emoji whose tones differ are often another sequence.
    pairs = {}
    here = {plain(emoji) for emoji, *_ in base}
    for key in toned.keys() - here:
        with_name = next(n for e, _, _, n in everything if e in toned[key])
        name = with_name.split(":")[0]
        single = next(e for e, _, _, n in base if n == name)
        sample = sorted(toned[key])[0]
        pairs[single] = "".join(c for c in sample if c not in TONES)

    newest = max(known.values(), key=float)
    versions = sorted({v for v in known.values() if float(v) > float(OLDEST)}, key=float)
    letter = {v: chr(ord("b") + n) for n, v in enumerate(versions)}
    latest = lambda emojis: letter.get(max((known[e] for e in emojis), key=float), "")
    made, taken, used, group = set(), {}, set(), None
    lines = ["@" + " ".join(versions)]
    for emoji, its_group, version, _ in base:
        if its_group != group:
            group = its_group
            lines.append("#" + group)
        name = names[plain(emoji)]
        made.add(emoji)
        # How tones are applied, and since when that can be drawn.
        same = [one_tone(emoji, tone) for tone in TONES]
        pair = pairs.get(emoji)
        rule = ""
        if emoji in pairs or all(e in known for e in same):
            made.update(same)
            rule = "1" + latest(same)
        elif two_tones(emoji, TONES[0], TONES[1]) in known:
            pair, rule = emoji, "2"
        if pair:
            # With the same tone twice only if that has no form of its own.
            mixed = [
                two_tones(pair, one, two)
                for one in TONES
                for two in TONES
                if one != two or rule == "2"
            ]
            made.update(mixed)
            rule = "2" + latest(mixed) if rule == "2" else rule + " " + pair + latest(mixed)
        # What the name says already doesn't need to be there twice. Whoever types the
        # beginning of a word finds it, so a word that another one begins with goes too.
        said = words(name)
        extra = []
        for word in words(keywords.get(plain(emoji), "")):
            if word not in EMPTY and word not in extra:
                extra.append(word)
        short = lambda word: any(o != word and o.startswith(word) for o in extra)
        extra = [w for w in extra if not short(w) and not any(s.startswith(w) for s in said)]
        own = codes.get(plain(emoji), [code(name)])
        for one in own:
            if taken.setdefault(one, emoji) != emoji:
                sys.exit(f":{one}: means two emojis")
        used.update(c for word in extra for c in word)
        shown = ["=" if one == code(name) else one for one in own]
        fields = [emoji, name, " ".join(extra), " ".join(shown), letter.get(version, ""), rule]
        lines.append("\t".join(fields).rstrip("\t"))
    if made != set(known):
        sys.exit(f"the rules for tones miss {len(set(known) ^ made)} emojis")
    if any(code(names[plain(e)]) in taken and taken[code(names[plain(e)])] != e for e, *_ in base):
        for e, *_ in base:
            other = taken.get(code(names[plain(e)]), e)
            if other != e:
                print(f"note: :{code(names[plain(e)])}: is {other} and the name of {e}")
    out = pathlib.Path(__file__).parent.parent / "src" / "emoji.txt"
    out.write_text("\n".join(lines) + "\n")
    print(f"Emoji {newest}: {len(base)}, and {len(known)} with skin tones")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(pathlib.Path(sys.argv[1]))
