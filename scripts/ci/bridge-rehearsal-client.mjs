/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the operator's own rehearsal directory. */
// A 1.x client for the bridge rehearsal: accounts, public functions, uploads and
// the state that the steps share. bridge-rehearsal.mjs names the variables.

import { createHash, randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { totp } from "./bridge-rehearsal-checks.mjs";
import { drawing, photo } from "./bridge-rehearsal-pictures.mjs";

export const { REHEARSAL_WEB: WEB, REHEARSAL_SITE: SITE, REHEARSAL_DIR: DIRECTORY } = process.env;
export const file = (name) => join(DIRECTORY, name);

export function must(condition, message) {
  if (!condition) throw new Error(message);
}

/** A 64-bit number as Convex takes it in JSON. */
export function int64(value) {
  const bytes = Buffer.alloc(8);
  bytes.writeBigInt64LE(value);
  return { $integer: bytes.toString("base64") };
}

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** A refused request, with the status and text a client would see. */
export class Refused extends Error {
  constructor(status, text) {
    super(`${status}: ${text.slice(0, 300)}`);
    this.status = status;
    this.text = text;
  }
}

/** Sessions by address, so one run signs each person in once. */
export const sessions = new Map();

/** Better Auth allows three sign-ins in ten seconds, and steps follow each other closely. */
async function patiently(request) {
  for (let left = 3; ; left--) {
    const response = await request();
    if (response.status !== 429 || left === 0) return response;
    await sleep((Number(response.headers.get("x-retry-after")) || 10) * 1000 + 500);
  }
}

/** Each person has an address of their own, or sign-up limits would apply to all. */
export async function auth(person, path, body, cookie = "") {
  const url = `${SITE}/api/auth/${path}`;
  const request = {
    method: body === undefined ? "GET" : "POST",
    headers: {
      "content-type": "application/json",
      origin: WEB,
      "x-forwarded-for": person.ip,
      cookie,
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  };
  const response = await patiently(() => fetch(url, request));
  const text = await response.text();
  if (!response.ok) throw new Refused(response.status, text);
  const set = response.headers.getSetCookie().map((value) => value.split(";")[0]);
  return { data: JSON.parse(text), cookie: set.join("; ") };
}

export function newPerson(name) {
  const [a, b, c] = createHash("sha256").update(name).digest();
  return {
    name,
    email: `${name}@example.test`,
    password: `synthetic-${randomUUID()}`,
    ip: `10.${a}.${b}.${c}`,
  };
}

export async function signUp(person) {
  const { email, password, name } = person;
  const { data, cookie } = await auth(person, "sign-up/email", { email, password, name });
  sessions.set(email, { cookie });
  person.id = data.user.id;
  return person;
}

export async function signIn(person) {
  const { email, password, secret: factor } = person;
  let result = await auth(person, "sign-in/email", { email, password });
  if (factor !== undefined) {
    must(result.data.twoFactorRedirect === true, `${email} was not asked for a code`);
    result = await auth(person, "two-factor/verify-totp", { code: totp(factor) }, result.cookie);
  }
  sessions.set(email, { cookie: result.cookie });
}

export async function token(person) {
  if (!sessions.has(person.email)) await signIn(person);
  const session = sessions.get(person.email);
  if (session.token === undefined || Date.now() - session.at > 5 * 60_000) {
    const { data } = await auth(person, "convex/token", undefined, session.cookie);
    session.token = data.token;
    session.at = Date.now();
  }
  return session.token;
}

/** Calls a public function through the web address, as a client does. */
export async function convex(person, kind, path, args = {}) {
  const response = await fetch(`${WEB}/api/${kind}`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(person === null ? {} : { authorization: `Bearer ${await token(person)}` }),
    },
    body: JSON.stringify({ path, args, format: "json" }),
  });
  const result = await response.json();
  if (result.status !== "success") {
    const reason = result.errorData ?? result.errorMessage ?? result.message;
    throw new Refused(response.status, String(reason));
  }
  return result.value;
}
export const mutation = (person, path, args) => convex(person, "mutation", path, args);
export const query = (person, path, args) => convex(person, "query", path, args);
export const publicConfig = () => query(null, "server:publicConfig");

export async function refusal(work, what) {
  try {
    await work();
  } catch (error) {
    if (error instanceof Refused) return error;
    throw error;
  }
  throw new Error(`${what} was accepted`);
}

/** Runs `work` for each item, eight at a time unless `workers` says otherwise. */
export async function each(items, work, workers = 8) {
  const queue = items.entries();
  const worker = async () => {
    for (const [index, item] of queue) await work(item, index);
  };
  await Promise.all(Array.from({ length: workers }, worker));
}

export const load = (name) => JSON.parse(readFileSync(file(name), "utf8"));
export const save = (name, value) =>
  writeFileSync(file(name), `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600 });

export async function send(state, person, channelId, body, extra = {}) {
  const id = await mutation(person, "messages:send", { channelId, body, ...extra });
  const { threadRootId = null, replyToId = null } = extra;
  state.messages.push({ id, channelId, body, threadRootId, replyToId });
  return id;
}

/** Pictures with a place in them. */
const PICTURES = new Map([
  ["photo.jpg", { mime: "image/jpeg", make: photo }],
  ["drawing.png", { mime: "image/png", make: drawing }],
]);

export const mimeOf = (name) => PICTURES.get(name)?.mime ?? "application/octet-stream";

/** The content of a file, made from its name. "large" ones have two and a half megabytes. */
export function contentOf(name) {
  const picture = PICTURES.get(name);
  if (picture !== undefined) return picture.make();
  const parts = name.startsWith("large") ? 40_000 : 1;
  const part = (_, index) => createHash("sha512").update(`${name} ${index}`).digest();
  return Buffer.concat(Array.from({ length: parts }, part));
}

/** Stores bytes at an address from `path`, as every upload of 1.x does. */
export async function store(person, path, type, bytes) {
  const url = await mutation(person, path);
  const request = { method: "POST", headers: { "content-type": type }, body: bytes };
  const response = await fetch(url, request);
  must(response.ok, `the upload answered ${response.status}`);
  return (await response.json()).storageId;
}

/** `scope` is `{ channelId }` or `{ kanbanBoardId }`. */
export async function upload(person, scope, name) {
  const mime = mimeOf(name);
  const bytes = contentOf(name);
  const storageId = await store(person, "files:generateUploadUrl", mime, bytes);
  const details = { storageId, name, mime, ...scope };
  const id = await convex(person, "action", "files:finalize", details);
  return { id, name, sha256: sha256(bytes) };
}
