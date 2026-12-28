/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout or a temp fixture, joined from fixed names, never request data. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decodeEnvValue } from "../../update/env-value.mjs";

// The installer writes .env and reads it again, and the updater reads it too.
// ../../update/test/compose-versions.sh checks that Docker Compose reads the
// same values.

const HELPERS = fileURLToPath(new URL("../../helpers.sh", import.meta.url));
const skip = process.platform === "win32" ? "run these tests on Linux or macOS" : false;

const VALUES = [
  "plain-words_1.2",
  "https://chat.example.test:8443/a?b=c",
  "correct horse battery staple",
  "  spaces at both ends  ",
  `costs $5, $HOME, \${PATH} and $$`,
  "a #tag and#tag",
  "it's \"quoted\" and ''",
  "a backslash at the end\\",
  'pairs \\\\ then \\n \\" \\$x',
  '"\'#starts oddly',
  "Grüße 日本 ✓",
  "",
];

function shell(t, script, args, file = null) {
  const dir = mkdtempSync(join(tmpdir(), "aulora-env-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const path = join(dir, ".env");
  if (file !== null) writeFileSync(path, file);
  const all = ["-euc", `. "$1"; file="$2"; shift 2; ${script}`, "env", HELPERS, path, ...args];
  const result = spawnSync("bash", all, { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  return { printed: result.stdout, file: () => readFileSync(path, "utf8") };
}

test("a written value reads back as it was typed", { skip }, (t) => {
  for (const value of VALUES) {
    const set = 'env_set WORDS "$1" "$file"; env_get WORDS "$file"';
    const { printed, file } = shell(t, set, [value], "# WORDS=an example\n");
    assert.equal(printed, value);
    const [line, ...rest] = file().split("\n");
    assert.deepEqual(rest, [""], "the example is replaced");
    assert.equal(decodeEnvValue(line.slice("WORDS=".length)), value);
  }
});

test("reads what operators write by hand", { skip }, (t) => {
  const written = new Map([
    ["two words # a comment", "two words"],
    ["'single $NAME \\n'", "single $NAME \\n"],
    ["'it\\'s'", "it's"],
    ['"double" # a comment', "double"],
    ["a$$b ", "a$b"],
  ]);
  for (const [text, value] of written) {
    assert.equal(decodeEnvValue(text), value);
    const { printed } = shell(t, 'env_get WORDS "$file"', [], `WORDS=first\nexport WORDS=${text}\n`);
    assert.equal(printed, value);
  }
});

test("replaces an active line and leaves its example alone", { skip }, (t) => {
  const before = "# WORDS=an example\nOTHER=1\nWORDS=old\n";
  const { file } = shell(t, 'env_set WORDS new "$file"; env_set MISSING 2 "$file"', [], before);
  assert.equal(file(), "# WORDS=an example\nOTHER=1\nWORDS=new\nMISSING=2\n");
});
