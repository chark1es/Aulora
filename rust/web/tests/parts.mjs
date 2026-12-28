// Fails if a part of the client can't be loaded, because the file for the first
// screen doesn't offer what the part takes from it. No browser is needed.
// usage: parts.mjs <built client>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const assets = join(process.argv[2], "assets");
const files = readdirSync(assets).filter((name) => name.endsWith(".wasm"));
const read = (name) => new WebAssembly.Module(readFileSync(join(assets, name)));
const missing = [];
let count = 0;
// The client and the guest page are two programs.
for (const [first, later] of [
  ["app.", "part-"],
  ["guest.", "guest-part-"],
]) {
  const main = files.find((name) => name.startsWith(first));
  const offered = new Set(
    WebAssembly.Module.exports(read(main)).map(({ name, kind }) => `${name} (${kind})`),
  );
  const parts = files.filter((name) => name.startsWith(later));
  for (const part of parts) {
    for (const { name, kind } of WebAssembly.Module.imports(read(part))) {
      if (!offered.has(`${name} (${kind})`)) missing.push(`${part} needs ${name} (${kind})`);
    }
  }
  if (parts.length === 0) missing.push(`${main} has no parts`);
  count += parts.length;
}
for (const line of missing) console.error(line);
console.log(`${count} parts, ${missing.length} problems`);
process.exitCode = missing.length ? 1 : 0;
