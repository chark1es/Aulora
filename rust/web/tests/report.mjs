// Prints one browser's measurements, and the size of the real client's files.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";

const [results, dist] = process.argv.slice(2);
const rows = [];
const visit = (suite) => {
  for (const spec of suite.specs ?? []) {
    for (const run of spec.tests) {
      const last = run.results.at(-1);
      const notes = [...(run.annotations ?? []), ...(last?.annotations ?? [])];
      for (const note of notes.filter((n) => n.type.startsWith("measure:"))) {
        rows.push(`| ${run.projectName} | ${note.type.slice(8)} | ${note.description} |`);
      }
    }
  }
  for (const inner of suite.suites ?? []) visit(inner);
};
for (const file of readdirSync(results).filter((name) => name.endsWith(".json"))) {
  for (const suite of JSON.parse(readFileSync(join(results, file))).suites) visit(suite);
}
console.log("| browser | measure | value |\n|---|---|---|");
console.log([...new Set(rows)].join("\n"));
console.log("\n| file | bytes | gzip | brotli |\n|---|---|---|---|");
for (const file of readdirSync(dist, { recursive: true }).sort()) {
  const path = join(dist, file);
  if (!statSync(path).isFile()) continue;
  const body = readFileSync(path);
  const sizes = [body, gzipSync(body, { level: 9 }), brotliCompressSync(body)];
  console.log(`| ${file} | ${sizes.map((s) => s.length).join(" | ")} |`);
}
