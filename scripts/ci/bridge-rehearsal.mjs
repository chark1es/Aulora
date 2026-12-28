/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the operator's own rehearsal directory. */
// Plays synthetic people against a live rehearsal server. The steps and what
// each must prove are in docs/rust-redesign/bridge-rehearsal.md.
//
//   node scripts/ci/bridge-rehearsal.mjs <command>
//
// REHEARSAL_WEB   address people use, for example http://localhost:18080
// REHEARSAL_SITE  the engine's HTTP actions, for example http://localhost:13211
// REHEARSAL_DIR   where state.json and load.json are kept

import { createHash, randomUUID } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { checkLoad, differentTables, readTables, totp } from "./bridge-rehearsal-checks.mjs";

const { REHEARSAL_WEB: WEB, REHEARSAL_SITE: SITE, REHEARSAL_DIR: DIRECTORY } = process.env;
const PEOPLE = 40;
const MESSAGES = 600;
const REFUSED = "temporarily unavailable";
const file = (name) => join(DIRECTORY, name);

function must(condition, message) {
  if (!condition) throw new Error(message);
}

/** A refused request, with the status and text a client would see. */
class Refused extends Error {
  constructor(status, text) {
    super(`${status}: ${text.slice(0, 300)}`);
    this.status = status;
    this.text = text;
  }
}

/** Sessions by address, so one run signs each person in once. */
const sessions = new Map();

/** Better Auth allows three sign-ins in ten seconds, and steps follow each other closely. */
async function patiently(request) {
  for (let left = 3; ; left--) {
    const response = await request();
    if (response.status !== 429 || left === 0) return response;
    await sleep((Number(response.headers.get("x-retry-after")) || 10) * 1000 + 500);
  }
}

/** Each person has an address of their own, or sign-up limits would apply to all. */
async function auth(person, path, body, cookie = "") {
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

function newPerson(name) {
  const [a, b, c] = createHash("sha256").update(name).digest();
  return {
    name,
    email: `${name}@example.test`,
    password: `synthetic-${randomUUID()}`,
    ip: `10.${a}.${b}.${c}`,
  };
}

async function signUp(person) {
  const { email, password, name } = person;
  const { data, cookie } = await auth(person, "sign-up/email", { email, password, name });
  sessions.set(email, { cookie });
  person.id = data.user.id;
  return person;
}

async function signIn(person) {
  const { email, password, secret: factor } = person;
  let result = await auth(person, "sign-in/email", { email, password });
  if (factor !== undefined) {
    must(result.data.twoFactorRedirect === true, `${email} was not asked for a code`);
    result = await auth(person, "two-factor/verify-totp", { code: totp(factor) }, result.cookie);
  }
  sessions.set(email, { cookie: result.cookie });
}

async function token(person) {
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
async function convex(person, kind, path, args = {}) {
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
const mutation = (person, path, args) => convex(person, "mutation", path, args);
const query = (person, path, args) => convex(person, "query", path, args);
const publicConfig = () => query(null, "server:publicConfig");

async function refusal(work, what) {
  try {
    await work();
  } catch (error) {
    if (error instanceof Refused) return error;
    throw error;
  }
  throw new Error(`${what} was accepted`);
}

/** Runs `work` for each item, eight at a time. */
async function each(items, work) {
  const queue = items.entries();
  const worker = async () => {
    for (const [index, item] of queue) await work(item, index);
  };
  await Promise.all(Array.from({ length: 8 }, worker));
}

const load = (name) => JSON.parse(readFileSync(file(name), "utf8"));
const save = (name, value) =>
  writeFileSync(file(name), `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600 });

async function send(state, person, channelId, body, extra = {}) {
  const id = await mutation(person, "messages:send", { channelId, body, ...extra });
  state.messages.push({ id, channelId, body, threadRootId: extra.threadRootId ?? null });
  return id;
}

async function upload(person, channelId, name) {
  const bytes = createHash("sha512").update(name).digest();
  const url = await mutation(person, "files:generateUploadUrl");
  const response = await fetch(url, {
    method: "POST",
    headers: { "content-type": "application/octet-stream" },
    body: bytes,
  });
  must(response.ok, `the upload answered ${response.status}`);
  const { storageId } = await response.json();
  const mime = "application/octet-stream";
  const details = { storageId, name, mime, channelId };
  const id = await convex(person, "action", "files:finalize", details);
  return { id, name, sha256: createHash("sha256").update(bytes).digest("hex") };
}

async function seedPeople(state) {
  const names = Array.from({ length: PEOPLE }, (_, index) => `person${index + 1}`);
  state.people = names.map(newPerson);
  await each(state.people, signUp);
  const [, , , reader, , , , , expelled, paused] = state.people;
  const { owner } = state;
  const role = await mutation(owner, "roles:create", { name: "Editors" });
  await mutation(owner, "members:assignRole", { userId: reader.id, roleId: role });
  state.expelled = expelled.email;
  await mutation(owner, "members:ban", { userId: expelled.id, reason: "Synthetic ban" });
  const pause = { reason: "Synthetic pause", durationMs: 30 * 86_400_000 };
  await mutation(owner, "members:ban", { userId: paused.id, ...pause });
}

async function seedChannels(state) {
  const { owner, people } = state;
  const create = (args) => mutation(owner, "channels:create", { kind: "text", ...args });
  state.general = await create({ name: "general", topic: "Synthetic talk" });
  const memberIds = people.slice(0, 5).map((person) => person.id);
  state.private = await create({ name: "private", private: true, memberIds });
  const direct = await mutation(people[0], "channels:createDm", { otherUserId: people[1].id });
  state.direct = direct.channelId;
}

async function seedHistory(state) {
  const { owner, people, general } = state;
  const writers = people.slice(0, 8);
  const numbers = Array.from({ length: MESSAGES }, (_, index) => index);
  await each(numbers, (index) =>
    send(state, writers[index % writers.length], general, `Synthetic message ${index} ✓ é 日本`),
  );
  const root = await send(state, owner, general, "Thread root");
  await send(state, people[2], general, "Thread reply", { threadRootId: root });
  await send(state, people[3], general, "Quoted reply", { replyToId: root });
  await mutation(owner, "messages:edit", { messageId: root, body: "Thread root, edited" });
  state.messages.find((message) => message.id === root).body = "Thread root, edited";
  await mutation(owner, "messages:pin", { messageId: root });
  await mutation(people[2], "reactions:toggle", { messageId: root, emoji: "🎉" });
  await send(state, people[1], state.private, "Only for five people");
  await send(state, people[1], state.direct, "Only for one person");
  for (const name of ["first.bin", "second.bin", "third.bin"]) {
    const stored = await upload(owner, general, name);
    state.files.push(stored);
    await send(state, owner, general, `File ${name}`, { attachmentIds: [stored.id] });
  }
}

/** Fills a 1.9.1 server. Everything it writes is kept in state.json. */
async function seed() {
  const owner = { ...newPerson("owner"), password: process.env.REHEARSAL_OWNER_PASSWORD };
  const state = { owner, people: [], messages: [], files: [] };
  await signIn(owner);
  await mutation(owner, "server:updateSettings", { inviteOnly: false, signupEnabled: true });
  await seedPeople(state);
  await seedChannels(state);
  await seedHistory(state);
  await mutation(owner, "addons:setEnabled", { addon: "scheduledCalls", enabled: true });
  // Its opening is a job days ahead, which the freeze must hold and give back.
  const startsAt = Date.now() + 3 * 86_400_000;
  const inviteeUserIds = [state.people[0].id];
  const call = { title: "Synthetic call", startsAt, inviteeUserIds };
  await mutation(owner, "scheduledCalls:create", call);
  const target = { channelId: state.general, name: "Hook" };
  const hook = await mutation(owner, "webhooks:create", target);
  state.webhook = `/api/webhooks/${hook.webhookId}/${hook.token}`;
  save("state.json", state);
  console.log(`${PEOPLE} people, ${state.messages.length} messages, ${state.files.length} files`);
}

async function readAll(person, path, args) {
  const found = new Map();
  let cursor = null;
  for (;;) {
    const paginationOpts = { numItems: 100, cursor };
    const page = await query(person, path, { ...args, paginationOpts });
    for (const message of page.page) found.set(message.id, message.body);
    if (page.isDone) return found;
    cursor = page.continueCursor;
  }
}

async function checkHistory(state) {
  const readers = [
    [state.owner, state.general],
    [state.people[1], state.private],
    [state.people[0], state.direct],
  ];
  for (const [person, channelId] of readers) {
    const found = await readAll(person, "messages:list", { channelId });
    for (const message of state.messages) {
      if (message.channelId !== channelId || message.threadRootId !== null) continue;
      must(found.get(message.id) === message.body, `message ${message.id} changed or is missing`);
    }
  }
  const reply = state.messages.find((message) => message.threadRootId !== null);
  const args = { threadRootId: reply.threadRootId };
  const thread = await readAll(state.owner, "messages:listThread", args);
  must(thread.get(reply.id) === reply.body, "the thread reply changed or is missing");
}

async function checkFiles(state) {
  for (const { id, name, sha256 } of state.files) {
    const view = await query(state.owner, "files:get", { fileId: id });
    must(view.name === name, `file ${name} lost its name`);
    // The address names the engine as containers see it.
    const { pathname, search } = new URL(view.url);
    const response = await fetch(`${SITE}${pathname}${search}`);
    must(response.ok, `file ${name} answered ${response.status}`);
    const bytes = Buffer.from(await response.arrayBuffer());
    must(createHash("sha256").update(bytes).digest("hex") === sha256, `file ${name} changed`);
  }
}

/** Reads everything back as the right people, and is refused as the wrong ones. */
async function check() {
  const state = load("state.json");
  await checkHistory(state);
  await checkFiles(state);
  const outsider = state.people[20];
  const opts = { channelId: state.private, paginationOpts: { numItems: 1, cursor: null } };
  await refusal(() => query(outsider, "messages:list", opts), "Reading a private channel");
  for (const person of state.people.filter(({ secret }) => secret !== undefined)) {
    await signIn(person);
  }
  const bans = await query(state.owner, "members:listBans");
  must(bans.length === 2, `expected 2 bans, found ${bans.length}`);
  const expelled = state.people.find((person) => person.email === state.expelled);
  const channelId = state.general;
  await refusal(
    () => mutation(expelled, "messages:send", { channelId, body: "no" }),
    "A message from a banned person",
  );
  const config = await publicConfig();
  console.log(`history, files, bans and private channels are intact on ${config.version}`);
}

/** One sign-in, sign-up and password change on the live engine, and a second factor. */
async function accounts() {
  const state = load("state.json");
  const [, person] = state.people;
  await signIn(person);
  const newcomer = await signUp(newPerson(`newcomer-${randomUUID().slice(0, 8)}`));
  await send(state, newcomer, state.general, "Hello from a new account");
  state.people.push(newcomer);

  const { password } = person;
  const next = `synthetic-${randomUUID()}`;
  const body = { currentPassword: password, newPassword: next };
  await auth(person, "change-password", body, sessions.get(person.email).cookie);
  const old = await refusal(() => signIn(person), "The old password");
  must(old.status === 401, `the old password answered ${old.status}`);
  person.password = next;
  await signIn(person);

  const [, , enrolled] = state.people;
  await signIn(enrolled);
  const { cookie } = sessions.get(enrolled.email);
  const factor = { password: enrolled.password };
  const { data } = await auth(enrolled, "two-factor/enable", factor, cookie);
  const secret = new URL(data.totpURI).searchParams.get("secret");
  await auth(enrolled, "two-factor/verify-totp", { code: totp(secret) }, cookie);
  enrolled.secret = secret;
  await signIn(enrolled);
  save("state.json", state);
  console.log("sign-in, sign-up, password change and second factor work on the live engine");
}

async function attempt(attempts, kind, key, work) {
  const sentAt = Date.now();
  let outcome = "ok";
  let stored = key;
  let detail = null;
  try {
    stored = (await work()) ?? key;
  } catch (error) {
    detail = error.message;
    outcome = detail.includes(REFUSED) ? "refused" : "error";
  }
  attempts.push({ kind, key: stored, outcome, sentAt, doneAt: Date.now(), detail });
}

/** Signs people up and sends messages without a pause until load.stop exists. */
async function traffic() {
  const state = load("state.json");
  const attempts = [];
  const running = new Set();
  const start = (...args) => {
    const work = attempt(attempts, ...args).finally(() => running.delete(work));
    running.add(work);
  };
  await token(state.people[0]);
  for (let tick = 0; !existsSync(file("load.stop")); tick++) {
    const person = newPerson(`load-${tick}-${randomUUID().slice(0, 8)}`);
    start("sign-up", person.email, async () => {
      await signUp(person);
      return person.email;
    });
    if (tick % 4 === 0) {
      const body = { channelId: state.general, body: `Load message ${tick}` };
      start("message", `attempt-${tick}`, () => mutation(state.people[0], "messages:send", body));
    }
    await sleep(250);
  }
  await Promise.all(running);
  save("load.json", attempts);
  const refused = attempts.filter((entry) => entry.outcome === "refused").length;
  console.log(`${attempts.length} requests, ${refused} refused`);
}

/** What a draining server still does, and what it no longer starts. */
async function draining() {
  const state = load("state.json");
  must((await publicConfig()).bridge.phase === "draining", "the server is not draining");
  await send(state, state.owner, state.general, "Sent while draining");
  const voice = { kind: "voice", name: `voice-${randomUUID().slice(0, 8)}` };
  const channelId = await mutation(state.owner, "channels:create", voice);
  const call = { channelId, kind: "voice", clientId: "rehearsal-client" };
  const refused = await refusal(() => mutation(state.owner, "calls:start", call), "A new call");
  must(refused.text.includes("Calls are paused"), `the call was refused with: ${refused.text}`);
  save("state.json", state);
  console.log("messages are accepted and calls are not");
}

/** Every write is refused with the outage text, and every read still works. */
async function frozen() {
  const state = load("state.json");
  const { owner, people, general } = state;
  const config = await publicConfig();
  must(config.bridge.phase === "frozen", "the server is not frozen");
  must(config.clientVersion.minClientVersion === "2.0.0", "the 1.x clients are not gated");
  // `keep-session` signed the owner in before the freeze; a new sign-in is refused.
  const session = load("session.json");
  sessions.set(owner.email, session);
  const post = { channelId: general, body: "too late" };
  const writes = [
    ["A message", () => mutation(owner, "messages:send", post)],
    ["A sign-up", () => signUp(newPerson(`late-${randomUUID().slice(0, 8)}`))],
    ["A sign-in", () => signIn(people[1])],
    [
      "A password change",
      () => {
        const body = { currentPassword: owner.password, newPassword: "synthetic-never-stored" };
        return auth(owner, "change-password", body, session.cookie);
      },
    ],
  ];
  for (const [what, work] of writes) {
    const refused = await refusal(work, what);
    must(refused.text.includes(REFUSED), `${what} was refused with: ${refused.text}`);
  }
  const hook = await fetch(`${WEB}${state.webhook}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ content: "too late" }),
  });
  must(hook.status === 503, `the webhook answered ${hook.status}`);
  must(hook.headers.get("retry-after") !== null, "the webhook does not say when to retry");
  const { data } = await auth(owner, "get-session", undefined, session.cookie);
  must(data?.user?.email === owner.email, "a signed-in reader lost the session check");
  const found = await readAll(owner, "messages:list", { channelId: general });
  must(found.size > MESSAGES, "history cannot be read while frozen");
  await checkFiles(state);
  console.log("every write is refused and every read works");
}

/** Keeps the owner's session for `frozen`, which cannot sign in any more. */
async function keepSession() {
  const { owner } = load("state.json");
  await token(owner);
  save("session.json", sessions.get(owner.email));
}

/** Checks the manifest, and every request made around the freeze. */
async function exported(directory) {
  const manifest = JSON.parse(readFileSync(join(directory, "manifest.json"), "utf8"));
  const { identity, jobs, migrations, encryption, freeze } = manifest;
  must(Object.values(migrations.backfills).every(Boolean), "a backfill is unfinished");
  must(identity.twoFactor === 1, `expected 1 second factor, found ${identity.twoFactor}`);
  must(identity.owners.length === 1, "the owner is missing");
  must(encryption.used.length > 0, "no sealed content was found");
  const held = Object.keys(jobs.held).filter((job) => /^scheduledCalls(\.js)?:openOne$/.test(job));
  must(held.length === 1, `the scheduled call was not held: ${JSON.stringify(jobs.held)}`);
  const lost = Object.keys(jobs.refused);
  must(lost.length === 0, `jobs were refused and not held: ${lost.join(", ")}`);
  must(manifest.storage.missing.length === 0, "a stored file is missing");
  const attempts = load("load.json");
  const tables = await readTables(join(directory, "convex.zip"));
  const problems = checkLoad(attempts, tables, freeze.frozenAt);
  must(problems.length === 0, problems.join("\n"));
  const crossed = attempts.filter(
    ({ sentAt, doneAt }) => sentAt < freeze.frozenAt && doneAt > freeze.frozenAt,
  );
  console.log(`${attempts.length} requests match the export; ${crossed.length} crossed the freeze`);
  console.log(`cut short: ${identity.usersWithoutSignIn} sign-ups`);
}

/** Compares the export with one taken from the restored server. */
async function same(before, after) {
  const [left, right] = await Promise.all(
    [before, after].map((directory) => readTables(join(directory, "convex.zip"))),
  );
  const problems = differentTables(left, right);
  must(problems.length === 0, problems.join("\n"));
  console.log(`${left.size} tables are identical after the restore`);
}

/** Writes work again after a rollback. */
async function reopened() {
  const state = load("state.json");
  const config = await publicConfig();
  must(config.bridge.phase === "open", "the server is still frozen");
  must(config.clientVersion.minClientVersion === null, "the 1.x clients are still gated");
  await send(state, state.owner, state.general, "Open again");
  await signUp(newPerson(`after-${randomUUID().slice(0, 8)}`));
  save("state.json", state);
  console.log("messages and sign-ups work again");
}

const COMMANDS = new Map([
  ["seed", seed],
  ["check", check],
  ["accounts", accounts],
  ["traffic", traffic],
  ["keep-session", keepSession],
  ["draining", draining],
  ["frozen", frozen],
  ["exported", exported],
  ["same", same],
  ["reopened", reopened],
]);

const [name, ...args] = process.argv.slice(2);
const command = COMMANDS.get(name);
if (command === undefined || [WEB, SITE, DIRECTORY].includes(undefined)) {
  console.error(`usage: bridge-rehearsal.mjs <${[...COMMANDS.keys()].join("|")}>`);
  process.exitCode = 2;
} else {
  try {
    await command(...args);
  } catch (error) {
    console.error(`FAILED ${name}: ${error.message}`);
    process.exitCode = 1;
  }
}
