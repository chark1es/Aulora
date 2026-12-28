import assert from "node:assert/strict";
import { test } from "node:test";
import { shareDone, timeLeft } from "../backfill-pace.mjs";

test("the share comes from the times of the rows", () => {
  assert.equal(shareDone({ first: 1000, next: 1000, last: 5000 }), 0);
  assert.equal(shareDone({ first: 1000, next: 2000, last: 5000 }), 0.25);
  // A row that came in after the last one was looked up.
  assert.equal(shareDone({ first: 1000, next: 6000, last: 5000 }), 1);
  assert.equal(shareDone({ first: null, next: null, last: null }), null);
  assert.equal(shareDone({ first: 1000, next: null, last: 5000 }), null);
  assert.equal(shareDone({ first: 1000, next: 1000, last: 1000 }), null);
});

test("the time that is left is said in words", () => {
  const minute = 60_000;
  assert.equal(timeLeft(0, 0.5, 20 * minute), "about 20 minutes left");
  assert.equal(timeLeft(0.5, 0.75, minute), "about a minute left");
  assert.equal(timeLeft(0, 0.9, minute), "less than a minute left");
  assert.equal(timeLeft(0, 0.01, 2 * minute), "about 3 hours left");
  // Nothing is known at the beginning, or if nothing has moved.
  assert.equal(timeLeft(null, 0.5, minute), "");
  assert.equal(timeLeft(0.5, 0.5, minute), "");
  assert.equal(timeLeft(0, null, minute), "");
});
