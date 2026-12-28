// What a browser downloads for the engine, and its limit.
// usage: size.mjs <built engine>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

// As a program of its own, with an allocator and all. In the client it shares
// those with the other parts.
const LIMIT = 68_000;
const [dist] = process.argv.slice(2);

/** Without the notes that the bundler also leaves out of what it ships. */
function shipped(wasm) {
  const parts = [wasm.subarray(0, 8)];
  for (let at = 8; at < wasm.length; ) {
    let [end, length, shift] = [at + 1, 0, 0];
    for (let byte = 128; byte > 127; shift += 7) {
      byte = wasm[end++];
      length += (byte & 127) * 2 ** shift;
    }
    // Kind 0 is a custom section.
    if (wasm[at] !== 0) parts.push(wasm.subarray(at, end + length));
    at = end + length;
  }
  return Buffer.concat(parts);
}

let total = 0;
const lines = ["### The call engine", "", "| File | Bytes | Brotli |", "| --- | --- | --- |"];
for (const file of readdirSync(dist).sort()) {
  const whole = readFileSync(join(dist, file));
  const bytes = file.endsWith(".wasm") ? shipped(whole) : whole;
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
