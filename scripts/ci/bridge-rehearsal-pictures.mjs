// Pictures as phones store them, with the place where they were taken. The apps of 1.x
// take it out before they send one. Files from bots, older apps and the first versions
// still have it, and a move must not change a byte of them.

import { deflateSync } from "node:zlib";

/** The place in the sea that is farthest from any land. Nobody lives there. */
export const PLACE = "Taken at 48 52.6 S, 123 23.6 W";
const LATITUDE = [48, 52, 36];
const LONGITUDE = [123, 23, 36];
/** Turned to the right, which only the notes of the picture say. */
const TURNED = 6;

const ASCII = 2;
const SHORT = 3;
const LONG = 4;
const RATIONAL = 5;
const text = (value) => ({ type: ASCII, count: value.length + 1, data: Buffer.from(`${value}\0`) });

function short(value) {
  const data = Buffer.alloc(4);
  data.writeUInt16BE(value);
  return { type: SHORT, count: 1, data };
}

function long(value) {
  const data = Buffer.alloc(4);
  data.writeUInt32BE(value);
  return { type: LONG, count: 1, data };
}

function rationals(values) {
  const data = Buffer.alloc(values.length * 8);
  for (const [index, value] of values.entries()) {
    data.writeUInt32BE(value, index * 8);
    data.writeUInt32BE(1, index * 8 + 4);
  }
  return { type: RATIONAL, count: values.length, data };
}

/** One list of a TIFF file that begins at `start`. Longer values stand behind it. */
function directory(start, fields) {
  const head = Buffer.alloc(2 + fields.length * 12 + 4);
  head.writeUInt16BE(fields.length);
  const behind = [];
  let next = start + head.length;
  for (const [index, [tag, { type, count, data }]] of fields.entries()) {
    const at = 2 + index * 12;
    head.writeUInt16BE(tag, at);
    head.writeUInt16BE(type, at + 2);
    head.writeUInt32BE(count, at + 4);
    if (data.length <= 4) {
      data.copy(head, at + 8);
      continue;
    }
    head.writeUInt32BE(next, at + 8);
    // Each value begins at an even place.
    const padded = Buffer.concat([data, Buffer.alloc(data.length % 2)]);
    behind.push(padded);
    next += padded.length;
  }
  return Buffer.concat([head, ...behind]);
}

/** What a camera writes into a picture. */
function notes() {
  const first = (place) =>
    directory(8, [
      [0x010e, text(PLACE)],
      [0x0110, text("Synthetic phone")],
      [0x0112, short(TURNED)],
      [0x8825, long(place)],
    ]);
  const place = 8 + first(0).length;
  const where = directory(place, [
    [1, text("S")],
    [2, rationals(LATITUDE)],
    [3, text("W")],
    [4, rationals(LONGITUDE)],
  ]);
  return Buffer.concat([Buffer.from("MM\0*\0\0\0\x08", "latin1"), first(place), where]);
}

function segment(code, ...parts) {
  const body = Buffer.concat(parts.map((part) => Buffer.from(part)));
  const head = Buffer.from([0xff, code, 0, 0]);
  head.writeUInt16BE(body.length + 2, 2);
  return Buffer.concat([head, body]);
}

/** A grey JPEG of 64 by 48 pixels. Each of its 48 squares takes two bits, both zero. */
export function photo() {
  // One code of one bit, for "nothing".
  const code = [1, ...Array(15).fill(0), 0];
  return Buffer.concat([
    Buffer.from([0xff, 0xd8]),
    segment(0xe1, Buffer.from("Exif\0\0"), notes()),
    segment(0xdb, [0], Array(64).fill(1)),
    segment(0xc0, [8, 0, 48, 0, 64, 1, 1, 0x11, 0]),
    segment(0xc4, [0x00], code, [0x10], code),
    segment(0xda, [1, 1, 0, 0, 63, 0]),
    Buffer.alloc(12),
    Buffer.from([0xff, 0xd9]),
  ]);
}

function checksum(bytes) {
  let sum = 0xffffffff;
  for (const byte of bytes) {
    sum ^= byte;
    for (let bit = 0; bit < 8; bit++) sum = (sum >>> 1) ^ (sum & 1 ? 0xedb88320 : 0);
  }
  return (sum ^ 0xffffffff) >>> 0;
}

function chunk(name, body) {
  const named = Buffer.concat([Buffer.from(name), body]);
  const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  length.writeUInt32BE(body.length);
  sum.writeUInt32BE(checksum(named));
  return Buffer.concat([length, named, sum]);
}

/** A blue PNG of 64 by 48 pixels, with the same notes and with the place in words. */
export function drawing() {
  const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(64 * 3, Buffer.from([51, 102, 153]))]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", Buffer.from([0, 0, 0, 64, 0, 0, 0, 48, 8, 2, 0, 0, 0])),
    chunk("eXIf", notes()),
    chunk("tEXt", Buffer.from(`Comment\0${PLACE}`)),
    chunk("IDAT", deflateSync(Buffer.concat(Array(48).fill(row)))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}
