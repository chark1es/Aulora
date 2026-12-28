/* eslint-disable security/detect-non-literal-fs-filename -- The operator names the export directory; file names inside it are fixed. */
// Reads a Convex snapshot once and reports what the final export must record
// about it. Archive names are data, so they only ever key a Map.

import { createHash } from "node:crypto";
import { basename } from "node:path";
import { openZip } from "./zip-reader.mjs";

export const AUTH = "_components/betterAuth/";

const DOCUMENTS = "/documents.jsonl";
const STORAGE = "_storage/";
/** A session check may still write these on a frozen server; neither is imported. */
const WRITTEN_WHILE_FROZEN = new Set([`${AUTH}session`, `${AUTH}jwks`]);
const ENVELOPE = /aulora-sse-v1\.([^."\\]+)\./g;

export function increment(counts, key) {
  counts.set(key, (counts.get(key) ?? 0) + 1);
}

function byKey([left], [right]) {
  return left < right ? -1 : 1;
}

/** A plain object with sorted keys, for the manifest. */
export function sortedObject(entries) {
  return Object.fromEntries([...entries].sort(byKey));
}

/** Streams one JSONL entry: `visit` gets each line, the digest covers the raw bytes. */
async function readLines(zip, entry, visit) {
  const hash = createHash("sha256");
  let rows = 0;
  let rest = Buffer.alloc(0);
  const line = (bytes) => {
    const text = bytes.toString("utf8");
    if (text.trim().length === 0) return;
    rows++;
    visit(text);
  };
  for await (const chunk of zip.read(entry)) {
    hash.update(chunk);
    const buffer = rest.length === 0 ? chunk : Buffer.concat([rest, chunk]);
    let start = 0;
    for (let end = buffer.indexOf(10); end !== -1; end = buffer.indexOf(10, start)) {
      line(buffer.subarray(start, end));
      start = end + 1;
    }
    rest = buffer.subarray(start);
  }
  line(rest);
  return { rows, bytes: entry.size, sha256: hash.digest("hex") };
}

/** The latest time a row says it was created or changed, or 0. */
function latestTime(row) {
  return Math.max(
    0,
    ...[row._creationTime, row.createdAt, row.updatedAt].filter((time) => Number.isFinite(time)),
  );
}

/** Collects the facts row by row, so no table is ever held in memory. */
class Snapshot {
  problems = [];
  /** Row count, size and digest by table name. */
  tables = new Map();
  /** Sealed values and sealed files by key version. */
  envelopes = new Map();
  fileKeys = new Map();
  heldJobs = new Map();
  freezes = [];
  owners = [];
  users = new Set();
  accounts = [];
  factors = 0;
  /** Latest row time by Better Auth table, to find a write after the freeze. */
  authTimes = new Map();
  members = new Set();
  bots = new Set();
  stored = new Map();
  references = [];
  listed = new Set();

  visitors = new Map([
    ["_tables", (row) => this.listed.add(row.name)],
    [
      "_storage",
      (row) =>
        this.stored.set(row._id, {
          size: row.size,
          sha256: Buffer.from(row.sha256, "base64").toString("hex"),
        }),
    ],
    [
      "bridgeFreeze",
      (row) => this.freezes.push({ id: row._id, phase: row.phase, frozenAt: row.frozenAt }),
    ],
    ["bridgeHeldJobs", (row) => increment(this.heldJobs, row.name)],
    [
      "server",
      (row) => {
        this.owners = row.ownerIds ?? [row.ownerId];
        this.refer("server", row, "logoStorageId", row.logoStorageId);
      },
    ],
    [
      "members",
      (row) => {
        this.members.add(row.userId);
        this.refer("members", row, "avatarStorageId", row.avatarStorageId);
      },
    ],
    ["bots", (row) => this.bots.add(row.userId)],
    [
      "files",
      (row) => {
        increment(this.fileKeys, row.keyVersion);
        this.refer("files", row, "storageId", row.storageId);
        this.refer("files", row, "thumbnailStorageId", row.thumbnailStorageId);
      },
    ],
    [`${AUTH}user`, (row) => this.users.add(row._id)],
    [
      `${AUTH}account`,
      (row) => this.accounts.push({ user: row.userId, provider: row.providerId }),
    ],
    [`${AUTH}twoFactor`, () => this.factors++],
  ]);

  refer(table, row, column, storageId) {
    if (typeof storageId === "string") {
      this.references.push({ table, id: row._id, column, storageId });
    }
  }

  async readTables(zip) {
    for (const entry of zip.entries.values()) {
      if (!entry.name.endsWith(DOCUMENTS)) continue;
      const table = entry.name.slice(0, -DOCUMENTS.length);
      const visitor = this.visitors.get(table);
      const timed = table.startsWith(AUTH) && !WRITTEN_WHILE_FROZEN.has(table);
      const read = await readLines(zip, entry, (text) => {
        for (const match of text.matchAll(ENVELOPE)) increment(this.envelopes, match[1]);
        if (visitor === undefined && !timed) return;
        const row = JSON.parse(text);
        visitor?.(row);
        if (timed) {
          this.authTimes.set(table, Math.max(this.authTimes.get(table) ?? 0, latestTime(row)));
        }
      });
      this.tables.set(table, read);
    }
    for (const table of this.listed) {
      if (typeof table === "string" && !table.startsWith("_") && !this.tables.has(table)) {
        this.problems.push(`table ${table} is missing from the snapshot`);
      }
    }
  }

  /** Hashes every stored file and compares it with its metadata row. */
  async readStorage(zip) {
    const found = new Map();
    for (const entry of zip.entries.values()) {
      const { name } = entry;
      if (!name.startsWith(STORAGE) || name.endsWith(".jsonl") || name.endsWith("/")) continue;
      const hash = createHash("sha256");
      for await (const chunk of zip.read(entry)) hash.update(chunk);
      found.set(basename(name).split(".")[0], { size: entry.size, sha256: hash.digest("hex") });
    }
    for (const [id, expected] of this.stored) {
      const actual = found.get(id);
      if (actual === undefined) {
        this.problems.push(`stored object ${id} is missing from the snapshot`);
      } else if (actual.size !== expected.size || actual.sha256 !== expected.sha256) {
        this.problems.push(`stored object ${id} does not match its recorded size and digest`);
      }
    }
    for (const id of found.keys()) {
      if (!this.stored.has(id)) this.problems.push(`stored object ${id} has no metadata row`);
    }
  }

  storage() {
    const hash = createHash("sha256");
    let bytes = 0;
    for (const [id, { size, sha256 }] of [...this.stored].sort(byKey)) {
      hash.update(`${id} ${sha256} ${size}\n`);
      bytes += size;
    }
    const referenced = new Set(this.references.map((reference) => reference.storageId));
    return {
      objects: this.stored.size,
      bytes,
      sha256: hash.digest("hex"),
      unreferenced: [...this.stored.keys()].filter((id) => !referenced.has(id)).length,
      missing: this.references.filter((reference) => !this.stored.has(reference.storageId)),
    };
  }
}

export async function inspectSnapshot(path) {
  const zip = await openZip(path);
  try {
    const snapshot = new Snapshot();
    await snapshot.readTables(zip);
    await snapshot.readStorage(zip);
    return snapshot;
  } finally {
    await zip.close();
  }
}
