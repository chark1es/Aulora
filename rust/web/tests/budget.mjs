// Fails when a page has grown past what it may cost to download. If the first
// screen comes near its limit, move something that it doesn't need into a part
// (see apps/web/src/parts.rs) instead of raising this.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync } from "node:zlib";

const assets = join(process.argv[2], "assets");
const left = new Set(readdirSync(assets).filter((name) => /\.(wasm|ttf)$/.test(name)));

// What several parts share is cut into files with numbers for names. The program
// that loads the parts says above each one whose it is: `/* calls, stage */`.
const users = new Map();
for (const file of readdirSync(assets).filter((name) => /^app-parts\..*\.js$/.test(name))) {
  const loader = readFileSync(join(assets, file), "utf8");
  for (const [, names, chunk] of loader.matchAll(
    /\/\* ([\w, ]+) \*\/\s*const __chunk_\d+ = [^;]*?"\.\/(part-chunk_[^"]+)"/g,
  )) {
    users.set(chunk, names.split(", "));
  }
}
const around = new Set(["calls", "stage", "meetings"]);
const ofCalls = {
  test: (file) => users.get(file)?.every((name) => around.has(name)) ?? false,
};

// Each file counts for the first line that it matches.
const limits = [
  ["First screen, Wasm", /^app\..*\.wasm$/, 550_000],
  // Its largest part reads JSON: serde_json, with the tables of core for numbers.
  ["Guest page, Wasm", /^guest\..*\.wasm$/, 82_000],
  // The engine and the rules of a call. The client has them in two parts.
  ["Guest page, later: the call", /^guest-part-/, 82_000],
  ["Fonts", /\.ttf$/, 120_000],
  ["Later: sign-in", /^part-sign_in\./, 30_000],
  ["Later: people and invites", /^part-people\./, 33_000],
  ["Later: settings", /^part-settings\./, 43_000],
  ["Later: administration", /^part-admin\./, 65_000],
  ["Later: calls", /^part-calls\./, 40_000],
  ["With the first call: its engine", /^part-call\./, 38_000],
  ["With the first call: its stage", /^part-stage\./, 18_000],
  ["Later: meetings", /^part-meetings\./, 45_000],
  ["Later: what calls, their stage and meetings share", ofCalls, 80_000],
  ["Later: what the others share", /^part-chunk_/, 50_000],
];
console.log("| part | brotli | limit |\n|---|---|---|");
let over = false;
for (const [name, pattern, limit] of limits) {
  const own = [...left].filter((file) => pattern.test(file));
  for (const file of own) left.delete(file);
  const bytes = own
    .map((file) => brotliCompressSync(readFileSync(join(assets, file))).length)
    .reduce((sum, one) => sum + one, 0);
  // Nothing found means that the names changed, and not that it is small. Only
  // the parts can do without a shared one.
  const missing = bytes === 0 && !name.includes("share");
  over ||= bytes > limit || missing;
  console.log(`| ${name} | ${bytes} | ${limit} |`);
}
for (const file of left) {
  over = true;
  console.error(`${file} has no limit`);
}
if (over) {
  console.error("over the budget");
  process.exitCode = 1;
}
