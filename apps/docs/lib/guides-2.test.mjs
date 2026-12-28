import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import test from "node:test";
import { GROUPS_2, publishes2 } from "./guides-2.mjs";
import { renderMarkdown } from "./markdown.mjs";

const folder = new URL("../content-2/", import.meta.url);
const pages = GROUPS_2.flatMap((group) => group.pages.map((page) => page.file));
const text = (file) => readFileSync(new URL(file, folder), "utf8");
const anchors = (file) =>
  new Set([...renderMarkdown(text(file)).html.matchAll(/<h\d id="([^"]+)"/g)].map(([, id]) => id));

test("nothing about 2.0 is published unless the build is told so", () => {
  for (const env of [{}, { AULORA_DOCS_2: "" }, { AULORA_DOCS_2: "0" }]) {
    assert.equal(publishes2(env), false);
  }
  assert.equal(publishes2({ AULORA_DOCS_2: "1" }), true);
  // The published guides don't lead there either.
  const first = new URL("../content/", import.meta.url);
  for (const file of readdirSync(first)) {
    const guide = readFileSync(new URL(file, first), "utf8");
    assert.doesNotMatch(guide, /content-2|\]\((\.\/)?2\//, file);
  }
});

test("every guide of 2.0 is in the list, once", () => {
  assert.deepEqual([...pages].sort(), readdirSync(folder).sort());
});

test("the links between the guides lead somewhere", () => {
  for (const file of pages) {
    for (const [, target] of text(file).matchAll(/\]\(([^)]+)\)/g)) {
      if (/^https:/.test(target)) continue;
      const [page, anchor] = target.split("#");
      assert.ok(page === "" || pages.includes(page), `${file}: ${target}`);
      if (anchor) assert.ok(anchors(page || file).has(anchor), `${file}: ${target}`);
    }
  }
});

test("each guide has what the renderer can show", () => {
  for (const file of pages) {
    const lines = text(file).split("\n");
    assert.match(lines[0], /^# \S/, file);
    lines.forEach((line, at) => {
      // It ends a list at the end of the line, and knows no list inside of another.
      assert.doesNotMatch(line, /^\s+\S/, `${file}:${at + 1}`);
    });
    if (file !== "index.md") {
      assert.ok(anchors(file).has("if-it-doesn-t-work"), `${file} doesn't say what to do then`);
    }
  }
});
