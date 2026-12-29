#!/usr/bin/env python3
"""Everything that a mouse can press in the desktop app has a role, a name and a way to it with the
keyboard. Run it from anywhere: apps/desktop/clickable.py

GPUI leaves out of the accessibility tree whatever has no role, so a test that reads that tree can't
find what is missing there. This reads the source instead. It follows an element from the call that
makes it pressable to where it was made: through chains, variables, closures, arguments and functions
of our own. What it can't follow counts as missing, so that somebody looks.

An entry of a list is fine without focus if the list has it and `aria_active_descendant` names the
entry. Some things are only for a mouse, because the keyboard has another way. They say which one, in
a comment above them that begins with "Mouse only:".
"""

import re
import sys
from pathlib import Path

RUST = Path(__file__).resolve().parents[2]
SOURCES = ["apps/desktop/src"] + [
    f"crates/{name}/src"
    for name in (
        "ui-gpui",
        "settings-desktop",
        "drive-gpui",
        "desktop-board",
        "desktop-notes",
        "desktop-people",
        "ui-connections",
        "for-you",
        "pdf-view",
        "player",
        "prose",
    )
]
# A press with the other button opens a menu that has a key of its own.
PRESS = re.compile(r"\.(?:on_click|on_mouse_down|on_mouse_up)\(")
OTHER_BUTTON = re.compile(r"\s*(?:gpui::)?MouseButton::(?:Right|Middle)\b")
NEEDS = {
    "a role": re.compile(r"\.role\("),
    "a name": re.compile(r"\.aria_label\("),
    "the keyboard": re.compile(r"\.(?:track_focus|focusable|tab_index|tab_stop)\("),
}
# The types that an argument has if it is an element, also as `impl IntoElement` or as `E`.
ELEMENT = re.compile(r"\b(?:Div|Stateful|Control|Svg|\w*Element|[A-Z])\b")
LISTED = ".aria_active_descendant("
EXEMPT = "Mouse only:"
OPEN, CLOSE = "([{", ")]}"
ALL = frozenset(NEEDS)


def is_word(char):
    return char.isalnum() or char == "_"


def blank(text):
    """The text with spaces in place of comments and of what is in strings, so all of it keeps its
    place."""
    out = list(text)
    raw = re.compile(r'b?r(#*)"')
    char = re.compile(r"'(?:\\[^']*'|\\''|[^'\\]')")

    def wipe(start, end):
        for at in range(start, min(end, len(text))):
            if out[at] != "\n":
                out[at] = " "

    at = 0
    while at < len(text):
        found = None if at and is_word(text[at - 1]) else raw.match(text, at)
        if text.startswith("//", at):
            end = text.find("\n", at)
            end = len(text) if end < 0 else end
            wipe(at, end)
        elif text.startswith("/*", at):
            end = text.index("*/", at) + 2
            wipe(at, end)
        elif found:
            end = text.index('"' + found[1], found.end())
            wipe(found.end(), end)
            end += 1 + len(found[1])
        elif text[at] == '"':
            end = at + 1
            while text[end] != '"':
                end += 2 if text[end] == "\\" else 1
            wipe(at + 1, end)
            end += 1
        elif found := char.match(text, at):
            end = found.end()
            wipe(at + 1, end - 1)
        else:
            end = at + 1
        at = end
    return "".join(out)


class File:
    def __init__(self, path, text):
        self.path = path
        # An app doesn't have what is only there for tests, and that comes last.
        tests = re.search(r"\n#\[cfg\(test\)\]\n(?:pub(?:\(\w+\))? )?mod \w+ \{", text)
        self.source = text[: tests.start()] if tests else text
        self.text = blank(self.source)
        self.crate = str(path).split("/src/")[0]
        self.pair, waiting = {}, []
        for at, char in enumerate(self.text):
            if char in OPEN:
                waiting.append(at)
            elif char in CLOSE and waiting:
                start = waiting.pop()
                self.pair[start], self.pair[at] = at, start
        self.functions = []
        for found in re.finditer(r"\bfn (\w+)", self.text):
            body = self.body(found.end())
            if body is not None:
                self.functions.append((found.start(), found[1], body))

    def body(self, at):
        while at < len(self.text) and self.text[at] != ";":
            if self.text[at] == "{":
                return at
            at = self.pair.get(at, at) + 1 if self.text[at] in OPEN else at + 1
        return None

    def line(self, at):
        return self.text.count("\n", 0, at) + 1

    def around(self, at):
        """The innermost function at this place."""
        inside = [one for one in self.functions if one[2] <= at <= self.pair[one[2]]]
        return inside[-1] if inside else None

    def skip(self, at):
        while at < len(self.text) and self.text[at].isspace():
            at += 1
        return at

    def before(self, at):
        while at >= 0 and self.text[at].isspace():
            at -= 1
        return at

    def begins(self, dot):
        """Where the expression begins that this dot is in."""
        text, at = self.text, self.before(dot - 1)
        while at >= 0:
            if text[at] in CLOSE:
                start = self.pair[at]
                at = start - 1
                if text[start] == "{" or at < 0:
                    return start
                if text[at] == ">":
                    depth = 0
                    while True:
                        depth += {">": 1, "<": -1}.get(text[at], 0)
                        at -= 1
                        if not depth:
                            break
                    while text[at] == ":":
                        at -= 1
                if not (is_word(text[at]) or text[at] in "!)]?"):
                    return start
                continue
            if text[at] in "?!":
                at -= 1
                continue
            if not is_word(text[at]):
                return self.skip(at + 1)
            while at >= 0 and is_word(text[at]):
                at -= 1
            start, last = at + 1, self.before(at)
            if text[last] == "." and text[last - 1] != ".":
                at = self.before(last - 1)
            elif text[last - 1 : last + 1] == "::":
                at = last - 2
            else:
                return start
        return 0

    def ends(self, at):
        """Where the chain of calls ends that goes on here."""
        text = self.text
        while True:
            at = self.skip(at)
            if text.startswith("?", at):
                at += 1
            elif text.startswith(".", at) and not text.startswith("..", at):
                at = self.skip(at + 1)
                while is_word(text[at]):
                    at += 1
                if text.startswith("::<", at):
                    at = text.index(">(", at) + 1
                if text[at] == "(":
                    at = self.pair[at] + 1
            else:
                return at

    def until(self, at, stop):
        """The next `stop` that isn't inside of anything."""
        while at < len(self.text) and self.text[at] not in stop and self.text[at] not in CLOSE:
            at = self.pair[at] + 1 if self.text[at] in OPEN else at + 1
        return at

    def parts(self, start):
        """What is between the commas inside this bracket."""
        end, at, found = self.pair[start], self.skip(start + 1), []
        while at < end:
            stop = self.until(at, ",")
            found.append((at, stop))
            at = self.skip(stop + 1)
        return found


class App:
    def __init__(self, files):
        self.files = files
        self.named = {}
        for file in files:
            for start, name, body in file.functions:
                self.named.setdefault(name, []).append((file, start, body))

    def flat(self, file, start, end):
        """The text without what is inside brackets."""
        out, at = [], start
        while at < end:
            out.append(file.text[at])
            if file.text[at] in OPEN:
                at = file.pair[at]
                out.append(file.text[at])
            at += 1
        return "".join(out)

    def element(self, file, start, end, seen):
        """What the element has that this expression makes."""
        key = (file.path, start, end)
        start = file.skip(start)
        if key in seen or start >= end:
            return frozenset()
        seen = seen | {key}
        text = file.text
        flat = self.flat(file, start, end)
        got = frozenset(need for need, how in NEEDS.items() if how.search(flat))
        if LISTED in text[start:end]:
            got |= {"the keyboard"}
        if got == ALL:
            return got
        if text[start] == "{":
            return got | self.last(file, start, seen)
        if text[start] == "(":
            return got | self.element(file, start + 1, file.pair[start], seen)
        if re.compile(r"(?:if|match)\b").match(text, start):
            return got | self.branches(file, start, end, seen)
        own = re.compile(r"self\s*\.\s*(\w+)\s*\(").match(text, start)
        if own:
            return got | self.call(own[1], file, None, own.end() - 1, seen)
        root = re.compile(r"((?:\w+::)*)(\w+)\s*(\(?)").match(text, start)
        if not root or root[2] in ("div", "svg", "img", "canvas"):
            return got
        if not root[3]:
            return got | self.variable(file, root[2], start, seen)
        if not root[1]:
            made = self.closure(file, root[2], start, seen)
            if made is not None:
                return got | made
        module = root[1].split("::")[-2] if root[1] else None
        return got | self.call(root[2], file, module, root.end() - 1, seen)

    def call(self, name, near, module, bracket, seen):
        """What a function of ours gives back, in whatever way it ends."""
        those = self.named.get(name, [])
        if module and module not in ("Self", "self", "super", "crate"):
            those = [one for one in those if one[0].path.stem == module]
        elif module == "super":
            # The file itself can have another one of this name.
            those = [one for one in those if one[0].crate == near.crate and one[0] is not near]
        else:
            here = [one for one in those if one[0] is near]
            those = here or [one for one in those if one[0].crate == near.crate]
        got = [self.last(file, body, seen) for file, _, body in those]
        got = frozenset.intersection(*got) if got else frozenset()
        if got != ALL:
            # It can put its changes on an element that it was given.
            given = near.parts(bracket)
            for file, start, body in those:
                for (_, is_element), place in zip(self.params(file, start, name), given):
                    if is_element:
                        got |= self.element(near, *place, seen)
        return got

    @staticmethod
    def params(file, start, name):
        """What a function takes besides `self`, and whether each is an element."""
        bracket = file.text.index("(", file.text.index(name, start))
        all = [file.text[one:end] for one, end in file.parts(bracket)]
        all = [re.match(r"(?:mut )?(\w+)\s*:(.*)", one, re.DOTALL) for one in all]
        return [(one[1], bool(ELEMENT.search(one[2]))) for one in all if one]

    def last(self, file, brace, seen):
        """The same for the last expression in a block."""
        text, end = file.text, file.pair[brace]
        at = start = file.skip(brace + 1)
        while at < end:
            if text[at] == ";":
                start = file.skip(at + 1)
            elif text[at] in OPEN:
                is_block, at = text[at] == "{", file.pair[at]
                after = file.skip(at + 1)
                goes_on = after >= end or text[after] in ".?;,)" or text.startswith("else", after)
                if is_block and not goes_on:
                    start = after
            at += 1
        return self.element(file, start, end, seen)

    def branches(self, file, start, end, seen):
        """Every branch of an `if` has to have it, and every arm of a `match`."""
        text, got, at = file.text, [], start
        is_match = text.startswith("match", start)
        while at < end:
            if text[at] != "{":
                at = file.pair[at] + 1 if text[at] in OPEN else at + 1
                continue
            if not is_match:
                got.append(self.last(file, at, seen))
            else:
                stop, arm = file.pair[at], at + 1
                while (arm := text.find("=>", arm, stop)) >= 0:
                    arm = file.skip(arm + 2)
                    over = file.pair[arm] if text[arm] == "{" else file.until(arm, ",")
                    got.append(self.element(file, arm, over, seen))
                    arm = over
            at = file.pair[at] + 1
        return frozenset.intersection(*got) if got else frozenset()

    def let(self, file, name, at):
        """Where the value begins that a variable has here."""
        inside = file.around(at)
        if not inside:
            return None
        body = inside[2]
        how = re.compile(r"\blet (?:mut )?%s\b(?:\s*:[^=;]*)?\s*=(?!=)" % re.escape(name))
        found = [file.skip(one.end()) for one in how.finditer(file.text, body, at)]
        # Its own value can be made from an earlier one of the same name.
        found = [one for one in found if file.until(one, ";") < at]
        return found[-1] if found else None

    def closure(self, file, name, at, seen):
        """What a closure in a variable gives back. None if there is none of this name."""
        start = self.let(file, name, at)
        head = re.compile(r"(?:move\s+)?\|[^|]*\|(?:\s*->[^{]*)?\s*")
        found = start is not None and head.match(file.text, start)
        if not found:
            return None
        start = found.end()
        return self.element(file, start, file.until(start, ";"), seen)

    def variable(self, file, name, at, seen):
        start = self.let(file, name, at)
        inside = file.around(at)
        if not inside:
            return frozenset()
        escaped = re.escape(name)
        param = re.compile(r"\|(?:[^|\n]*,\s*)?(?:mut )?%s(?:\s*:[^|,]*)?(?:,[^|\n]*)?\|" % escaped)
        params = [one.start() for one in param.finditer(file.text, inside[2], at)]
        if params and params[-1] > (start or -1):
            # As in `.when(on, |x| x.on_click(..))`: it is what the method was called on.
            place = params[-1]
            while file.text[place] != "(":
                if file.text[place] in "{;=":
                    return frozenset()
                place = file.pair[place] - 1 if file.text[place] in CLOSE else place - 1
            method = place
            while is_word(file.text[method - 1]):
                method -= 1
            if file.text[method - 1] != ".":
                return frozenset()
            start = file.begins(method - 1)
            return self.element(file, start, file.ends(file.pair[place] + 1), seen)
        if start is not None:
            return self.element(file, start, file.until(start, ";"), seen)
        return self.argument(file, inside, name, seen)

    def argument(self, file, function, name, seen):
        """What everybody gives a function for this argument."""
        start, called, _ = function
        params = self.params(file, start, called)
        if (name, True) not in params:
            return frozenset()
        at, got = params.index((name, True)), []
        for other in self.files:
            if other.crate != file.crate:
                continue
            for found in re.finditer(r"(?<!fn )\b%s\(" % called, other.text):
                given = other.parts(found.end() - 1)
                if at < len(given):
                    got.append(self.element(other, *given[at], seen))
        return frozenset.intersection(*got) if got else frozenset()

    def missing(self):
        """Each place where something is missing, and how many places there are."""
        found, count = [], 0
        for file in self.files:
            for press in PRESS.finditer(file.text):
                if OTHER_BUTTON.match(file.text, press.end()):
                    continue
                count += 1
                start = file.begins(press.start())
                got = self.element(file, start, file.ends(press.start()), frozenset())
                if got == ALL or self.is_exempt(file, start, press.start()):
                    continue
                lacks = [need for need in NEEDS if need not in got]
                found.append((file.path, file.line(press.start()), lacks))
        return found, count

    @staticmethod
    def is_exempt(file, start, press):
        """The comment is right above the element, or in it."""
        lines = file.source.split("\n")
        first, last = file.line(start) - 1, file.line(press) - 1
        above = first - 1
        while above >= 0 and lines[above].strip().startswith("//"):
            above -= 1
        return any(EXEMPT in one for one in lines[above + 1 : last + 1])


def is_test(path):
    parts = path.parts
    return "tests" in parts or path.stem == "tests" or path.stem.endswith("_tests")


def main():
    files = []
    for source in SOURCES:
        paths = sorted((RUST / source).rglob("*.rs"))
        if not paths:
            sys.exit(f"{source} has moved. Change the list in {Path(__file__).name}.")
        files += [path for path in paths if not is_test(path.relative_to(RUST))]
    files = [File(path.relative_to(RUST), path.read_text(encoding="utf-8")) for path in files]
    found, count = App(files).missing()
    for path, line, lacks in found:
        print(f"rust/{path}:{line}: can be pressed, and lacks {' and '.join(lacks)}")
    if found:
        sys.exit(f"{len(found)} of {count} are out of reach for somebody.")
    print(f"All {count} have a role, a name and the keyboard.")


if __name__ == "__main__":
    main()
