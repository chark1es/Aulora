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
