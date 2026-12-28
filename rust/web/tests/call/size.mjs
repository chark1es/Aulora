// What a browser downloads for the engine, and for what finds a person, and their limits.
// usage: size.mjs <built engine alone> <folder with cover.wasm>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

// As a program of its own, with an allocator and all. In the client it shares
// those with the other parts. It was 66,863 before calls could share a screen in VP9, take
// noise out by a network, make a camera smaller on a poor connection, and cover a room. The
// last is a part of its own and isn't in here. The others are in the engine, because each of
// them changes how it sends. Not measured without the last yet: with it, it was 77,505.
const LIMIT = 73_000;
/** Of the program that finds a person, about 3 % above what it measures. 190,614 of it are
 * the weights. */
const COVER = 211_000;
const [dist, beside] = process.argv.slice(2);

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

const compressed = (bytes) =>
  brotliCompressSync(bytes, {
    params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: bytes.length },
  }).length;

let total = 0;
const lines = ["### The call engine", "", "| File | Bytes | Brotli |", "| --- | --- | --- |"];
for (const file of readdirSync(dist).sort()) {
  const whole = readFileSync(join(dist, file));
  const bytes = file.endsWith(".wasm") ? shipped(whole) : whole;
  const small = compressed(bytes);
  total += small;
  lines.push(`| ${file} | ${bytes.length} | ${small} |`);
}
lines.push(`| **All, of ${LIMIT}** | | **${total}** |`, "");
const cover = compressed(shipped(readFileSync(join(beside, "cover.wasm"))));
lines.push(`What finds a person has ${cover} bytes of ${COVER}.`, "");
console.log(lines.join("\n"));
if (cover > COVER) {
  console.error(`What finds a person has ${cover} bytes of ${COVER}.`);
  process.exitCode = 1;
}
if (total === 0 || total > LIMIT) {
  console.error(`The engine has ${total} bytes of ${LIMIT}.`);
  process.exit(1);
}
