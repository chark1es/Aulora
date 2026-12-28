// Finds `memo.track()`. It only names the memo as a source. If nobody else reads the
// memo, it is never worked out, so it hears of nothing, and neither does whoever tracks
// it. `follow` from `aulora-web-ui`, or `memo.with(|_| ())`, reads it.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const names = (text, pattern) => [...text.matchAll(pattern)].map((found) => found[1]);
/** Names of memos in one file: variables, arguments and fields. */
const memos = (text) => [
  ...names(text, /\blet (\w+)(?:: [^=;]+)? =\s*Memo::new/g),
  ...names(text, /\b(\w+): Memo</g),
];
const fields = (text) => names(text, /^\s*(?:pub(?:\([\w:]+\))? )?(\w+): Memo<[^\n]*,$/gm);

/** `files` has the text of each file by its path. */
export function tracked(files) {
  const everywhere = new Set(Object.values(files).flatMap(fields));
  return Object.entries(files).flatMap(([path, text]) => {
    const here = new Set(memos(text));
    return [...text.matchAll(/((?:[\w()]+\.)*)(\w+)\s*\.track\(\)/g)]
      .filter(([, before, name]) => here.has(name) || (before && everywhere.has(name)))
      .map((found) => `${path}:${text.slice(0, found.index).split("\n").length} ${found[2]}`);
  });
}

// It has to find what it is there for.
const found = tracked({
  "a.rs": "let kind =\n    Memo::new(move |_| 1);\nkind.track();\nlet plain = RwSignal::new(1);\nplain.track();",
  "b.rs": "struct Open {\n    pub card: Memo<u32>,\n}",
  "c.rs": "open.card.track();\nopen.gone.track();",
});
if (found.join() !== "a.rs:3 kind,c.rs:1 card") throw new Error(`The check itself is wrong: ${found}`);

const root = fileURLToPath(new URL("..", import.meta.url));
const files = {};
for (const part of ["apps", "crates", "features"]) {
  for (const name of readdirSync(join(root, part), { recursive: true })) {
    const path = join(part, name);
    if (path.endsWith(".rs") && !path.includes("target")) files[path] = readFileSync(join(root, path), "utf8");
  }
}
const wrong = tracked(files);
for (const place of wrong) {
  console.error(`${place} is a memo, and track() alone never works it out. Use follow, or with(|_| ()).`);
}
if (wrong.length) process.exit(1);
