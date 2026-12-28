import { expect, test } from "bun:test";
import { checkLoad, differentTables, totp } from "./bridge-rehearsal-checks.mjs";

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
