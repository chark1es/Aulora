// Fails when a page has grown past what it may cost to download. If the client
// comes near its limit, load a part of it later instead of raising this.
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
  ["Signed-in client, Wasm", /^(?!guest).*\.wasm$/, 400_000],
  ["Guest page, Wasm", /^guest.*\.wasm$/, 60_000],
  ["Fonts", /\.ttf$/, 120_000],
];
console.log("| part | brotli | limit |\n|---|---|---|");
let over = false;
for (const [name, pattern, limit] of limits) {
  const bytes = size(pattern);
  // Nothing found means that the names changed, and not that it is small.
  over ||= bytes > limit || bytes === 0;
  console.log(`| ${name} | ${bytes} | ${limit} |`);
}
if (over) {
  console.error("over the budget");
  process.exitCode = 1;
}
