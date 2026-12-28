import { concatBytes, utf8Encode } from "../binary";

/** One file in an archive. Paths use `/` and stay inside the archive. */
export interface ZipEntry {
  readonly path: string;
  readonly bytes: Uint8Array;
}

let crcTable: Uint32Array | undefined;

function table(): Uint32Array {
  if (crcTable === undefined) {
    crcTable = new Uint32Array(256);
    for (let index = 0; index < 256; index++) {
      let value = index;
      for (let bit = 0; bit < 8; bit++) {
        value = value & 1 ? (value >>> 1) ^ 0xedb88320 : value >>> 1;
      }
      crcTable[index] = value;
    }
  }
  return crcTable;
}

export function crc32(bytes: Uint8Array): number {
  const lookup = table();
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc = (crc >>> 8) ^ (lookup[(crc ^ byte) & 0xff] ?? 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

/** MS-DOS time and date words, in local time as the format expects. */
function dosTime(date: Date): readonly [time: number, day: number] {
  return [
    (date.getHours() << 11) | (date.getMinutes() << 5) | (date.getSeconds() >> 1),
    ((Math.max(1980, date.getFullYear()) - 1980) << 9) |
      ((date.getMonth() + 1) << 5) |
      date.getDate(),
  ];
}

/** Little-endian fields; each pair is the value and its width in bytes. */
function fields(...values: readonly (readonly [value: number, width: 2 | 4])[]): Uint8Array {
  const bytes = new Uint8Array(values.reduce((sum, [, width]) => sum + width, 0));
  const view = new DataView(bytes.buffer);
  let at = 0;
  for (const [value, width] of values) {
    if (width === 2) view.setUint16(at, value, true);
    else view.setUint32(at, value, true);
    at += width;
  }
  return bytes;
}

/**
 * Builds an uncompressed ZIP. Recovery archives are small text and already
 * compressed images, so storing them keeps this free of a dependency.
 */
export function createZip(entries: readonly ZipEntry[], modified: Date = new Date()): Uint8Array {
  const [time, day] = dosTime(modified);
  const parts: Uint8Array[] = [];
  const directory: Uint8Array[] = [];
  let offset = 0;
  for (const entry of entries) {
    const name = utf8Encode(entry.path);
    const size = entry.bytes.length;
    const shared = fields(
      [20, 2],
      [0x0800, 2], // Names are UTF-8.
      [0, 2],
      [time, 2],
      [day, 2],
      [crc32(entry.bytes), 4],
      [size, 4],
      [size, 4],
      [name.length, 2],
      [0, 2],
    );
    const header = fields([0x04034b50, 4]);
    parts.push(header, shared, name, entry.bytes);
    directory.push(
      fields([0x02014b50, 4], [20, 2]),
      shared,
      fields([0, 2], [0, 2], [0, 2], [0, 4], [offset, 4]),
      name,
    );
    offset += header.length + shared.length + name.length + size;
  }
  const central = concatBytes(directory);
  return concatBytes([
    ...parts,
    central,
    fields(
      [0x06054b50, 4],
      [0, 2],
      [0, 2],
      [entries.length, 2],
      [entries.length, 2],
      [central.length, 4],
      [offset, 4],
      [0, 2],
    ),
  ]);
}
