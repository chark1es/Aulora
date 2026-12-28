// Shows where a Wasm file's bytes are: by crate, by function, and in functions
// that exist many times for different types. It needs a file with names.
// usage: weigh.mjs <title> <file.wasm>
//        weigh.mjs --size <title> <file.wasm>, for one row with what is sent
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { brotliCompressSync, constants } from "node:zlib";

const onlySize = process.argv[2] === "--size";
const [title, path] = process.argv.slice(onlySize ? 3 : 2);
const file = readFileSync(path);
const brotli = (body) =>
  brotliCompressSync(body, { params: { [constants.BROTLI_PARAM_QUALITY]: 9 } }).length;

let at = 8;
const number = () => {
  let value = 0;
  for (let shift = 0; ; shift += 7) {
    const byte = file[at++];
    value += (byte & 127) * 2 ** shift;
    if (byte < 128) return value;
  }
};
const text = () => {
  const length = number();
  at += length;
  return file.toString("utf8", at - length, at);
};

const names = new Map();
const bodies = [];
const sections = [];
/** What a browser gets: everything but the custom sections. */
const sent = [file.subarray(0, 8)];
let imported = 0;
while (at < file.length) {
  const begin = at;
  const id = file[at++];
  const length = number();
  const end = at + length;
  const start = at;
  let label = `section ${id}`;
  if (id === 0) {
    const name = text();
    label = `custom ${name}`;
    while (name === "name" && at < end) {
      const part = file[at++];
      const after = number() + at;
      if (part === 1) {
        for (let left = number(); left > 0; left--) {
          const index = number();
          names.set(index, text());
        }
      }
      at = after;
    }
  } else if (id === 2) {
    label = "imports";
    for (let left = number(); left > 0; left--) {
      text();
      text();
      const kind = file[at++];
      if (kind === 0) {
        imported++;
        number();
      } else if (kind === 1) {
        at++;
        if (number() & 1) number();
        number();
      } else if (kind === 2) {
        if (number() & 1) number();
        number();
      } else if (kind === 3) at += 2;
      else throw new Error(`import of kind ${kind}`);
    }
  } else if (id === 10) {
    label = "code";
    const count = number();
    for (let n = 0; n < count; n++) {
      const size = number();
      bodies.push(file.subarray(at, at + size));
      at += size;
    }
  } else if (id === 11) label = "data";
  if (id !== 0) sent.push(file.subarray(begin, end));
  sections.push([label, length, id === 0 ? 0 : brotli(file.subarray(start, end))]);
  at = end;
}

if (onlySize) {
  const body = Buffer.concat(sent);
  console.log(`| ${title} | ${body.length} | ${brotliCompressSync(body).length} |`);
  process.exit();
}

// The parts still have the compiler's own names.
if ([...names.values()].some((name) => name.startsWith("_R"))) {
  const input = [...names.values()].join("\n");
  const options = { input, encoding: "utf8", maxBuffer: 1 << 30 };
  const readable = execFileSync("c++filt", ["--format=rust"], options).split("\n");
  [...names.keys()].forEach((index, at) => {
    names.set(index, readable[at].replace(/\[[0-9a-f]+\]/g, ""));
  });
}

/** Without hashes and compiler counters. */
const plain = (name) => name.replace(/::h[0-9a-f]{16}$/, "").replace(/\[[0-9a-f]{8,}\]/g, "");
/** Without what stands for a type, so that copies have one name. */
function generic(name) {
  let out = "";
  let depth = 0;
  for (let i = 0; i < name.length; i++) {
    const c = name[i];
    if (c === "<" && (depth > 0 || /[\w:]/.test(name[i - 1] ?? ""))) depth++;
    else if (c === ">" && depth > 0 && name[i - 1] !== "-") depth--;
    else if (depth === 0) out += c;
  }
  return out.replace(/\{closure#\d+\}/g, "{closure}").replace(/::$/, "");
}
const crate = (name) => /[a-z_][a-z0-9_]*(?=::)/i.exec(name)?.[0] ?? "without a crate";
const functions = bodies.map((body, index) => {
  const name = plain(names.get(index + imported) ?? "no name");
  return { name, body, size: body.length };
});

const group = (key) => {
  const groups = new Map();
  for (const one of functions) {
    const name = key(one.name);
    const held = groups.get(name) ?? { name, size: 0, count: 0, bodies: [] };
    held.size += one.size;
    held.count++;
    held.bodies.push(one.body);
    groups.set(name, held);
  }
  return [...groups.values()].sort((a, b) => b.size - a.size);
};
/** Whose code a function is: also a copy of library code that was made for our types.
 * Of several of our modules in its name, the one that knows the most of the others. */
const LAST = ["aulora_api", "aulora_web_ui", "aulora_web_shell", "aulora_web_client"];
const owner = (name) => {
  const all = [...name.matchAll(/\b(aulora_\w+)(?:::([a-z_]\w*))?/g)];
  const rank = ([, own]) => LAST.length - LAST.indexOf(own);
  const best = all.sort((a, b) => rank(b) - rank(a))[0];
  if (!best) return "nobody alone";
  return best[2] ? `${best[1]}::${best[2]}` : best[1];
};
/** The types of the server's interface that something reads or writes. */
const read = (name) =>
  /serde/.test(name) ? (/\baulora_api(?:::\w+)+/.exec(name)?.[0] ?? "") : "";
const short = (name) => `\`${name.replaceAll("|", "\\|").slice(0, 150)}\``;
const table = (heading, columns, rows) => {
  console.log(`\n**${heading}**\n\n| ${columns.join(" | ")} |\n|${"---|".repeat(columns.length)}`);
  for (const row of rows) console.log(`| ${row.join(" | ")} |`);
};

console.log(`\n### ${title}\n\n${file.length} bytes with names, ${functions.length} functions`);
table("Sections", ["section", "bytes", "brotli"], sections);
table(
  "Crates. Brotli is for each crate alone, so the sum is a little too high",
  ["crate", "bytes", "brotli", "functions"],
  group(crate)
    .slice(0, 30)
    .map((c) => [c.name, c.size, brotli(Buffer.concat(c.bodies)), c.count]),
);
const compressed = (g) => [g.name, g.size, brotli(Buffer.concat(g.bodies)), g.count];
table(
  "For which of our modules, with the library code that was made for it",
  ["module", "bytes", "brotli", "functions"],
  group(owner).slice(0, 60).map(compressed),
);
table(
  "Reading and writing the server's types",
  ["type", "bytes", "brotli", "functions"],
  group(read)
    .filter((g) => g.name)
    .slice(0, 30)
    .map(compressed),
);
// What it is that was made for the largest of these modules.
for (const { name } of group(owner).slice(0, 7)) {
  const own = functions.filter((one) => owner(one.name) === name);
  const groups = new Map();
  for (const one of own) {
    const held = groups.get(generic(one.name)) ?? { size: 0, count: 0, example: one.name };
    held.size += one.size;
    held.count++;
    groups.set(generic(one.name), held);
  }
  const rows = [...groups].sort(([, a], [, b]) => b.size - a.size).slice(0, 25);
  table(
    `Made for ${name}`,
    ["function", "bytes", "copies"],
    rows.map(([one, held]) => [short(one), held.size, held.count]),
  );
}
// A map or a set with another type in it is a copy of all of its code.
const trees = new Map();
for (const one of functions) {
  if (!/alloc::collections::btree/.test(one.name)) continue;
  // Everything up to the end of the types, however deep they are.
  const types = /(?:NodeRef|Handle|BTreeMap|BTreeSet|BalancingContext|IntoIter|Iter|Entry|KV)<(.{0,400})/.exec(one.name)?.[1];
  const inside = [...(types ?? "").matchAll(/\b(?:aulora_\w+(?:::\w+)+|alloc::string::String|u\d+|i\d+|bool)\b/g)];
  const key = [...new Set(inside.map(([type]) => type.replace(/^.*::(\w+::\w+)$/, "$1")))].slice(0, 3).join(", ");
  const held = trees.get(key) ?? { size: 0, count: 0, bodies: [] };
  held.size += one.size;
  held.count++;
  held.bodies.push(one.body);
  trees.set(key, held);
}
table(
  "Maps and sets, by what is in them",
  ["types", "bytes", "brotli", "functions"],
  [...trees]
    .sort(([, a], [, b]) => b.size - a.size)
    .slice(0, 50)
    .map(([key, held]) => [key || "?", held.size, brotli(Buffer.concat(held.bodies)), held.count]),
);
table(
  "Largest functions",
  ["function", "bytes"],
  [...functions]
    .sort((a, b) => b.size - a.size)
    .slice(0, 40)
    .map((f) => [short(f.name), f.size]),
);
table(
  "Generics with the most bytes in copies",
  ["function", "bytes", "copies"],
  group(generic)
    .filter((g) => g.count > 1)
    .slice(0, 40)
    .map((g) => [short(g.name), g.size, g.count]),
);
