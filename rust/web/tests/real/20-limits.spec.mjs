// What happens at the edge of what a browser gives: without storage, with a full disk, after
// weeks without the server, with an older client in an open page, and after many pages.
import {
  PASSWORD,
  SITE,
  choose,
  composer,
  expect,
  heading,
  measure,
  only,
  row,
  stage,
  test,
  view,
  write,
} from "./people.mjs";

/** Goes somewhere in the client without loading the page again. */
const go = async (page, path) => {
  await page.evaluate((path) => {
    const link = document.createElement("a");
    link.href = path;
    document.querySelector("[data-view]:not([inert])").append(link);
    link.click();
    link.remove();
  }, path);
  await expect(page).toHaveURL(new RegExp(`${path}$`));
};
/** From now on the page can be told that weeks have gone by: `window.shift` is in milliseconds. */
const canWait = (person) =>
  person.context.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });

test("a page that loses its server while it starts says so, and goes on by itself", async ({ owner }) => {
  // The server says which version it is, and then no connection comes about.
  await stage(owner.context, "outage", { on: true, only: "sync" });
  const page = await owner.open("/people");
  await expect(page.getByText("Can't reach the server. Aulora keeps trying.")).toBeVisible();
  await stage(owner.context, "outage", { on: false });
  await expect(heading(page)).toHaveText("People", { timeout: 60_000 });
});

/** The kinds of "no" that browsers have for a page's storage. */
const REFUSALS = {
  "a database that can't be opened": () => {
    indexedDB.open = () => {
      throw new DOMException("The operation is insecure", "SecurityError");
    };
  },
  "neither a database nor local storage": () => {
    const no = () => {
      throw new DOMException("The operation is insecure", "SecurityError");
    };
    Object.defineProperty(window, "localStorage", { get: no });
    Object.defineProperty(window, "sessionStorage", { get: no });
    indexedDB.open = no;
  },
};
for (const [name, refuse] of Object.entries(REFUSALS)) {
  test(`${name} costs only what outlives the tab`, async ({ owner, newChannel }) => {
    const id = await newChannel("no-storage");
    await owner.context.addInitScript(refuse);
    const page = await owner.open(`/chat/${id}`);
    await expect(page.getByText(/^This tab can't keep unsent work/)).toBeVisible();
    await write(page, "It still works");
    await expect(row(page, "It still works")).toBeVisible();
    await page.goto("/settings/appearance");
    await view(page).getByRole("radio", { name: "Light" }).check();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    // Signing out ends the session, also where the page can't write down that it has begun.
    await page.goto("/settings");
    await view(page).getByRole("button", { name: "Sign out" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
    const title = page.getByRole("heading", { level: 1 });
    await expect(title).toHaveText("Sign in to Aulora", { timeout: 30_000 });
    await expect(owner.ask("identity.me")).rejects.toThrow(/401/);
    await page.reload();
    await expect(title).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  });
}

test("a tab that can't open its store leaves it to the next tab", async ({ owner }) => {
  const memory = (page) => page.getByText(/^This tab can't keep unsent work/);
  const first = await owner.context.newPage();
  await first.addInitScript(REFUSALS["a database that can't be opened"]);
  await first.goto("/people");
  await expect(memory(first)).toBeVisible({ timeout: 30_000 });
  const second = await owner.open("/people");
  await expect(heading(second)).toHaveText("People");
  await expect(memory(second)).toHaveCount(0);
});

test("a full disk is said, costs nothing in the open page, and is mended by itself", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("full-disk");
  await owner.context.addInitScript(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (...args) {
      if (window.full) throw new DOMException("There is no room", "QuotaExceededError");
      return put.apply(this, args);
    };
  });
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  await page.evaluate(() => (window.full = true));
  const notice = page.getByText(/^This browser can't store your work right now/);
  await composer(page).fill("half a thought");
  await expect(notice).toBeVisible();
  await page.evaluate(() => (window.full = false));
  await expect(notice).toHaveCount(0, { timeout: 60_000 });
  await page.reload();
  await expect(composer(page)).toHaveValue("half a thought");
});

test("a draft outlasts weeks without the server", async ({ owner, newChannel }) => {
  const [one, other] = [await newChannel("weeks"), await newChannel("weeks")];
  const more = [];
  for (let n = 0; n < 6; n++) more.push(await newChannel("weeks"));
  await owner.context.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });
  const page = await owner.open(`/chat/${one}`);
  await composer(page).fill("Written before the journey");
  const go = async (id) => {
    await page.evaluate((path) => {
      const link = document.createElement("a");
      link.href = path;
      document.querySelector("[data-view]:not([inert])").append(link);
      link.click();
      link.remove();
    }, `/chat/${id}`);
    await expect(page).toHaveURL(new RegExp(id));
  };
  // The page of that channel goes, so that it has to read its draft again.
  await page.goto(`/chat/${other}`);
  await expect(composer(page)).toHaveValue("");
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // Nothing that is stored can be read after two weeks, until the server says yes again.
  await page.evaluate(() => (window.shift = 15 * 24 * 60 * 60 * 1000));
  await go(one);
  await expect(composer(page)).toHaveValue("");
  await composer(page).fill("And after it");
  // More pages than stay open. This one has words that are nowhere else.
  for (const id of more) await go(id);
  await stage(owner.context, "outage", { on: false });
  await expect(page.getByText(/^Reconnecting/)).toHaveCount(0, { timeout: 60_000 });
  await go(one);
  await expect(composer(page)).toHaveValue("Written before the journey\n\nAnd after it", { timeout: 30_000 });
});

test("a change to a note outlasts weeks without the server", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const id = await owner.run("notes.create", { title: only("Journey"), body: "Packed" });
  await canWait(owner);
  const page = await owner.open(`/notes/${id}`);
  const words = view(page).getByRole("textbox", { name: "Text, with Markdown" });
  await view(page).getByRole("button", { name: "Edit", exact: true }).click();
  await words.fill("Written before the journey");
  // Before it saves itself.
  await page.goto("/notes");
  await expect(heading(page)).toHaveText("Notes");
  expect((await owner.ask("notes.note", { note: id })).body).toBe("Packed");
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // Nothing that is stored can be read after two weeks, until the server says yes again.
  await page.evaluate(() => (window.shift = 15 * 24 * 60 * 60 * 1000));
  await go(page, `/notes/${id}`);
  await expect(words).toHaveCount(0);
  await stage(owner.context, "outage", { on: false });
  await expect(page.getByText(/^Reconnecting/)).toHaveCount(0, { timeout: 60_000 });
  await expect(words).toHaveValue("Written before the journey", { timeout: 30_000 });
});

test("two texts of a note that was deleted are given up one after the other", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const id = await owner.run("notes.create", { title: only("Hut"), body: "Packed" });
  const others = [];
  for (const title of ["Boat", "Raft"]) {
    others.push(await owner.run("notes.create", { title: only(title), body: "Afloat" }));
  }
  test.setTimeout(180_000);
  await canWait(owner);
  const page = await owner.open(`/notes/${id}`);
  const words = view(page).getByRole("textbox", { name: "Text, with Markdown" });
  const edit = () => view(page).getByRole("button", { name: "Edit", exact: true }).click();
  await edit();
  await words.fill("Written before the journey");
  // The second time nobody has chosen yet, and the same is written again before the store says what
  // it has. The one behind it still has to be there.
  for (const other of others) {
    // Before it saves itself.
    await page.goto(`/notes/${other}`);
    await edit();
    await expect(words).toHaveValue("Afloat");
    // For the store, two weeks are over with this letter, and it stays closed until the server is
    // reached anew. The connection doesn't notice, so the note itself still comes.
    await words.evaluate(async (area) => {
      window.shift = 15 * 24 * 60 * 60 * 1000;
      area.value = "Afloat!";
      area.dispatchEvent(new InputEvent("input", { bubbles: true }));
      await new Promise((resolve) => setTimeout(resolve, 0));
      window.shift = 0;
    });
    await go(page, `/notes/${id}`);
    await expect(view(page).getByText("Packed", { exact: true })).toBeVisible();
    await expect(words).toHaveCount(0);
    await stage(owner.context, "outage", { on: true });
    await expect(page.getByText(/^Reconnecting/)).toBeVisible();
    await edit();
    await words.fill("Written after it");
    await stage(owner.context, "outage", { on: false });
    // Both are there, and nobody has chosen.
    await expect(view(page).getByRole("button", { name: "Take the earlier one" })).toBeVisible({ timeout: 60_000 });
    await expect(words).toHaveValue("Written after it");
    // The browser stores it a moment after that.
    await page.waitForTimeout(1_000);
  }
  await owner.run("notes.delete", { note: id });
  await expect(heading(page)).toHaveText("Not available");
  const left = view(page).getByRole("group", { name: "What you wrote" });
  const discard = view(page).getByRole("button", { name: "Discard it" });
  await expect(left).toContainText("Written after it");
  await discard.click();
  await expect(left).toContainText("Written before the journey");
  await expect(left).not.toContainText("Written after it");
  await discard.click();
  await expect(left).toHaveCount(0);
  for (const note of others) await owner.run("notes.delete", { note });
});

test("an answer that comes after its page is gone breaks nothing", async ({
  owner,
  member,
  newChannel,
  browser,
  contextOptions,
}) => {
  const theo = await member("Theo Park");
  const channels = [];
  for (let n = 0; n < 6; n++) channels.push(await newChannel("gone"));
  const other = await browser.newContext(contextOptions);
  const data = { email: theo.email, password: PASSWORD };
  const signed = await other.request.post(`${SITE}/v2/auth/sign-in`, { data, headers: { origin: SITE } });
  expect(signed.ok()).toBe(true);
  const page = await theo.open("/settings");
  const list = view(page).getByRole("region", { name: "Where you're signed in" });
  const end = list.getByRole("button", { name: /^End the session of/ });
  await expect(end).toHaveCount(1);
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await end.click();
  // More pages than stay open, so the settings are gone.
  for (const id of channels) await go(page, `/chat/${id}`);
  await stage(owner.context, "outage", { on: false });
  const sessions = async () => (await theo.ask("identity.sessions")).length;
  await expect.poll(sessions, { timeout: 60_000 }).toBe(1);
  // The client is still there. Whatever stops it also fails this test.
  await page.waitForTimeout(1_000);
  await composer(page).fill("still here");
  await go(page, `/chat/${channels[0]}`);
  await expect(composer(page)).toHaveValue("");
  await other.close();
});

test("a reply outlasts weeks without the server, also when its thread is closed", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("closed");
  const { id: thread } = await owner.say(id, "Which map do we print?");
  await owner.context.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });
  const page = await owner.open(`/chat/${id}/thread/${thread}`);
  const panel = view(page).getByRole("region", { name: "Thread" });
  const reply = panel.getByRole("textbox", { name: /^Reply in the thread/ });
  await expect(reply).toBeVisible();
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // Nothing can be stored after two weeks, until the server says yes again.
  await page.evaluate(() => (window.shift = 15 * 24 * 60 * 60 * 1000));
  await reply.fill("Written far away");
  await panel.getByRole("button", { name: "Close thread" }).click();
  await expect(panel).toHaveCount(0);
  await stage(owner.context, "outage", { on: false });
  await expect(page.getByText(/^Reconnecting/)).toHaveCount(0, { timeout: 60_000 });
  await choose(page, "Which map", "Open thread");
  await expect(reply).toHaveValue("Written far away");
});

test("many pages one after the other leave nothing behind", async ({ owner, newChannel, browserName }) => {
  test.skip(browserName !== "chromium", "Only Chromium counts what a page holds.");
  test.setTimeout(180_000);
  for (const addon of ["kanban", "notes"]) await owner.run("access.set_addon", { addon, enabled: true });
  const channels = [];
  for (let n = 0; n < 8; n++) {
    const id = await newChannel("round");
    for (let m = 0; m < 5; m++) await owner.say(id, `Message ${m}`);
    channels.push(id);
  }
  const board = await owner.run("board.create", { name: "Round" });
  for (let n = 0; n < 20; n++) {
    await owner.run("board.create_card", { board, column: "todo", title: `Card ${n}` });
  }
  const page = await owner.open("/chat");
  const session = await page.context().newCDPSession(page);
  await session.send("Performance.enable");
  const places = [...channels.map((id) => `/chat/${id}`), `/board/${board}`, "/notes", "/people", "/settings", "/drive"];
  const round = async () => {
    for (const path of places) {
      // Without loading the page again.
      await view(page).evaluate((shown, path) => {
        const link = document.createElement("a");
        link.href = path;
        shown.append(link);
        link.click();
        link.remove();
      }, path);
      await expect(page).toHaveURL(new RegExp(`${path}$`));
      await expect(heading(page)).not.toBeEmpty();
      await expect(view(page).getByText("Loading…")).toHaveCount(0);
    }
  };
  const held = async () => {
    for (let n = 0; n < 3; n++) await session.send("HeapProfiler.collectGarbage");
    const { metrics } = await session.send("Performance.getMetrics");
    const of = (name) => metrics.find((one) => one.name === name).value;
    return { nodes: of("Nodes"), listeners: of("JSEventListeners"), heap: of("JSHeapUsedSize") };
  };
  // Everything is loaded and as many views stay as may.
  for (let n = 0; n < 2; n++) await round();
  const before = await held();
  for (let n = 0; n < 6; n++) await round();
  const after = await held();
  for (const [name, value] of Object.entries(after)) measure(`rounds-${name}`, `${before[name]} to ${value}`);
  // 78 more views were opened. Each has hundreds of nodes, so a leak is far above this.
  expect(after.nodes).toBeLessThan(before.nodes * 1.3 + 500);
  expect(after.listeners).toBeLessThan(before.listeners * 1.3 + 200);
  await owner.run("board.delete", { board });
});

test("something that isn't sent keeps only its own page", async ({ owner, newChannel }) => {
  const channels = [];
  for (let n = 0; n < 12; n++) channels.push(await newChannel("passing"));
  const page = await owner.open(`/chat/${channels[0]}`);
  await expect(composer(page)).toBeVisible();
  const file = { name: "map.txt", mimeType: "text/plain", buffer: Buffer.from("Up") };
  await view(page).getByLabel("Attach files").setInputFiles([file]);
  await expect(view(page).getByText("Ready")).toBeVisible();
  const go = async (path) => {
    // Without loading the page again.
    await view(page).evaluate((shown, path) => {
      const link = Object.assign(document.createElement("a"), { href: path });
      shown.append(link);
      link.click();
      link.remove();
    }, path);
    await expect(page).toHaveURL(new RegExp(`${path}$`));
    await expect(composer(page)).toBeVisible();
  };
  const kept = page.locator("[data-view]");
  for (const id of channels.slice(1)) await go(`/chat/${id}`);
  await expect(kept).toHaveCount(5);
  // The file is still there.
  await go(`/chat/${channels[0]}`);
  await expect(view(page).getByText("Ready")).toBeVisible();
  // Once it is sent, its page goes like any other.
  await write(page, "The map");
  await expect(view(page).getByText("Ready")).toHaveCount(0);
  await view(page).evaluate((shown) => (shown.dataset.first = "yes"));
  for (const id of channels.slice(1, 8)) await go(`/chat/${id}`);
  await expect(kept).toHaveCount(5);
  await expect(page.locator("[data-first]")).toHaveCount(0);
});

test("a workspace with 300 channels opens, and one of them is found", async ({ owner }) => {
  test.setTimeout(180_000);
  const COUNT = 300;
  const ids = [];
  /** A few at a time, so that the server isn't what is measured. */
  const each = async (work) => {
    const left = Array.from({ length: COUNT }, (_, n) => n).values();
    const some = async () => {
      for (const n of left) await work(n);
    };
    await Promise.all(Array.from({ length: 12 }, some));
  };
  await each(async (n) => {
    const name = `trail-${String(n).padStart(3, "0")}`;
    ids[n] = await owner.run("access.create_channel", { kind: "text", name, private: false, members: [] });
  });
  const page = await owner.open("/chat");
  const link = page.locator(`a[href="/chat/${ids[COUNT - 1]}"]`).first();
  const begun = Date.now();
  await page.reload();
  await expect(link).toBeAttached({ timeout: 30_000 });
  const took = Date.now() - begun;
  measure("channels-300-open-ms", took);
  expect(took).toBeLessThan(10_000);
  await page.keyboard.press(
    await page.getByRole("button", { name: /^Go to/ }).filter({ visible: true }).getAttribute("aria-keyshortcuts"),
  );
  const jump = page.getByRole("dialog", { name: "Go to" });
  await jump.getByRole("combobox").fill("trail-299");
  await expect(jump.getByRole("option", { selected: true })).toContainText("trail-299");
  await page.keyboard.press("Enter");
  await expect(heading(page)).toHaveText("trail-299");
  // The other tests go on without them.
  await each((n) => owner.run("access.archive_channel", { channel: ids[n], archived: true }));
});

test("a message whose file is gone gives its words back", async ({ owner, newChannel }) => {
  const id = await newChannel("words");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  const file = { name: "map.txt", mimeType: "text/plain", buffer: Buffer.from("Up") };
  await view(page).getByLabel("Attach files").setInputFiles([file]);
  await expect(view(page).getByText("Ready")).toBeVisible();
  // The server refuses it for good, as it does once it has cleared a file that nobody took.
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await write(page, "With a map that is gone");
  const waits = view(page).getByRole("list", { name: "Not sent yet" });
  await expect(waits).toContainText("With one file");
  await owner.run("access.archive_channel", { channel: id, archived: true });
  await stage(owner.context, "outage", { on: false });
  const failed = waits.getByRole("listitem");
  await expect(failed.getByRole("button", { name: "Try again" })).toBeVisible({ timeout: 30_000 });
  await failed.getByRole("button", { name: "Change it" }).click();
  await expect(waits).toHaveCount(0);
  await owner.run("access.archive_channel", { channel: id, archived: false });
  await expect(composer(page)).toHaveValue("With a map that is gone");
});
