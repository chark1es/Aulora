// Fails if a part of the client can't be loaded, because the file for the first
// screen doesn't offer what the part takes from it. No browser is needed.
// usage: parts.mjs <built client>
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const assets = join(process.argv[2], "assets");
const files = readdirSync(assets).filter((name) => name.endsWith(".wasm"));
const read = (name) => new WebAssembly.Module(readFileSync(join(assets, name)));
const main = files.find((name) => name.startsWith("app."));
const offered = new Set(
  WebAssembly.Module.exports(read(main)).map(({ name, kind }) => `${name} (${kind})`),
);
const parts = files.filter((name) => name.startsWith("part-"));
const missing = parts.flatMap((part) =>
  WebAssembly.Module.imports(read(part))
    .map(({ name, kind }) => `${name} (${kind})`)
    .filter((wanted) => !offered.has(wanted))
    .map((wanted) => `${part} needs ${wanted}`),
);
if (parts.length === 0) missing.push("there are no parts");
for (const line of missing) console.error(line);
console.log(`${parts.length} parts, ${missing.length} problems`);
process.exitCode = missing.length ? 1 : 0;
