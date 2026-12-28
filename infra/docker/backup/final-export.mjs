// Builds and verifies the manifest of the final 1.x export. The contract is
// docs/rust-redesign/bridge-export.md; change both together.
//
// Nothing here talks to a server. `bridge.mjs` gathers the live facts and the
// tests feed synthetic archives.

import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { basename, join } from "node:path";
import { openZip } from "./zip-reader.mjs";

export const FORMAT = "aulora-bridge-export";
export const FORMAT_VERSION = 1;
export const SNAPSHOT = "convex.zip";
export const DATABASE_DUMP = "postgres.dump";
export const AUTH = "_components/betterAuth/";

const DOCUMENTS = "/documents.jsonl";
const ENVELOPE = /aulora-sse-v1\.([^."\\]+)\./g;
/** Columns that name a stored object, by table. */
const STORAGE_REFERENCES = {
  files: ["storageId", "thumbnailStorageId"],
  members: ["avatarStorageId"],
  server: ["logoStorageId"],
};

/** Raised with every problem found, so an operator can fix them in one pass. */
export class ExportError extends Error {
  constructor(problems) {
    super(problems.join("\n"));
    this.name = "ExportError";
    this.problems = problems;
  }
}

export async function fileDigest(path) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return { bytes: (await stat(path)).size, sha256: hash.digest("hex") };
}

/** Streams one JSONL entry: `visit` gets each row, the digest covers the raw bytes. */
async function readRows(zip, entry, visit) {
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

function increment(counts, key, by = 1) {
  counts.set(key, (counts.get(key) ?? 0) + by);
}

function sortedObject(map) {
  return Object.fromEntries([...map].sort(([left], [right]) => (left < right ? -1 : 1)));
}

/** Reads the whole snapshot once and returns what the manifest records about it. */
export async function inspectSnapshot(path) {
  const zip = await openZip(path);
  const problems = [];
  const tables = new Map();
  const envelopes = new Map();
  const fileKeys = new Map();
  const stored = new Map();
  const references = [];
  const users = new Set();
  const accounts = [];
  const freezes = [];
  const heldJobs = new Map();
  const listed = new Set();
  let factors = 0;
  let owners = [];

  const visitors = {
    _tables: (row) => listed.add(row.name),
    _storage: (row) => {
      stored.set(row._id, {
        size: row.size,
        sha256: Buffer.from(row.sha256, "base64").toString("hex"),
      });
    },
    bridgeFreeze: (row) => freezes.push({ id: row._id, phase: row.phase, frozenAt: row.frozenAt }),
    bridgeHeldJobs: (row) => increment(heldJobs, row.name),
    server: (row) => {
      owners = row.ownerIds ?? [row.ownerId];
    },
    files: (row) => increment(fileKeys, row.keyVersion),
    [`${AUTH}user`]: (row) => users.add(row._id),
    [`${AUTH}account`]: (row) => accounts.push({ user: row.userId, provider: row.providerId }),
    [`${AUTH}twoFactor`]: () => factors++,
  };

  try {
    const documents = [...zip.entries.values()].filter((entry) => entry.name.endsWith(DOCUMENTS));
    for (const entry of documents) {
      const table = entry.name.slice(0, -DOCUMENTS.length);
      const columns = STORAGE_REFERENCES[table] ?? [];
      const visitor = visitors[table];
      tables.set(
        table,
        await readRows(zip, entry, (text) => {
          for (const match of text.matchAll(ENVELOPE)) increment(envelopes, match[1]);
          if (visitor === undefined && columns.length === 0) return;
          const row = JSON.parse(text);
          visitor?.(row);
          for (const column of columns) {
            if (typeof row[column] === "string") {
              references.push({ table, id: row._id, column, storageId: row[column] });
            }
          }
        }),
      );
    }

    for (const table of listed) {
      if (typeof table === "string" && !table.startsWith("_") && !tables.has(table)) {
        problems.push(`table ${table} is missing from the snapshot`);
      }
    }

    const storage = createHash("sha256");
    const found = new Map();
    for (const entry of zip.entries.values()) {
      if (!entry.name.startsWith("_storage/") || entry.name.endsWith(".jsonl")) continue;
      if (entry.name.endsWith("/")) continue;
      const id = basename(entry.name).split(".")[0];
      const hash = createHash("sha256");
      for await (const chunk of zip.read(entry)) hash.update(chunk);
      found.set(id, { size: entry.size, sha256: hash.digest("hex") });
    }
    let storedBytes = 0;
    for (const [id, expected] of [...stored].sort(([a], [b]) => (a < b ? -1 : 1))) {
      const actual = found.get(id);
      if (actual === undefined) problems.push(`stored object ${id} is missing from the snapshot`);
      else if (actual.size !== expected.size || actual.sha256 !== expected.sha256) {
        problems.push(`stored object ${id} does not match its recorded size and digest`);
      }
      storage.update(`${id} ${expected.sha256} ${expected.size}\n`);
      storedBytes += expected.size;
    }
    for (const id of found.keys()) {
      if (!stored.has(id)) problems.push(`stored object ${id} has no metadata row`);
    }

    const referenced = new Set(references.map((reference) => reference.storageId));
    return {
      problems,
      freezes,
      heldJobs: sortedObject(heldJobs),
      owners,
      users,
      accounts,
      tables: sortedObject(tables),
      factors,
      envelopes: sortedObject(envelopes),
      fileKeys: sortedObject(fileKeys),
      storage: {
        objects: stored.size,
        bytes: storedBytes,
        sha256: storage.digest("hex"),
        unreferenced: [...stored.keys()].filter((id) => !referenced.has(id)).length,
        missing: references.filter((reference) => !stored.has(reference.storageId)),
      },
    };
  } finally {
    await zip.close();
  }
}

function backfillProblems(readiness) {
  return Object.entries(readiness.backfills)
    .filter(([, complete]) => complete !== true)
    .map(([key]) => `backfill ${key} has not finished`);
}

function freezeProblems(readiness, snapshot) {
  const { freeze } = readiness;
  if (freeze.phase !== "frozen") return ["the server is not frozen"];
  const [row] = snapshot.freezes;
  // The row inside the snapshot proves it was taken during this freeze.
  return snapshot.freezes.length === 1 &&
    row.id === freeze.id &&
    row.phase === "frozen" &&
    row.frozenAt === freeze.frozenAt
    ? []
    : ["the snapshot was not taken during this freeze"];
}

function identityProblems(snapshot) {
  const problems = [];
  if (snapshot.tables[`${AUTH}user`] === undefined) {
    problems.push("the snapshot has no Better Auth data");
    return problems;
  }
  if (snapshot.owners.length === 0) problems.push("the workspace has no owner");
  for (const owner of snapshot.owners) {
    if (!snapshot.users.has(owner)) problems.push(`owner ${owner} has no account`);
  }
  return problems;
}

function keyProblems(readiness, snapshot) {
  const known = new Set(readiness.encryption.registered.map((key) => key.keyVersion));
  return Object.keys({ ...snapshot.envelopes, ...snapshot.fileKeys })
    .filter((version) => !known.has(version))
    .map((version) => `content uses key version ${version}, which is not registered`);
}

function sourceProblems(source) {
  const problems = [];
  if (!/^\d+\.\d+\.\d+$/.test(source.version)) problems.push("the source version is unknown");
  if (source.imageVersion !== source.version) {
    problems.push(`the backup image is ${source.imageVersion}, the server runs ${source.version}`);
  }
  if (!source.released && !source.allowUnreleased) {
    problems.push("the backup image is not a release build; the 2.0 importer would refuse it");
  }
  if (!/@sha256:[0-9a-f]{64}$/.test(source.engine ?? "")) problems.push("the engine is unknown");
  return problems;
}

function refusedJobs(jobs) {
  const counts = new Map();
  for (const job of jobs) if (job.state === "failed") increment(counts, job.name);
  return sortedObject(counts);
}

/**
 * Builds the manifest for `directory`, or throws an `ExportError` naming every
 * reason the export is not authoritative.
 */
export async function buildManifest(directory, facts) {
  const { readiness, source, providers, jobs, objectStore, acceptMissing = false } = facts;
  const snapshot = await inspectSnapshot(join(directory, SNAPSHOT));
  const { missing } = snapshot.storage;
  const problems = [
    ...sourceProblems(source),
    ...backfillProblems(readiness),
    ...freezeProblems(readiness, snapshot),
    ...identityProblems(snapshot),
    ...keyProblems(readiness, snapshot),
    ...snapshot.problems,
    ...(acceptMissing
      ? []
      : missing.map((item) => `${item.table} ${item.id} refers to a missing stored object`)),
    ...jobs
      .filter((job) => job.state === "pending" || job.state === "inProgress")
      .map((job) => `job ${job.name} is still scheduled`),
  ];
  if (problems.length > 0) throw new ExportError(problems);

  const tables = { ...snapshot.tables };
  // An app table Convex has not created yet has no entry. Record it as empty, so
  // the importer can require every table by name.
  for (const table of readiness.tables) {
    tables[table] ??= { rows: 0, bytes: 0, sha256: createHash("sha256").digest("hex") };
  }
  const providerCounts = new Map();
  for (const account of snapshot.accounts) increment(providerCounts, account.provider);
  const versions = new Set([...Object.keys(snapshot.envelopes), ...Object.keys(snapshot.fileKeys)]);

  return {
    format: FORMAT,
    formatVersion: FORMAT_VERSION,
    createdAt: facts.createdAt,
    source: {
      version: source.version,
      revision: source.revision,
      released: source.released,
      apiVersion: readiness.apiVersion,
      engine: source.engine,
      engineReported: source.engineReported,
      dependencies: source.dependencies,
    },
    freeze: {
      id: readiness.freeze.id,
      drainingAt: readiness.freeze.drainingAt,
      frozenAt: readiness.freeze.frozenAt,
    },
    migrations: { ...readiness.migrations, backfills: readiness.backfills },
    encryption: {
      algorithm: "AES-256-GCM",
      ...readiness.encryption,
      used: [...versions].sort().map((keyVersion) => ({
        keyVersion,
        envelopes: snapshot.envelopes[keyVersion] ?? 0,
        files: snapshot.fileKeys[keyVersion] ?? 0,
      })),
      keyMaterialIncluded: false,
      requiredSecrets: [
        readiness.encryption.provider === "local" ? "AULORA_ENCRYPTION_KEY" : "AULORA_KEK_WRAPPED",
        ...(snapshot.factors > 0 ? ["BETTER_AUTH_SECRET"] : []),
      ],
    },
    identity: {
      users: snapshot.users.size,
      owners: snapshot.owners,
      twoFactor: snapshot.factors,
      accounts: sortedObject(providerCounts),
      orphanedAccounts: snapshot.accounts.filter((account) => !snapshot.users.has(account.user))
        .length,
      providers,
    },
    artifacts: {
      snapshot: { file: SNAPSHOT, ...(await fileDigest(join(directory, SNAPSHOT))) },
      postgres: { file: DATABASE_DUMP, ...(await fileDigest(join(directory, DATABASE_DUMP))) },
    },
    tables: Object.fromEntries(Object.entries(tables).sort(([a], [b]) => (a < b ? -1 : 1))),
    storage: snapshot.storage,
    externalObjects: [],
    objectStore,
    jobs: { held: snapshot.heldJobs, refused: refusedJobs(jobs) },
  };
}

/** Re-reads the artifacts and throws unless they match the manifest beside them. */
export async function verifyExport(directory) {
  const text = await readFile(join(directory, "manifest.json"));
  const manifest = JSON.parse(text.toString("utf8"));
  const problems = [];
  const recorded = (await readFile(join(directory, "manifest.sha256"), "utf8")).split(/\s/)[0];
  const digest = createHash("sha256").update(text).digest("hex");
  if (recorded !== digest) problems.push("the manifest does not match manifest.sha256");
  if (manifest.format !== FORMAT || manifest.formatVersion !== FORMAT_VERSION) {
    throw new ExportError([...problems, "this is not a supported Aulora export"]);
  }
  for (const artifact of Object.values(manifest.artifacts)) {
    const actual = await fileDigest(join(directory, basename(artifact.file)));
    if (actual.sha256 !== artifact.sha256 || actual.bytes !== artifact.bytes) {
      problems.push(`${artifact.file} does not match the manifest`);
    }
  }
  const snapshot = await inspectSnapshot(join(directory, SNAPSHOT));
  problems.push(...snapshot.problems);
  for (const [table, expected] of Object.entries(manifest.tables)) {
    const actual = snapshot.tables[table];
    if (actual === undefined ? expected.rows !== 0 : actual.sha256 !== expected.sha256) {
      problems.push(`table ${table} does not match the manifest`);
    }
  }
  for (const table of Object.keys(snapshot.tables)) {
    if (manifest.tables[table] === undefined) problems.push(`table ${table} is not in the manifest`);
  }
  if (snapshot.storage.sha256 !== manifest.storage.sha256) {
    problems.push("the stored files do not match the manifest");
  }
  if (problems.length > 0) throw new ExportError(problems);
  return { manifest, sha256: digest };
}
