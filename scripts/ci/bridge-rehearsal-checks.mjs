/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the operator's own rehearsal directory. */
// Compares exports with what the bridge rehearsal did. No server is involved,
// so bridge-rehearsal.test.mjs covers these with synthetic archives.

import { createHash, createHmac } from "node:crypto";
import { openZip } from "../../infra/docker/backup/zip-reader.mjs";

const AUTH = "_components/betterAuth/";
const DOCUMENTS = "/documents.jsonl";
/** A session check may write these on a frozen server, and `_tables` holds internal ids. */
const NOT_COMPARED = new Set([`${AUTH}session`, `${AUTH}jwks`, "_tables"]);

/** RFC 6238 code for the current 30 seconds, as an authenticator app shows it. */
export function totp(secret, now = Date.now()) {
  let bits = "";
  for (const character of secret.replace(/=+$/, "").toUpperCase()) {
    bits += "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(character).toString(2).padStart(5, "0");
  }
  const key = Buffer.from((bits.match(/.{8}/g) ?? []).map((byte) => Number.parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(now / 30_000)));
  const digest = createHmac("sha1", key).update(counter).digest();
  const value = digest.readUInt32BE((digest.at(-1) ?? 0) & 15) & 0x7fffffff;
  return String(value % 1_000_000).padStart(6, "0");
}

/** Rows of every table in a snapshot, by table name. */
export async function readTables(path) {
  const zip = await openZip(path);
  try {
    const tables = new Map();
    for (const entry of zip.entries.values()) {
      if (!entry.name.endsWith(DOCUMENTS)) continue;
      const chunks = [];
      for await (const chunk of zip.read(entry)) chunks.push(chunk);
      const lines = Buffer.concat(chunks).toString("utf8").split("\n");
      tables.set(
        entry.name.slice(0, -DOCUMENTS.length),
        lines.filter((line) => line.trim().length > 0),
      );
    }
    return tables;
  } finally {
    await zip.close();
  }
}

function digest(lines) {
  return createHash("sha256")
    .update([...lines].sort().join("\n"))
    .digest("hex");
}

/** Names every table whose rows differ between two snapshots, in any order. */
export function differentTables(before, after) {
  const names = new Set([...before.keys(), ...after.keys()]);
  return [...names]
    .filter((name) => !NOT_COMPARED.has(name))
    .filter((name) => digest(before.get(name) ?? []) !== digest(after.get(name) ?? []))
    .sort()
    .map((name) => {
      const count = (tables) => (tables.get(name) ?? []).length;
      return `${name}: ${count(before)} rows became ${count(after)}, or their content changed`;
    });
}

function rows(tables, name) {
  return (tables.get(name) ?? []).map((line) => JSON.parse(line));
}

/**
 * Holds every request made around the freeze against the export. Each attempt is
 * `{ kind: "sign-up" | "message", key, outcome: "ok" | "refused" | "error" }`,
 * where `key` is the address or the message id.
 */
export function checkLoad(attempts, tables, frozenAt) {
  const users = new Map(rows(tables, `${AUTH}user`).map((user) => [user.email, user]));
  const signIns = new Set(rows(tables, `${AUTH}account`).map((account) => account.userId));
  const members = new Set(rows(tables, "members").map((member) => member.userId));
  const messages = new Set(rows(tables, "messages").map((message) => message._id));
  const problems = [];
  for (const { kind, key, outcome } of attempts) {
    if (outcome === "error") problems.push(`${kind} ${key} failed with something else`);
    if (kind === "message") {
      if (outcome === "ok" && !messages.has(key)) problems.push(`message ${key} was lost`);
      continue;
    }
    const id = users.get(key)?._id;
    const complete = id !== undefined && signIns.has(id) && members.has(id);
    if (outcome === "ok" && !complete) problems.push(`sign-up ${key} was lost`);
    if (outcome === "refused" && complete) problems.push(`sign-up ${key} was refused but stored`);
  }
  for (const user of users.values()) {
    if (user._creationTime > frozenAt) problems.push(`user ${user.email} is newer than the freeze`);
  }
  const count = (kind, outcome) =>
    attempts.filter((attempt) => attempt.kind === kind && attempt.outcome === outcome).length;
  for (const kind of ["sign-up", "message"]) {
    // Without both, the load did not cross the freeze and proves nothing.
    if (count(kind, "ok") === 0) problems.push(`no ${kind} succeeded before the freeze`);
    if (count(kind, "refused") === 0) problems.push(`no ${kind} was refused after the freeze`);
  }
  return problems;
}

/** Width and height of a PNG, or null for anything else. */
export function pngSize(bytes) {
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  if (bytes.length < 24 || !bytes.subarray(0, 8).equals(signature)) return null;
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
}

/** The report in what `auloractl import --verify --json` printed around it. */
export function reportIn(output) {
  const lines = output.split(/\r?\n/);
  const start = lines.indexOf("{");
  const end = lines.indexOf("}", start);
  if (start === -1 || end === -1) throw new Error("the import printed no report");
  return JSON.parse(lines.slice(start, end + 1).join("\n"));
}

const KINDS = new Map([
  ["rejected", "Rejected rows"],
  ["left", "Leftovers that nobody misses"],
  ["unresolved", "References to something that is gone"],
  ["noted", "Good to know"],
  ["expected", "People for whom something changes as announced"],
  ["changed", "People for whom something changes, and shouldn't"],
  ["difference", "Differences between the export and the database"],
]);

/** What came along, and everything that stayed behind with the reason. */
export function described(report) {
  const lines = ["Table: rows in 1.x, stored, not for this part, left, rejected"];
  for (const table of report.tables.filter(({ rows }) => rows > 0)) {
    const { rows, stored, passed, left, rejected } = table;
    const counts = [rows, stored, passed, left, rejected].join(", ");
    lines.push(`  ${table.table} (${table.feature}): ${counts}`);
  }
  lines.push("Left behind on purpose");
  for (const { table, rows, why } of report.behind) lines.push(`  ${table}: ${rows} rows, ${why}`);
  for (const table of report.unknown) lines.push(`  ${table}: empty, and unknown to 2.0`);
  for (const { feature, table, rows } of report.missing) {
    lines.push(`NOT IMPORTED: ${table}, ${rows} rows (${feature})`);
  }
  for (const [kind, title] of KINDS) {
    const notes = report.notes.filter((note) => note.kind === kind);
    if (notes.length > 0) lines.push(title);
    for (const { table, id, message } of notes) lines.push(`  ${table} ${id}: ${message}`);
  }
  return lines.join("\n");
}

/**
 * Holds the report of an import against what was moved. `expected.bots` ran on the old
 * server, and `expected.pictures` were SVGs. The report has to name each of them.
 */
export function reportProblems(report, expected) {
  const problems = [];
  if (!report.finished || !report.verified) problems.push("the import isn't verified");
  if (!report.rehearsal) problems.push("this import could become a real server");
  for (const { table, feature } of report.missing) {
    problems.push(`${table} wasn't imported (${feature})`);
  }
  for (const { table, feature, rejected } of report.tables) {
    if (rejected > 0) problems.push(`${rejected} rows of ${table} were rejected (${feature})`);
  }
  for (const { kind, table, id, message } of report.notes) {
    if (kind === "changed" || kind === "difference") problems.push(`${table} ${id}: ${message}`);
  }
  const noted = (id, words) =>
    report.notes.some((note) => {
      return note.kind === "noted" && note.id === id && note.message.includes(words);
    });
  for (const id of expected.bots) {
    if (!noted(id, "stands still")) problems.push(`nobody learns that bot ${id} stands still`);
  }
  for (const id of expected.pictures) {
    if (!noted(id, "is a PNG now")) problems.push(`nobody learns that picture ${id} was redrawn`);
  }
  return problems;
}
