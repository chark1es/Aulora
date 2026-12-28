// Fails when a page has grown past what it may cost to download. If the client
// comes near its limit, load a part of it later instead of raising this.
//
// The client's limit is only a ceiling against growth for now. The target is
// 550,000 bytes for the first screen. Splitting the client lowers the limit to
// that.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync } from "node:zlib";

const assets = join(process.argv[2], "assets");
const files = readdirSync(assets);
const size = (pattern) =>
  files
    .filter((name) => pattern.test(name))
    .reduce((sum, name) => sum + brotliCompressSync(readFileSync(join(assets, name))).length, 0);

const limits = [
  ["Signed-in client, Wasm", /^(?!guest).*\.wasm$/, 800_000, 550_000],
  ["Guest page, Wasm", /^guest.*\.wasm$/, 60_000],
  ["Fonts", /\.ttf$/, 120_000],
];
console.log("| part | brotli | limit | target |\n|---|---|---|---|");
let over = false;
for (const [name, pattern, limit, target = limit] of limits) {
  const bytes = size(pattern);
  // Nothing found means that the names changed, and not that it is small.
  over ||= bytes > limit || bytes === 0;
  console.log(`| ${name} | ${bytes} | ${limit} | ${target} |`);
}
if (over) {
  console.error("over the budget");
  process.exitCode = 1;
}
