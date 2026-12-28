/* eslint-disable security/detect-non-literal-fs-filename -- The operator names the export directory; file names inside it are fixed. */
// Reads a ZIP archive entry by entry without loading it into memory. Convex
// snapshots can exceed the 4 GiB limits of the original format, so ZIP64 is
// supported. Dependency-free because the runner image ships no unzip.

import { open } from "node:fs/promises";
import { Readable } from "node:stream";
import { createInflateRaw } from "node:zlib";

const END = 0x06054b50;
const END64_LOCATOR = 0x07064b50;
const END64 = 0x06064b50;
const CENTRAL = 0x02014b50;
const LOCAL = 0x04034b50;
const MAX32 = 0xffffffff;
const CHUNK = 1024 * 1024;

async function readAt(handle, position, length) {
  const buffer = Buffer.alloc(length);
  let filled = 0;
  while (filled < length) {
    const { bytesRead } = await handle.read(buffer, filled, length - filled, position + filled);
    if (bytesRead === 0) throw new Error("the archive is truncated");
    filled += bytesRead;
  }
  return buffer;
}

async function centralDirectory(handle, size) {
  const tailLength = Math.min(size, 65_557);
  const tail = await readAt(handle, size - tailLength, tailLength);
  let at = tail.length - 22;
  while (at >= 0 && tail.readUInt32LE(at) !== END) at--;
  if (at < 0) throw new Error("not a ZIP archive");
  const directory = {
    count: tail.readUInt16LE(at + 10),
    length: tail.readUInt32LE(at + 12),
    offset: tail.readUInt32LE(at + 16),
  };
  const locatorAt = size - tailLength + at - 20;
  if (locatorAt < 0) return directory;
  const locator = await readAt(handle, locatorAt, 20);
  if (locator.readUInt32LE(0) !== END64_LOCATOR) return directory;
  const end64 = await readAt(handle, Number(locator.readBigUInt64LE(8)), 56);
  if (end64.readUInt32LE(0) !== END64) throw new Error("the ZIP64 directory is damaged");
  return {
    count: Number(end64.readBigUInt64LE(32)),
    length: Number(end64.readBigUInt64LE(40)),
    offset: Number(end64.readBigUInt64LE(48)),
  };
}

/** ZIP64 stores each 32-bit field that overflowed, in this fixed order. */
function applyZip64(entry, extra) {
  let at = 0;
  while (at + 4 <= extra.length) {
    const id = extra.readUInt16LE(at);
    const length = extra.readUInt16LE(at + 2);
    if (id === 0x0001) {
      let field = at + 4;
      const widen = (value) => {
        if (value !== MAX32) return value;
        field += 8;
        return Number(extra.readBigUInt64LE(field - 8));
      };
      entry.size = widen(entry.size);
      entry.compressed = widen(entry.compressed);
      entry.offset = widen(entry.offset);
      return;
    }
    at += 4 + length;
  }
}

async function readEntries(handle, size) {
  const { count, length, offset } = await centralDirectory(handle, size);
  const directory = await readAt(handle, offset, length);
  const entries = new Map();
  let at = 0;
  for (let index = 0; index < count; index++) {
    if (directory.readUInt32LE(at) !== CENTRAL) throw new Error("the ZIP directory is damaged");
    const nameLength = directory.readUInt16LE(at + 28);
    const extraLength = directory.readUInt16LE(at + 30);
    const commentLength = directory.readUInt16LE(at + 32);
    const nameAt = at + 46;
    const entry = {
      name: directory.toString("utf8", nameAt, nameAt + nameLength),
      method: directory.readUInt16LE(at + 10),
      compressed: directory.readUInt32LE(at + 20),
      size: directory.readUInt32LE(at + 24),
      offset: directory.readUInt32LE(at + 42),
    };
    const extraAt = nameAt + nameLength;
    applyZip64(entry, directory.subarray(extraAt, extraAt + extraLength));
    if (entries.has(entry.name)) throw new Error(`duplicate archive entry ${entry.name}`);
    entries.set(entry.name, entry);
    at = extraAt + extraLength + commentLength;
  }
  return entries;
}

async function* rawChunks(handle, start, length) {
  for (let at = 0; at < length; at += CHUNK) {
    yield await readAt(handle, start + at, Math.min(CHUNK, length - at));
  }
}

async function* content(handle, entry) {
  const header = await readAt(handle, entry.offset, 30);
  if (header.readUInt32LE(0) !== LOCAL) throw new Error(`${entry.name} is damaged`);
  const start = entry.offset + 30 + header.readUInt16LE(26) + header.readUInt16LE(28);
  const chunks = rawChunks(handle, start, entry.compressed);
  let source = chunks;
  if (entry.method === 8) {
    const raw = Readable.from(chunks);
    const inflate = createInflateRaw();
    raw.on("error", (error) => inflate.destroy(error));
    source = raw.pipe(inflate);
  } else if (entry.method !== 0) {
    throw new Error(`${entry.name} uses unsupported compression ${entry.method}`);
  }
  let size = 0;
  for await (const chunk of source) {
    size += chunk.length;
    yield chunk;
  }
  if (size !== entry.size) throw new Error(`${entry.name} is truncated`);
}

/** Opens an archive as `{ entries, read(entry), close() }`. */
export async function openZip(path) {
  const handle = await open(path, "r");
  try {
    const { size } = await handle.stat();
    const entries = await readEntries(handle, size);
    return {
      entries,
      read: (entry) => content(handle, entry),
      close: () => handle.close(),
    };
  } catch (error) {
    await handle.close();
    throw error;
  }
}
