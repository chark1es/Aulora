/* eslint-disable security/detect-non-literal-fs-filename -- Paths are an isolated temp fixture or this checkout, never request data. */
// Synthetic Convex snapshot for the export tests. No real data or keys.
import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";
import { crc32, deflateRawSync } from "node:zlib";

export const FREEZE = { id: "freeze1", drainingAt: 1000, frozenAt: 2000 };
const BYTES = Buffer.from("sealed synthetic bytes");

export function sha256(data, encoding = "hex") {
  return createHash("sha256").update(data).digest(encoding);
}

/** Rows by table. Tests change a copy before writing it. */
export function snapshotRows() {
  return {
    bridgeFreeze: [{ _id: FREEZE.id, phase: "frozen", drainingAt: 1000, frozenAt: 2000 }],
    bridgeHeldJobs: [{ _id: "held1", name: "scheduledCalls.js:openOne", argsCiphertext: "x" }],
    server: [{ _id: "server1", ownerId: "user1", ownerIds: ["user1"] }],
    messages: [
      { _id: "message1", ciphertext: "aulora-sse-v1.1.iv.body", text: "naïve ✓" },
      { _id: "message2", ciphertext: "aulora-sse-v1.2.iv.body" },
    ],
    members: [{ _id: "member1", userId: "user1" }],
    files: [{ _id: "file1", storageId: "blob1", sealedStorageId: "gone", keyVersion: "1" }],
    _storage: [{ _id: "blob1", size: BYTES.length, sha256: sha256(BYTES, "base64") }],
    "_components/betterAuth/user": [{ _id: "user1", email: "owner@example.com" }],
    "_components/betterAuth/account": [
      { _id: "account1", userId: "user1", providerId: "credential" },
    ],
    "_components/betterAuth/twoFactor": [{ _id: "factor1", userId: "user1" }],
  };
}

/** Writes entries as a ZIP: `store` and deflate alternate so both are read. */
export function writeZip(path, entries) {
  const parts = [];
  const directory = [];
  let offset = 0;
  for (const [index, [name, data]] of Object.entries(entries).entries()) {
    const method = index % 2 === 0 ? 8 : 0;
    const body = method === 8 ? deflateRawSync(data) : data;
    const nameBytes = Buffer.from(name);
    const fields = Buffer.alloc(26);
    fields.writeUInt16LE(20, 0);
    fields.writeUInt16LE(method, 4);
    fields.writeUInt32LE(crc32(data), 10);
    fields.writeUInt32LE(body.length, 14);
    fields.writeUInt32LE(data.length, 18);
    fields.writeUInt16LE(nameBytes.length, 22);
    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), fields, nameBytes, body]);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE(offset, 10);
    directory.push(
      Buffer.concat([Buffer.from("PK\x01\x02\x14\x00", "latin1"), fields, tail, nameBytes]),
    );
    parts.push(local);
    offset += local.length;
  }
  const central = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", "latin1");
  end.writeUInt16LE(directory.length, 8);
  end.writeUInt16LE(directory.length, 10);
  end.writeUInt32LE(central.length, 12);
  end.writeUInt32LE(offset, 16);
  writeFileSync(path, Buffer.concat([...parts, central, end]));
}

export function writeSnapshot(path, rows = snapshotRows(), objects = { "blob1.bin": BYTES }) {
  writeZip(path, {
    "README.md": Buffer.from("synthetic"),
    ...Object.fromEntries(
      Object.entries(rows).map(([table, list]) => [
        `${table}/documents.jsonl`,
        Buffer.from(list.map((row) => `${JSON.stringify(row)}\n`).join("")),
      ]),
    ),
    ...Object.fromEntries(
      Object.entries(objects).map(([name, bytes]) => [`_storage/${name}`, bytes]),
    ),
  });
}

export function readinessFixture() {
  return {
    version: "1.9.1",
    apiVersion: 1,
    initialized: true,
    ownerIds: ["user1"],
    freeze: { ...FREEZE, phase: "frozen" },
    backfills: { memberRoles: true, attachmentScopes: true },
    migrations: { applied: ["restrict-kanban-editing"], progress: [] },
    encryption: {
      provider: "local",
      kekId: "aulora-kek",
      activeKeyVersion: "2",
      registered: ["1", "2"].map((keyVersion) => ({
        keyVersion,
        provider: "local",
        kekId: "aulora-kek",
        status: keyVersion === "2" ? "active" : "retired",
      })),
    },
    tables: ["bans", "files", "messages", "server"],
  };
}
