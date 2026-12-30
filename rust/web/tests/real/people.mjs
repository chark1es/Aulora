import { createHmac, randomUUID } from "node:crypto";
import { expect, test as base } from "@playwright/test";
import { watch } from "../support.mjs";

export { expect };
export const SITE = "https://localhost:38443";
export const PASSWORD = "a-long-Fixture-passphrase-1";
export const OWNER = { email: "owner@example.test", name: "Mira Solen" };
export const phone = () => base.info().project.name.endsWith("-phone");
export const measure = (name, value) =>
  base.info().annotations.push({ type: `measure:${name}`, description: String(value) });

/**
 * What a saved file is called. WebKit on Linux puts `_` in place of each blank: that is
 * libsoup, which no Apple device has (microsoft/playwright#44130).
 */
export const asSaved = (name) =>
  base.info().project.name.startsWith("webkit") && process.platform === "linux"
    ? name.replaceAll(" ", "_")
    : name;

/** Says something to the stage in front of the server. */
export async function stage(context, name, body = {}) {
  const answer = await context.request.post(`${SITE}/test/${name}`, { data: body });
  expect(answer.ok()).toBe(true);
  return answer.json();
}

/**
 * Nothing of a file that this person sends arrives until the test calls what it gets here, or
 * ends. It is held up in front of the server, and not in the browser: see `stage.mjs`.
 */
export async function holdUploads(person) {
  await stage(person.context, "uploads", { on: true });
  return () => stage(person.context, "uploads", { on: false });
}

/** The code of the newest letter to an address. */
export async function mailed(context, to, pattern) {
  let found;
  await expect
    .poll(async () => {
      const letters = await stage(context, "mail", { to });
      found = letters.map((letter) => pattern.exec(letter)?.[1]).filter(Boolean).at(-1);
      return found;
    })
    .toBeTruthy();
  return found;
}
/** What an authenticator shows, now or some steps later. */
export function authenticator(secret, later = 0) {
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  const bits = [...secret.replace(/[\s=]/g, "")]
    .map((letter) => letters.indexOf(letter).toString(2).padStart(5, "0"))
    .join("");
  const key = Buffer.from(bits.match(/.{8}/g).map((byte) => Number.parseInt(byte, 2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30_000) + later));
  const hash = createHmac("sha1", key).update(counter).digest();
  const at = hash[19] & 15;
  return String((hash.readUInt32BE(at) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

export const CODE = /^\s*(\d{8})\s*$/m;

/**
 * A name that nobody else has. Every test makes people in the same workspace, and a list of people
 * says of two with one name since when each is there.
 */
export const only = (name) => `${name} ${randomUUID().slice(0, 6)}`;

/** Someone with a browser of their own. */
export class Person {
  constructor(context, user) {
    this.context = context;
    this.user = user;
  }

  async post(path, data) {
    const answer = await this.context.request.post(`${SITE}${path}`, {
      data,
      headers: { origin: SITE },
    });
    const body = await answer.json();
    if (!answer.ok()) {
      const error = new Error(`${path}: ${answer.status()} ${JSON.stringify(body)}`);
      throw Object.assign(error, { failure: body });
    }
    return body;
  }
  ask(name, args = {}) {
    return this.post(`/v2/query/${name}`, args);
  }
  run(name, args = {}) {
    return this.post("/v2/command", { op: randomUUID(), epoch: Date.now(), name, args });
  }
  say(channel, body, more = {}) {
    return this.run("chat.send", { channel, body, ...more });
  }

  /** Opens an address of the client, and waits until the client runs. */
  async open(path = "/") {
    this.page = await this.context.newPage();
    await this.page.goto(path);
    await expect(this.page.locator("#starting")).toHaveCount(0, { timeout: 30_000 });
    return this.page;
  }
}

async function claim(owner) {
  const setup = await (await owner.context.request.get(`${SITE}/v2/setup`)).json();
  const { email, name } = OWNER;
  if (setup.claimed) {
    const found = await owner.post("/v2/auth/sign-in", { email, password: PASSWORD });
    owner.user = found.user;
  } else {
    const claimed = await owner.post("/v2/setup/claim", {
      token: "fixture-setup-token",
      workspace: "Ridgeline",
      email,
      password: PASSWORD,
      name,
    });
    owner.user = claimed.user;
  }
  if (!setup.complete) {
    await owner.post("/v2/admin/mail", MAIL);
    await owner.post("/v2/admin/mail/test", { to: email });
  }
}
const MAIL = {
  provider: "smtp",
  sender: "Ridgeline <aulora@example.test>",
  host: "127.0.0.1",
  port: 38025,
  tls: "none",
};

let count = 0;
/** An address that no other test uses. */
export const fresh = (name) => `${name}-${++count}-${Date.now().toString(36)}@example.test`;

export const test = base.extend({
  /** No test passes with a crash in any of its browsers. */
  crashes: [
    async ({}, use) => {
      const crashes = [];
      await use(crashes);
      expect(crashes).toEqual([]);
    },
    { auto: true },
  ],
  context: async ({ context, crashes }, use) => {
    watch(context, crashes);
    await use(context);
  },
  /** The first owner, signed in. */
  owner: async ({ browser, contextOptions, crashes }, use) => {
    const context = await browser.newContext(contextOptions);
    watch(context, crashes);
    const owner = new Person(context);
    await claim(owner);
    await use(owner);
    // Also after a test that failed. What is still held up belongs to it, and goes nowhere.
    await stage(context, "uploads", { on: false, lost: true });
    await stage(context, "outage", { on: false });
    await stage(context, "mute", { on: false });
    await stage(context, "hold");
    await stage(context, "lose");
    await stage(context, "limit", { on: false });
    await stage(context, "drop");
    await stage(context, "calls", { on: false });
    await stage(context, "slow");
    await context.close();
  },
  /** Makes a new member with their own browser: `await member("Theo Park")`. */
  member: async ({ browser, contextOptions, owner, crashes }, use) => {
    const open = [];
    await owner.run("access.update_settings", { signupEnabled: true, inviteOnly: false });
    await use(async (name) => {
      const context = await browser.newContext(contextOptions);
      watch(context, crashes);
      open.push(context);
      const person = new Person(context);
      const email = fresh(name.split(" ")[0].toLowerCase());
      const { proof } = await person.post("/v2/auth/register", { email, password: PASSWORD, name });
      const code = await mailed(context, email, CODE);
      const found = await person.post("/v2/auth/verify", { proof, code });
      Object.assign(person, { user: found.user, email });
      return person;
    });
    for (const context of open) await context.close();
  },
  /** A new public channel, or a private one with these people. */
  newChannel: async ({ owner }, use) => {
    await use((name, members) =>
      owner.run("access.create_channel", {
        kind: "text",
        name: `${name}-${++count}`,
        private: !!members,
        members: (members ?? []).map((one) => one.user),
      }),
    );
  },
});

export const view = (page) => page.locator("[data-view]:not([inert])");
export const heading = (page) => view(page).getByRole("heading", { level: 1 });
/** The page's title. A number before it says what waits, which other tests can have left. */
export const titled = (name) => new RegExp(`^(\\(\\d+\\) )?${name} · Aulora$`);
export const messages = (page) => view(page).getByRole("list", { name: "Messages" });
/** The row with this text. */
export const row = (page, text) => messages(page).getByRole("listitem").filter({ hasText: text });
export const composer = (page) => view(page).getByRole("textbox", { name: /^Message / });
/** Keeps the server's answers to commands from the page until `release`. */
export async function slow(person) {
  const held = [];
  let holds = false;
  await person.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    page.connectToServer().onMessage((message) => {
      if (holds && JSON.parse(message).type === "done") held.push(() => page.send(message));
      else page.send(message);
    });
  });
  return {
    held,
    hold: () => {
      holds = true;
    },
    release: () => {
      holds = false;
      for (const send of held.splice(0)) send();
    },
  };
}

/** Another tab has changed the account of this browser, without signing out first. */
export async function replace(person, other) {
  const second = await person.context.newPage();
  await second.goto("/people");
  await expect(heading(second)).toHaveText("People");
  await person.post("/v2/auth/sign-in", { email: other.email, password: PASSWORD });
  await second.evaluate(() => localStorage.setItem("aulora.signed-in", "another"));
}
export async function write(page, text) {
  await composer(page).fill(text);
  await composer(page).press("Enter");
}
/** Opens the actions of a message and chooses one. */
export async function choose(page, text, action) {
  const own = row(page, text).last();
  await own.getByRole("button", { name: /^Actions for/ }).click();
  await page.getByRole("dialog").getByRole("button", { name: action, exact: true }).click();
}
/** Chooses something from the channel's own menu. */
export async function menu(page, action) {
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  await page.getByRole("dialog").getByRole("button", { name: action, exact: true }).click();
}
