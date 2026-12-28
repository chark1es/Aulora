import { expect, test } from "bun:test";
import {
  checkLoad,
  described,
  differentTables,
  pngSize,
  reportIn,
  reportProblems,
  totp,
} from "./bridge-rehearsal-checks.mjs";

const FROZEN_AT = 1000;
const line = (row) => JSON.stringify(row);

function exported() {
  return new Map([
    [
      "_components/betterAuth/user",
      [line({ _id: "u1", email: "ada@example.test", _creationTime: 900 })],
    ],
    ["_components/betterAuth/account", [line({ userId: "u1" })]],
    ["members", [line({ userId: "u1" })]],
    ["messages", [line({ _id: "m1" })]],
  ]);
}

const LOAD = [
  { kind: "sign-up", key: "ada@example.test", outcome: "ok" },
  { kind: "sign-up", key: "late@example.test", outcome: "refused" },
  { kind: "message", key: "m1", outcome: "ok" },
  { kind: "message", key: "attempt-2", outcome: "refused" },
];

test("a load that crossed the freeze cleanly has no problems", () => {
  expect(checkLoad(LOAD, exported(), FROZEN_AT)).toEqual([]);
});

test("a write that was acknowledged but not exported is a problem", () => {
  for (const table of ["_components/betterAuth/user", "members", "messages"]) {
    const tables = exported();
    tables.set(table, []);
    expect(checkLoad(LOAD, tables, FROZEN_AT).join()).toContain("was lost");
  }
});

test("a refused sign-up that was stored, or a late row, is a problem", () => {
  const refused = LOAD.map((attempt) => ({ ...attempt, outcome: "refused" }));
  expect(checkLoad(refused, exported(), FROZEN_AT).join()).toContain("refused but stored");
  expect(checkLoad(LOAD, exported(), 800).join()).toContain("newer than the freeze");
});

test("a load that did not cross the freeze proves nothing", () => {
  expect(checkLoad(LOAD.slice(0, 1), exported(), FROZEN_AT)).toEqual([
    "no sign-up was refused after the freeze",
    "no message succeeded before the freeze",
    "no message was refused after the freeze",
  ]);
});

test("restored tables match in any order, except sessions and keys", () => {
  const before = new Map([
    ["messages", ["a", "b"]],
    ["_components/betterAuth/session", ["s1"]],
  ]);
  const after = new Map([["messages", ["b", "a"]]]);
  expect(differentTables(before, after)).toEqual([]);
  after.set("messages", ["b", "c"]);
  after.set("bans", ["x"]);
  expect(differentTables(before, after)).toHaveLength(2);
});

test("codes match the RFC 6238 example", () => {
  // The published secret, in base32, at 59 seconds.
  expect(totp("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59_000)).toBe("287082");
});

/** The parts of a report that 2.0 prints after an import, for one bot and one picture. */
function report(changes = {}) {
  const noted = (table, id, message) => ({ feature: "files", table, id, kind: "noted", message });
  return {
    rehearsal: true,
    finished: true,
    verified: true,
    tables: [
      { feature: "chat", table: "messages", rows: 3, stored: 2, passed: 0, left: 1, rejected: 0 },
      { feature: "notes", table: "noteTags", rows: 0, stored: 0, passed: 0, left: 0, rejected: 0 },
    ],
    behind: [{ table: "typing", rows: 4, why: "it lasts for seconds" }],
    unknown: ["newTable"],
    missing: [],
    notes: [
      noted("bots", "bot1", '"Helper" ran on the old server and stands still in 2.0'),
      noted("_storage", "logo1", "the logo was an SVG, and is a PNG now"),
      { feature: "chat", table: "messages", id: "m3", kind: "left", message: "it is empty" },
    ],
    ...changes,
  };
}
const EXPECTED = { bots: ["bot1"], pictures: ["logo1"] };

test("a report is found between what the installer says", () => {
  const printed = `Stopping the server\n${JSON.stringify(report(), null, 2)}\n\nNow start it\n`;
  expect(reportIn(printed)).toEqual(report());
  expect(() => reportIn("error: the digest is wrong\n")).toThrow("no report");
});

test("a verified report that names bots and pictures has no problems", () => {
  expect(reportProblems(report(), EXPECTED)).toEqual([]);
});

test("each way in which an import can lose something is a problem", () => {
  const [messages] = report().tables;
  const note = (kind) => ({ feature: "access", table: "members", id: "u1", kind, message: "x" });
  for (const changes of [
    { verified: false },
    { finished: false },
    { rehearsal: false },
    { missing: [{ feature: "board", table: "kanbanCards", rows: 1 }] },
    { tables: [{ ...messages, rejected: 1 }] },
    { notes: [...report().notes, note("changed")] },
    { notes: [...report().notes, note("difference")] },
  ]) {
    expect(reportProblems(report(changes), EXPECTED)).toHaveLength(1);
  }
  expect(reportProblems(report({ notes: [] }), EXPECTED)).toHaveLength(2);
});

test("the description has every table with rows, and every reason", () => {
  const text = described(report());
  expect(text).toContain("messages (chat): 3, 2, 0, 1, 0");
  expect(text).not.toContain("noteTags");
  expect(text).toContain("typing: 4 rows, it lasts for seconds");
  expect(text).toContain("newTable: empty, and unknown to 2.0");
  expect(text).toContain("messages m3: it is empty");
});

test("only a PNG has a size", () => {
  const start = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAgAAAAFV", "base64");
  expect(pngSize(start)).toEqual({ width: 512, height: 341 });
  expect(pngSize(Buffer.from('<svg xmlns="http://www.w3.org/2000/svg"></svg>'))).toBeNull();
  expect(pngSize(start.subarray(0, 20))).toBeNull();
});
