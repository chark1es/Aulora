// Merges every job's results into one table.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, gzipSync } from "node:zlib";

const [results, dist] = process.argv.slice(2);
const checks = new Map();
const measures = new Map();
const columns = new Set();
for (const name of readdirSync(results).filter((f) => f.endsWith(".json")).sort()) {
  // <renderer>-<os>-<browser>.json
  const [renderer, os] = name.split("-");
  const visit = (suite) => {
    for (const spec of suite.specs ?? []) {
      for (const run of spec.tests) {
        const column = `${renderer} ${run.projectName} ${os}`;
        columns.add(column);
        const last = run.results.at(-1);
        const row = checks.get(spec.title) ?? checks.set(spec.title, new Map()).get(spec.title);
        const mark = { passed: "pass", skipped: "–" }[last?.status] ?? "FAIL";
        row.set(column, mark);
        if (mark === "FAIL") {
          const why = (last?.error?.message ?? "no result").replace(/\u001b\[[0-9;]*m/g, "");
          console.log(`${column} | ${spec.title} | ${why.split("\n").slice(0, 6).join(" ").slice(0, 700)}`);
        }
        for (const note of run.annotations.concat(last?.annotations ?? [])) {
          if (!note.type.startsWith("measure:")) continue;
          const key = note.type.slice(8);
          const values = measures.get(key) ?? measures.set(key, new Map()).get(key);
          values.set(column, note.description);
        }
      }
    }
    for (const inner of suite.suites ?? []) visit(inner);
  };
  for (const suite of JSON.parse(readFileSync(join(results, name))).suites) visit(suite);
}
const list = [...columns].sort();
const table = (rows) => {
  console.log(`| | ${list.join(" | ")} |\n|---|${list.map(() => "---").join("|")}|`);
  for (const [name, row] of rows) {
    console.log(`| ${name} | ${list.map((c) => row.get(c) ?? "").join(" | ")} |`);
  }
  console.log();
};
console.log();
table(checks);
table(measures);
console.log("| renderer | file | bytes | gzip | brotli |\n|---|---|---|---|---|");
for (const renderer of readdirSync(dist)) {
  for (const file of readdirSync(join(dist, renderer), { recursive: true }).sort()) {
    const path = join(dist, renderer, file);
    if (!statSync(path).isFile()) continue;
    const body = readFileSync(path);
    const sizes = [body, gzipSync(body, { level: 9 }), brotliCompressSync(body)];
    console.log(`| ${renderer} | ${file} | ${sizes.map((s) => s.length).join(" | ")} |`);
  }
}
