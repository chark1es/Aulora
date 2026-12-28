// Puts the web client together for the proxy, and refuses one that isn't whole.
// usage: pack.mjs <what build.sh made> <licences> <output>
//
// The output is laid over the image: /srv/aulora is what nginx serves, and headers.json
// stays beside it, for the tests. Every asset gets a copy in Brotli and one in gzip,
// because nginx can't make the first and would make the second again for each visitor.
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

const [from, licences, to] = process.argv.slice(2);
const served = join(to, "srv/aulora");
const fail = (why) => {
  console.error(`the web client isn't whole: ${why}`);
  process.exit(1);
};

const files = readdirSync(from);
const whole = ["index.html", "guest.html", "licences.html", "sw.js", "manifest.webmanifest", "icon.svg", "headers.json"];
for (const file of whole) {
  if (!files.includes(file)) fail(`it has no ${file}`);
}
const assets = readdirSync(join(from, "assets"));
for (const page of ["index.html", "guest.html"]) {
  const text = readFileSync(join(from, page), "utf8");
  const wanted = [...text.matchAll(/\/assets\/([^"]+)/g)].map(([, name]) => name);
  if (!wanted.some((name) => /-boot\.[0-9a-f]{16}\.js$/.test(name))) fail(`${page} starts no program`);
  const missing = wanted.filter((name) => !assets.includes(name));
  if (missing.length) fail(`${page} asks for ${missing.join(", ")}`);
}
if (!assets.some((name) => name.startsWith("part-"))) fail("it isn't cut into parts");

mkdirSync(served, { recursive: true });
cpSync(from, served, { recursive: true, filter: (path) => !path.endsWith("headers.json") });
writeFileSync(join(to, "srv/headers.json"), readFileSync(join(from, "headers.json")));
mkdirSync(join(to, "licenses"), { recursive: true });
writeFileSync(join(to, "licenses/web-client.txt"), readFileSync(licences));

let plain = 0;
let packed = 0;
for (const name of assets) {
  const body = readFileSync(join(from, "assets", name));
  const brotli = brotliCompressSync(body, {
    params: {
      [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
      [constants.BROTLI_PARAM_SIZE_HINT]: body.length,
    },
  });
  writeFileSync(join(served, "assets", `${name}.br`), brotli);
  writeFileSync(join(served, "assets", `${name}.gz`), gzipSync(body, { level: 9 }));
  plain += body.length;
  packed += brotli.length;
}
console.log(`${assets.length} assets, ${plain} bytes, and ${packed} in Brotli`);
