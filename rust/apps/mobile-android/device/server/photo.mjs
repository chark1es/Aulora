// Writes a photo for the device checks, as a camera would: held sideways, with the camera's
// name and a place in it. All of it is made up. checks/server.rs looks for the same words.
// Usage: photo.mjs <file>
import { writeFileSync } from "node:fs";

const [WIDTH, HEIGHT] = [1024, 768];
const CAMERA = "AuloraTestCamera\0";
const PLACE = "AuloraTestPlace\0";

const u16 = (value) => Buffer.from([value >> 8, value & 255]);
const segment = (marker, ...parts) => {
  const data = Buffer.concat(parts.map((part) => Buffer.from(part)));
  return Buffer.concat([Buffer.from([0xff, marker]), u16(data.length + 2), data]);
};

/** Entries of [tag, type, count, value]. A buffer that is longer than four bytes stands after
 * the list. */
function directory(entries, at) {
  const list = Buffer.alloc(2 + entries.length * 12 + 4);
  list.writeUInt16LE(entries.length, 0);
  const more = [];
  let next = at + list.length;
  entries.forEach(([tag, type, count, value], index) => {
    const entry = 2 + index * 12;
    list.writeUInt16LE(tag, entry);
    list.writeUInt16LE(type, entry + 2);
    list.writeUInt32LE(count, entry + 4);
    if (typeof value === "number") {
      list.writeUInt32LE(value, entry + 8);
    } else if (value.length <= 4) {
      value.copy(list, entry + 8);
    } else {
      list.writeUInt32LE(next, entry + 8);
      more.push(value);
      next += value.length;
    }
  });
  return Buffer.concat([list, ...more]);
}

function notes() {
  const [TEXT, SHORT, LONG, FRACTION] = [2, 3, 4, 5];
  const text = (tag, words) => [tag, TEXT, words.length, Buffer.from(words, "latin1")];
  const degrees = (...numbers) => {
    const value = Buffer.alloc(numbers.length * 8);
    numbers.forEach((number, index) => {
      value.writeUInt32LE(number, index * 8);
      value.writeUInt32LE(1, index * 8 + 4);
    });
    return [FRACTION, numbers.length, value];
  };
  const head = Buffer.from("II*\0\x08\0\0\0", "latin1");
  // 6: turn it a quarter to the right.
  const first = (place) => [text(0x010f, CAMERA), [0x0112, SHORT, 1, 6], [0x8825, LONG, 1, place]];
  const place = head.length + directory(first(0), head.length).length;
  return Buffer.concat([
    head,
    directory(first(place), head.length),
    directory(
      [
        text(1, "N\0"),
        [2, ...degrees(12, 34, 56)],
        text(3, "E\0"),
        [4, ...degrees(65, 43, 21)],
        text(18, PLACE),
      ],
      place,
    ),
  ]);
}

/** One shade for each block of 8 by 8, so there is nothing to encode but differences. */
function shades() {
  const bytes = [];
  let [bits, count, last] = [0, 0, 0];
  const put = (value, length) => {
    for (let at = length - 1; at >= 0; at--) {
      bits = (bits << 1) | ((value >> at) & 1);
      if (++count < 8) continue;
      bytes.push(bits);
      if (bits === 0xff) bytes.push(0);
      [bits, count] = [0, 0];
    }
  };
  for (let y = 0; y < HEIGHT / 8; y++) {
    for (let x = 0; x < WIDTH / 8; x++) {
      // Light at the top left, and a dark sun, which show how it is turned.
      const sun = Math.hypot(x - 96, y - 24) < 12;
      const shade = sun ? -110 : 100 - x - Math.floor(y / 2);
      const change = shade - last;
      last = shade;
      const size = change === 0 ? 0 : 32 - Math.clz32(Math.abs(change));
      put(size, 4);
      put(change < 0 ? change + (1 << size) - 1 : change, size);
      put(0, 1);
    }
  }
  if (count > 0) put(0xff, 8 - count);
  return Buffer.from(bytes);
}

writeFileSync(
  process.argv[2],
  Buffer.concat([
    Buffer.from([0xff, 0xd8]),
    segment(0xe1, "Exif\0\0", notes()),
    segment(0xdb, [0], Buffer.alloc(64, 8)),
    segment(0xc0, [8], u16(HEIGHT), u16(WIDTH), [1, 1, 0x11, 0]),
    // Nine sizes of a difference with four bits each, and the end of a block with one.
    segment(0xc4, [0x00, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], [0, 1, 2, 3, 4, 5, 6, 7, 8]),
    segment(0xc4, [0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], [0]),
    segment(0xda, [1, 1, 0x00, 0, 63, 0]),
    shades(),
    Buffer.from([0xff, 0xd9]),
  ]),
);
