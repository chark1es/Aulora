// Fails when a page has grown past what it may cost to download. If the first
// screen comes near its limit, move something that it doesn't need into a part
// (see apps/web/src/parts.rs) instead of raising this.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync } from "node:zlib";

const assets = join(process.argv[2], "assets");
const left = new Set(readdirSync(assets).filter((name) => /\.(wasm|ttf)$/.test(name)));

// Each file counts for the first line that it matches.
const limits = [
  ["First screen, Wasm", /^app\..*\.wasm$/, 550_000],
  ["Guest page, Wasm", /^guest\..*\.wasm$/, 60_000],
  ["Guest page, later: the call", /^guest-part-/, 60_000],
  ["Fonts", /\.ttf$/, 120_000],
  ["Later: sign-in", /^part-sign_in\./, 30_000],
  ["Later: people and invites", /^part-people\./, 33_000],
  ["Later: settings", /^part-settings\./, 43_000],
  ["Later: administration", /^part-admin\./, 65_000],
  ["Later: calls", /^part-calls\./, 40_000],
  ["With the first call: its engine", /^part-call\./, 38_000],
  ["With the first call: its stage", /^part-stage\./, 18_000],
  // 60 kB of it are what the calls and their stage have in common, which is loaded
  // with the calls.
  ["Later: what these share", /^part-chunk_/, 110_000],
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
