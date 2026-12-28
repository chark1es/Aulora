/* eslint-disable security/detect-non-literal-fs-filename -- The operator names the export directory; file names inside it are fixed. */
// Builds and verifies the manifest of the final 1.x export. The contract is
// docs/rust-redesign/bridge-export.md; change both together.
//
// Nothing here talks to a server. `bridge.mjs` gathers the live facts and the
// tests feed synthetic archives.

import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, stat } from "node:fs/promises";
import { basename, join } from "node:path";
import { AUTH, increment, inspectSnapshot, sortedObject } from "./snapshot.mjs";

export const FORMAT = "aulora-bridge-export";
export const FORMAT_VERSION = 1;
export const SNAPSHOT = "convex.zip";
export const DATABASE_DUMP = "postgres.dump";

/** Raised with every problem found, so an operator can fix them in one pass. */
export class ExportError extends Error {
  constructor(problems) {
    super(problems.join("\n"));
    this.name = "ExportError";
    this.problems = problems;
  }
}

function sha256(data) {
  return createHash("sha256").update(data).digest("hex");
}

export async function fileDigest(path) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return { bytes: (await stat(path)).size, sha256: hash.digest("hex") };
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

function backfillProblems(readiness) {
  return Object.entries(readiness.backfills)
    .filter(([, complete]) => complete !== true)
    .map(([key]) => `backfill ${key} has not finished`);
}

function freezeProblems({ freeze }, { freezes }) {
  if (freeze.phase !== "frozen") return ["the server is not frozen"];
  const [row] = freezes;
  // The row inside the snapshot proves it was taken during this freeze.
  return freezes.length === 1 &&
    row.id === freeze.id &&
    row.phase === "frozen" &&
    row.frozenAt === freeze.frozenAt
    ? []
    : ["the snapshot was not taken during this freeze"];
}

/**
 * `authWrites.ts` refuses these writes, so this is a second look at the result.
 * It cannot see a deletion, or a change to a row that records no change time,
 * such as `twoFactor`.
 */
function lateAuthProblems({ freeze }, { authTimes }) {
  return [...authTimes]
    .filter(([, latest]) => latest > freeze.frozenAt)
    .map(
      ([table]) =>
        `${table} has a row written after the freeze; ` +
        'run "bridge unfreeze", then "bridge drain" and "bridge freeze" again',
    );
}

function identityProblems(snapshot) {
  if (!snapshot.tables.has(`${AUTH}user`)) return ["the snapshot has no Better Auth data"];
  if (snapshot.owners.length === 0) return ["the workspace has no owner"];
  return snapshot.owners
    .filter((owner) => !snapshot.users.has(owner))
    .map((owner) => `owner ${owner} has no account`);
}

function usedKeyVersions(snapshot) {
  return [...new Set([...snapshot.envelopes.keys(), ...snapshot.fileKeys.keys()])].sort();
}

function keyProblems(readiness, snapshot) {
  const known = new Set(readiness.encryption.registered.map((key) => key.keyVersion));
  return usedKeyVersions(snapshot)
    .filter((version) => !known.has(version))
    .map((version) => `content uses key version ${version}, which is not registered`);
}

function storageProblems({ missing }, acceptMissing) {
  return acceptMissing
    ? []
    : missing.map((item) => `${item.table} ${item.id} refers to a missing stored object`);
}

function jobProblems(jobs) {
  return jobs
    .filter((job) => job.state !== "failed")
    .map((job) => `job ${job.name} is still scheduled`);
}

function tableSection(readiness, snapshot) {
  const tables = new Map(snapshot.tables);
  // An app table Convex has not created yet has no entry. Record it as empty, so
  // the importer can require every table by name.
  for (const table of readiness.tables) {
    if (!tables.has(table)) tables.set(table, { rows: 0, bytes: 0, sha256: sha256("") });
  }
  return sortedObject(tables);
}

function encryptionSection(readiness, snapshot) {
  const { encryption } = readiness;
  return {
    algorithm: "AES-256-GCM",
    ...encryption,
    used: usedKeyVersions(snapshot).map((keyVersion) => ({
      keyVersion,
      envelopes: snapshot.envelopes.get(keyVersion) ?? 0,
      files: snapshot.fileKeys.get(keyVersion) ?? 0,
    })),
    keyMaterialIncluded: false,
    requiredSecrets: [
      encryption.provider === "local" ? "AULORA_ENCRYPTION_KEY" : "AULORA_KEK_WRAPPED",
      ...(snapshot.factors > 0 ? ["BETTER_AUTH_SECRET"] : []),
    ],
  };
}

function identitySection(snapshot, providers) {
  const accounts = new Map();
  for (const { provider } of snapshot.accounts) increment(accounts, provider);
  const signIns = new Set(snapshot.accounts.map(({ user }) => user));
  const known = new Set([...snapshot.users, ...snapshot.bots]);
  return {
    users: snapshot.users.size,
    owners: snapshot.owners,
    twoFactor: snapshot.factors,
    accounts: sortedObject(accounts),
    // An interrupted sign-up or account deletion leaves one of these behind.
    usersWithoutSignIn: [...snapshot.users].filter((user) => !signIns.has(user)).length,
    membersWithoutUser: [...snapshot.members].filter((user) => !known.has(user)).length,
    orphanedAccounts: snapshot.accounts.filter(({ user }) => !snapshot.users.has(user)).length,
    providers,
  };
}

function jobSection(snapshot, jobs) {
  const refused = new Map();
  for (const job of jobs) increment(refused, job.name);
  return { held: sortedObject(snapshot.heldJobs), refused: sortedObject(refused) };
}

/**
 * Builds the manifest for `directory`, or throws an `ExportError` naming every
 * reason the export is not authoritative.
 */
export async function buildManifest(directory, facts) {
  const { readiness, source, jobs } = facts;
  const snapshot = await inspectSnapshot(join(directory, SNAPSHOT));
  const storage = snapshot.storage();
  const problems = [
    ...sourceProblems(source),
    ...backfillProblems(readiness),
    ...freezeProblems(readiness, snapshot),
    ...lateAuthProblems(readiness, snapshot),
    ...identityProblems(snapshot),
    ...keyProblems(readiness, snapshot),
    ...snapshot.problems,
    ...storageProblems(storage, facts.acceptMissing === true),
    ...jobProblems(jobs),
  ];
  if (problems.length > 0) throw new ExportError(problems);
  const { version, revision, released, engine, engineReported, dependencies } = source;
  const { id, drainingAt, frozenAt } = readiness.freeze;
  const { apiVersion, backfills, migrations } = readiness;
  return {
    format: FORMAT,
    formatVersion: FORMAT_VERSION,
    createdAt: facts.createdAt,
    source: { version, revision, released, apiVersion, engine, engineReported, dependencies },
    freeze: { id, drainingAt, frozenAt },
    migrations: { ...migrations, backfills },
    encryption: encryptionSection(readiness, snapshot),
    identity: identitySection(snapshot, facts.providers),
    artifacts: {
      snapshot: { file: SNAPSHOT, ...(await fileDigest(join(directory, SNAPSHOT))) },
      postgres: { file: DATABASE_DUMP, ...(await fileDigest(join(directory, DATABASE_DUMP))) },
    },
    tables: tableSection(readiness, snapshot),
    storage,
    externalObjects: [],
    objectStore: facts.objectStore,
    jobs: jobSection(snapshot, jobs),
  };
}

async function artifactProblems(directory, artifacts) {
  const problems = [];
  for (const artifact of Object.values(artifacts)) {
    const actual = await fileDigest(join(directory, basename(artifact.file)));
    if (actual.sha256 !== artifact.sha256 || actual.bytes !== artifact.bytes) {
      problems.push(`${artifact.file} does not match the manifest`);
    }
  }
  return problems;
}

function tableProblems(recorded, actual) {
  const expected = new Map(Object.entries(recorded));
  const changed = [...expected]
    .filter(([table, { rows, sha256: digest }]) => {
      const found = actual.get(table);
      return found === undefined ? rows !== 0 : found.sha256 !== digest;
    })
    .map(([table]) => `table ${table} does not match the manifest`);
  const unlisted = [...actual.keys()]
    .filter((table) => !expected.has(table))
    .map((table) => `table ${table} is not in the manifest`);
  return [...changed, ...unlisted];
}

/** Re-reads the artifacts and throws unless they match the manifest beside them. */
export async function verifyExport(directory) {
  const text = await readFile(join(directory, "manifest.json"), "utf8");
  const [recorded] = (await readFile(join(directory, "manifest.sha256"), "utf8")).split(/\s/);
  const digest = sha256(text);
  if (recorded !== digest) {
    throw new ExportError(["the manifest does not match manifest.sha256"]);
  }
  const manifest = JSON.parse(text);
  if (manifest.format !== FORMAT || manifest.formatVersion !== FORMAT_VERSION) {
    throw new ExportError(["this is not a supported Aulora export"]);
  }
  const problems = await artifactProblems(directory, manifest.artifacts);
  const snapshot = await inspectSnapshot(join(directory, SNAPSHOT));
  problems.push(...snapshot.problems, ...tableProblems(manifest.tables, snapshot.tables));
  if (snapshot.storage().sha256 !== manifest.storage.sha256) {
    problems.push("the stored files do not match the manifest");
  }
  if (problems.length > 0) throw new ExportError(problems);
  return { manifest, sha256: digest };
}
