// What a browser downloads for the engine, and its limit.
// usage: size.mjs <built engine>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

const LIMIT = 60_000;
const [dist] = process.argv.slice(2);
let total = 0;
const lines = ["### The call engine", "", "| File | Bytes | Brotli |", "| --- | --- | --- |"];
for (const file of readdirSync(dist).sort()) {
  const bytes = readFileSync(join(dist, file));
  const small = brotliCompressSync(bytes, {
    params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length },
  }).length;
  total += small;
  lines.push(`| ${file} | ${bytes.length} | ${small} |`);
}
lines.push(`| **All, of ${LIMIT}** | | **${total}** |`, "");
console.log(lines.join("\n"));
if (total === 0 || total > LIMIT) {
  console.error(`The engine has ${total} bytes of ${LIMIT}.`);
  process.exit(1);
}
