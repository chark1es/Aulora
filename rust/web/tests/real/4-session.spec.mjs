// Whose session it is. Every tab has the same cookie, and no page can read it.
import {
  CODE,
  PASSWORD,
  Person,
  choose,
  composer,
  expect,
  fresh,
  heading,
  mailed,
  replace,
  row,
  stage,
  test,
  view,
  write,
} from "./people.mjs";

const title = (page) => page.getByRole("heading", { level: 1 });
const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const bodies = async (owner, channel) => {
  const question = { channel, from: { type: "newest" } };
  return (await owner.ask("chat.history", question)).messages.map((m) => [m.author, m.body]);
};
async function signOut(page) {
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await view(page).getByRole("button", { name: "Sign out" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
}
async function signIn(page, person) {
  await page.getByRole("textbox", { name: "Email", exact: true }).fill(person.email);
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}
/** Gives the browser another person's session behind the page's back. */
const become = (context, person) =>
  context.post("/v2/auth/sign-in", { email: person.email, password: PASSWORD });

test("signing out without a server sends nothing, and is finished later", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("leaving");
  const page = await theo.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await write(page, "never sent");
  await composer(page).fill("a private draft");
  await signOut(page);
  await expect(title(page)).toHaveText("Signing out");
  await expect(page.getByText(/The server can't be reached to end your session/)).toBeVisible();
  await stage(owner.context, "asked");
  // Longer than the first few tries of a connection that goes on.
  await page.waitForTimeout(12_000);
  const asked = await stage(owner.context, "asked");
  expect([...new Set(asked)]).toEqual(["/v2/auth/sign-out"]);

  // The page is closed and opened again before the server is back.
  await stage(owner.context, "outage", { on: false });
  await page.goto("/");
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(theo.ask("identity.me")).rejects.toThrow(/401/);
  expect(await bodies(owner, id)).toEqual([]);

  await signIn(page, theo);
  await expect(heading(page)).toHaveText("Chat");
  await page.goto(`/chat/${id}`);
  await expect(composer(page)).toHaveValue("");
  await expect(view(page).getByRole("list", { name: "Not sent yet" })).toHaveCount(0);
  expect(await bodies(owner, id)).toEqual([]);
});

test("a sign-out that is finished later leaves the next person signed in", async ({
  owner,
  member,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const page = await theo.open("/people");
  await expect(heading(page)).toHaveText("People");
  await stage(owner.context, "outage", { on: true });
  await signOut(page);
  await expect(page.getByText(/The server can't be reached to end your session/)).toBeVisible();
  await page.close();
  await stage(owner.context, "outage", { on: false });
  await become(theo, nora);
  const next = await theo.open("/");
  await expect(heading(next)).toHaveText("Chat", { timeout: 30_000 });
  // Longer than the server takes to answer a sign-out.
  await next.waitForTimeout(4_000);
  expect((await theo.ask("identity.me")).email).toBe(nora.email);
  await rail(next).getByRole("link", { name: "Settings" }).click();
  await expect(view(next).getByText(nora.email)).toBeVisible();
});

test("another account in the same browser sends nothing of the first", async ({
  owner,
  member,
  newChannel,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const id = await newChannel("two-accounts");
  const question = await owner.say(id, "Who is there?");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "Who is there?")).toBeVisible();
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // One waits in the outbox, and the other only in the page.
  await write(page, "Theo waits");
  await choose(page, "Who is there?", "thumbs up");
  await become(theo, nora);
  await stage(owner.context, "outage", { on: false });

  // It says so first, and shows nothing of either account.
  await expect(title(page)).toHaveText("Someone else is signed in now", { timeout: 45_000 });
  await expect(page.getByText(nora.email)).toBeVisible();
  await expect(page.getByText("Who is there?")).toHaveCount(0);
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(heading(page)).toHaveText("Chat");
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await expect(view(page).getByText(nora.email)).toBeVisible();
  await rail(page).getByRole("link", { name: /^Chat/ }).click();
  await page.waitForTimeout(3_000);
  expect(await bodies(owner, id)).toEqual([[owner.user, "Who is there?"]]);
  const [asked] = await owner.ask("chat.messages", { messages: [question.id] });
  expect(asked.reactions).toEqual([]);

  // Theo's message waited for Theo.
  await become(theo, theo);
  await page.goto(`/chat/${id}`);
  await expect(row(page, "Theo waits")).toHaveCount(1);
  expect(await bodies(owner, id)).toEqual([
    [owner.user, "Who is there?"],
    [theo.user, "Theo waits"],
  ]);
});

/** What this browser has kept of whoever is signed in. */
const kept = (page) =>
  page.evaluate(async () => {
    const databases = (await indexedDB.databases()).map(({ name }) => name);
    return { databases, keys: Object.keys(localStorage) };
  });
const DELETING = "aulora.deleting";

/** What says nothing about anybody, and stays: see `own.rs`. */
const STAYS = ["aulora.theme", "aulora.ownSide", "aulora.unicode", "aulora.signed-in"];
/** Everything that a page can keep, by its name, and what is in the databases. */
const everything = (page) =>
  page.evaluate(async () => {
    const wait = (request) =>
      new Promise((done, fail) => {
        request.onsuccess = () => done(request.result);
        request.onerror = () => fail(request.error);
      });
    let cells = 0;
    let secrets = 0;
    for (const { name } of await indexedDB.databases()) {
      const database = await wait(indexedDB.open(name));
      if (database.objectStoreNames.length > 0) {
        const read = database.transaction([...database.objectStoreNames]);
        cells += await wait(read.objectStore("cells").count());
        const keys = await wait(read.objectStore("keys").getAllKeys());
        secrets += keys.filter((key) => key !== "mark").length;
      }
      database.close();
    }
    return { local: Object.keys(localStorage), tab: Object.keys(sessionStorage), cells, secrets };
  });
/** Fills in what a person can leave here. The last one stands for a key that comes later. */
const leaves = (page) =>
  page.evaluate(() => {
    localStorage.setItem("aulora.devices", '{"backgroundEffect":"image","backgroundImage":"custom"}');
    localStorage.setItem("aulora.background", "data:image/png;base64,iVBORw0KGgo=");
    localStorage.setItem("aulora.notices", "{}");
    localStorage.setItem("aulora.servers", '[{"name":"Lodge","address":"https://lodge.example.test"}]');
    localStorage.setItem("aulora.push-later", "1");
    localStorage.setItem("aulora.comes-later", "something");
    localStorage.setItem("aulora.theme", "dark");
    sessionStorage.setItem("aulora.muted", "a-call");
    sessionStorage.setItem("aulora.comes-later", "something");
  });

test("signing out leaves nothing of a person in the browser", async ({ member, newChannel }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const place = `/chat/${await newChannel("left-behind")}`;
  const page = await theo.open(place);
  await composer(page).fill("a private draft");
  await expect.poll(async () => (await everything(page)).cells).toBeGreaterThan(0);
  await leaves(page);
  await page.reload();
  await expect(composer(page)).toHaveValue("a private draft", { timeout: 30_000 });
  await signOut(page);
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  const nothing = async () => {
    const left = await everything(page);
    left.local = left.local.filter((key) => !STAYS.includes(key));
    // One says that nothing may be read here until this account signs in again.
    left.cells = Math.max(left.cells - 1, 0);
    return left;
  };
  await expect.poll(nothing).toEqual({ local: [], tab: [], cells: 0, secrets: 0 });
  expect(await page.evaluate(() => localStorage.getItem("aulora.theme"))).toBe("dark");

  // Without the server at first, and finished by the next page.
  await signIn(page, theo);
  await expect(rail(page)).toBeVisible({ timeout: 30_000 });
  await leaves(page);
  await stage(theo.context, "outage", { on: true });
  await signOut(page);
  await expect(title(page)).toHaveText("Signing out");
  await stage(theo.context, "outage", { on: false });
  await page.reload();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 45_000 });
  await expect.poll(nothing).toEqual({ local: [], tab: [], cells: 0, secrets: 0 });

  // Whoever comes without the last one having signed out finds nothing of theirs either.
  await signIn(page, theo);
  await expect(rail(page)).toBeVisible({ timeout: 30_000 });
  await leaves(page);
  await become(theo, nora);
  await page.goto("/settings/appearance");
  await expect(heading(page)).toHaveText("Appearance", { timeout: 30_000 });
  // All of the page is here, and with it whatever it would store.
  await expect(view(page).getByRole("radio", { name: "Light" })).toBeVisible();
  const { local } = await everything(page);
  for (const key of ["devices", "background", "servers", "comes-later"]) {
    expect(local).not.toContain(`aulora.${key}`);
  }
});

test("signing out leaves no words of a person on the page", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("spoken");
  const page = await theo.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  await owner.say(id, "The key is under the third stone");
  await expect(row(page, "third stone")).toBeVisible();
  const body = page.locator("body");
  // A screen reader hears it from a place that belongs to no view.
  const spoken = page.locator("body > .quiet");
  await expect(spoken).toContainText("third stone");
  await rail(page).getByRole("link", { name: "Settings" }).click();
  // What a refusal says stays until somebody dismisses it.
  await view(page).getByRole("textbox", { name: "Name", exact: true }).fill("x".repeat(500));
  await view(page).getByRole("button", { name: "Save the name" }).click();
  await expect(page.getByRole("button", { name: "Dismiss" })).toBeVisible();
  await signOut(page);
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(spoken).toBeEmpty();
  await expect(page.getByRole("button", { name: "Dismiss" })).toHaveCount(0);
  await expect(body).not.toContainText("third stone");
});

/** Opens a channel whose store can't be read, because something in it is damaged. */
async function unreadable(theo, channel) {
  const page = await theo.open(`/chat/${channel}`);
  await composer(page).fill("a private draft");
  await expect.poll(async () => (await everything(page)).cells).toBeGreaterThan(0);
  await page.evaluate(async () => {
    const wait = (request) =>
      new Promise((done, fail) => {
        request.onsuccess = () => done(request.result);
        request.onerror = () => fail(request.error);
      });
    const [{ name }] = await indexedDB.databases();
    const database = await wait(indexedDB.open(name));
    const cells = database.transaction("cells", "readwrite").objectStore("cells");
    await wait(cells.put(new Uint8Array([2]), new Uint8Array([1])));
    database.close();
  });
  await page.reload();
  await expect(page.getByText(/^Aulora can't read what it stored/)).toBeVisible({ timeout: 30_000 });
  return page;
}

test("signing out deletes what this browser can't read any more", async ({ member, newChannel }) => {
  const page = await unreadable(await member("Theo Park"), await newChannel("unreadable"));
  await signOut(page);
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  expect((await kept(page)).databases).toEqual([]);
});

test("a store that is gone only after signing out doesn't begin again", async ({ member, newChannel }) => {
  const theo = await member("Theo Park");
  const page = await unreadable(theo, await newChannel("unreadable"));
  // As long as another page has it open, the browser doesn't delete it.
  const other = await theo.context.newPage();
  await other.goto("/licences.html");
  await other.evaluate(async () => {
    const [{ name }] = await indexedDB.databases();
    window.held = await new Promise((done, fail) => {
      const request = indexedDB.open(name);
      request.onsuccess = () => done(request.result);
      request.onerror = () => fail(request.error);
    });
  });
  await page.getByRole("button", { name: "Delete it and continue" }).click();
  await signOut(page);
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await other.evaluate(() => window.held.close());
  const databases = async () => (await kept(page)).databases;
  await expect.poll(databases).toEqual([]);
  // Long enough to make a new one.
  await page.waitForTimeout(1_000);
  expect(await databases()).toEqual([]);
});

test("a store that opens after signing out takes only itself along", async ({ member, newChannel }) => {
  const [theo, nora, ivy] = [
    await member("Theo Park"),
    await member("Nora Finch"),
    await member("Ivy Quill"),
  ];
  const place = `/chat/${await newChannel("slow-disk")}`;
  const databases = async (page) => (await kept(page)).databases;
  // Both have a draft in this browser.
  const page = await theo.open(place);
  await composer(page).fill("of Theo");
  await expect.poll(async () => (await databases(page)).length).toBe(1);
  const [his] = await databases(page);
  await page.waitForTimeout(1_000);
  await page.goto("/licences.html");
  await become(theo, nora);
  await page.goto(place);
  await expect(composer(page)).toHaveValue("", { timeout: 30_000 });
  await composer(page).fill("of Nora");
  await expect.poll(async () => (await databases(page)).length).toBe(2);
  const hers = (await databases(page)).find((name) => name !== his);
  await page.waitForTimeout(1_000);
  await page.goto("/licences.html");

  // A slow disk: another page of the browser is writing to both, so nobody can read them.
  const disk = await theo.context.newPage();
  await disk.goto("/licences.html");
  await disk.evaluate(async (names) => {
    window.busy = {};
    for (const name of names) {
      const database = await new Promise((done, fail) => {
        const request = indexedDB.open(name);
        request.onsuccess = () => done(request.result);
        request.onerror = () => fail(request.error);
      });
      const keys = database.transaction(["cells", "keys"], "readwrite").objectStore("keys");
      const go = () => {
        if (window.busy[name]) keys.get("nothing").onsuccess = go;
        else database.close();
      };
      window.busy[name] = true;
      go();
    }
  }, [his, hers]);
  const free = (name) => disk.evaluate((name) => (window.busy[name] = false), name);
  /** Whether the page has begun to open this one, and isn't done with it. */
  const opens = (name) =>
    disk.evaluate(async (name) => {
      const { held } = await navigator.locks.query();
      return held.some((one) => one.name === name);
    }, name);
  /** Says it as another tab does. */
  const say = (key, value) =>
    disk.evaluate(([key, value]) => localStorage.setItem(key, value), [key, value]);

  await become(theo, theo);
  await page.goto(place);
  await expect.poll(() => opens(his)).toBe(true);
  await say("aulora.leaving", his.replace("aulora-", ""));
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await signIn(page, nora);
  await expect.poll(() => opens(hers)).toBe(true);
  // Nora's is late as well, because somebody else has the session by then.
  await become(theo, ivy);
  await say("aulora.signed-in", "another");
  await expect(title(page)).toHaveText("Someone else is signed in now", { timeout: 30_000 });
  await free(hers);
  await expect.poll(() => opens(hers)).toBe(false);
  await free(his);
  // His goes, as he was told. Hers is still there, with what she wrote.
  await expect.poll(() => databases(disk)).toEqual([hers]);
  await become(theo, nora);
  await page.goto(place);
  await expect(composer(page)).toHaveValue("of Nora", { timeout: 30_000 });
});

test("a deleted account leaves nothing in the browser", async ({ member, newChannel }) => {
  const theo = await member("Theo Park");
  const page = await theo.open(`/chat/${await newChannel("last-words")}`);
  await composer(page).fill("a private draft");
  await expect.poll(async () => (await kept(page)).databases.length).toBe(1);
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await view(page).getByRole("button", { name: "Delete account" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete account" }).click();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(page.getByText("Your account is deleted.")).toBeVisible();
  await expect.poll(async () => (await kept(page)).databases).toEqual([]);
  expect((await kept(page)).keys).not.toContain(DELETING);
  const again = { email: theo.email, password: PASSWORD };
  await expect(theo.post("/v2/auth/sign-in", again)).rejects.toThrow(/40\d/);
});

test("a browser remembers over a reload that an account was being deleted", async ({
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const page = await theo.open(`/chat/${await newChannel("half-way")}`);
  await composer(page).fill("a private draft");
  await expect.poll(async () => (await kept(page)).databases.length).toBe(1);
  /** As if the page had gone before the server said how it went. */
  const mark = async () => {
    const name = (await kept(page)).databases[0].replace("aulora-", "");
    await page.evaluate(([key, name]) => localStorage.setItem(key, name), [DELETING, name]);
  };
  // The session is still good, so nothing was deleted.
  await page.waitForTimeout(1_000);
  await mark();
  await page.reload();
  await expect(composer(page)).toHaveValue("a private draft", { timeout: 30_000 });
  expect((await kept(page)).keys).not.toContain(DELETING);

  // This time it is over.
  await mark();
  await theo.context.clearCookies();
  await page.reload();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(page.getByText(/while your account was being deleted/)).toBeVisible();
  await expect.poll(async () => (await kept(page)).databases).toEqual([]);
});

test("a deletion that failed costs no draft when the session ends later", async ({
  browser,
  contextOptions,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  await theo.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    page.onMessage((text) => {
      const { type, name, op } = JSON.parse(text);
      if (type !== "command" || name !== "identity.delete_account") return server.send(text);
      const error = { code: "expired", message: "Nobody knows." };
      page.send(JSON.stringify({ type: "failed", op, error }));
    });
  });
  const channel = await newChannel("still-here");
  const { name } = await theo.ask("access.channel", { channel });
  const place = `/chat/${channel}`;
  const page = await theo.open(place);
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await view(page).getByRole("button", { name: "Delete account" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete account" }).click();
  await expect(page.getByText("Nobody knows.")).toBeVisible();
  await expect.poll(async () => (await kept(page)).keys).not.toContain(DELETING);
  await page.goto(place);
  await composer(page).fill("a private draft");
  await page.waitForTimeout(1_000);

  // Another device ends this session.
  const other = new Person(await browser.newContext(contextOptions));
  await become(other, theo);
  await other.run("identity.revoke_others");
  await other.context.close();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(page.getByText(/while your account was being deleted/)).toHaveCount(0);
  await signIn(page, theo);
  // They go on where they were.
  await expect(heading(page)).toHaveText(name, { timeout: 30_000 });
  await expect(composer(page)).toHaveValue("a private draft");
});

test("whoever signs in where someone's session ended sees nothing of them", async ({
  browser,
  contextOptions,
  member,
  newChannel,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const channel = await newChannel("moving-out", [theo]);
  const { name } = await theo.ask("access.channel", { channel });
  const place = `/chat/${channel}`;
  const page = await theo.open(place);
  await expect(page).toHaveTitle(`${name} · Aulora`);
  await composer(page).fill("a private draft");
  await page.waitForTimeout(1_000);
  const other = new Person(await browser.newContext(contextOptions));
  await become(other, theo);
  await other.run("identity.revoke_others");
  await other.context.close();
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  // The browser's tab doesn't name the channel either.
  await expect(page).toHaveTitle("Aulora");
  await expect(page.getByText(name)).toHaveCount(0);

  await signIn(page, nora);
  await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
  await expect(page).toHaveTitle("Chat · Aulora");
  expect(page.url()).not.toContain(channel);
  await expect(page.getByText(name)).toHaveCount(0);
  // Also not with the address, for somebody who isn't in there.
  await page.goto(place);
  await expect(heading(page)).toHaveText("Not available", { timeout: 30_000 });
  await expect(page.getByText(name)).toHaveCount(0);
  await expect(page.getByText("a private draft")).toHaveCount(0);

  // It waits for the one who wrote it.
  await become(theo, theo);
  await page.goto(place);
  await expect(composer(page)).toHaveValue("a private draft", { timeout: 30_000 });
});

test("the browser's tab takes the name of the page that somebody waited for", async ({ member }) => {
  const theo = await member("Theo Park");
  let letThrough;
  const gate = new Promise((open) => (letThrough = open));
  await theo.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    // Everything after the first snapshot waits with it, so that nothing changes its place.
    let line = Promise.resolve();
    server.onMessage((text) => {
      if (JSON.parse(text).type === "snapshot") line = line.then(() => gate);
      line = line.then(() => page.send(text));
    });
  });
  const page = await theo.open("/people");
  await expect(heading(page)).toHaveText("Aulora");
  // Long enough for whatever names the tab when the page has just come.
  await page.waitForTimeout(500);
  await expect(page).toHaveTitle("Aulora");
  letThrough();
  await expect(heading(page)).toHaveText("People");
  await expect(page).toHaveTitle("People · Aulora");
});

test("every tab signs out and in together", async ({ member }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const first = await theo.open("/people");
  const second = await theo.open("/people");
  await expect(heading(first)).toHaveText("People");
  await signOut(second);
  for (const page of [first, second]) {
    await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
    // The second tab couldn't store anything, so nothing can be left of it.
    await expect(page.getByText(/couldn't confirm/)).toHaveCount(0);
  }
  const late = [];
  theo.context.on("response", (one) => one.url().endsWith("/sign-out") && late.push(one.url()));
  await signIn(first, nora);
  for (const page of [first, second]) {
    await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(view(page).getByText(nora.email)).toBeVisible();
  }
  // The server's answer to a sign-out takes three seconds and deletes the
  // cookie. None may still be on its way when the next person signs in.
  await first.waitForTimeout(4_000);
  expect(late).toEqual([]);
  expect((await theo.ask("identity.me")).email).toBe(nora.email);
});

test("a tab says when another one has changed the account", async ({ member }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const first = await theo.open("/people");
  await expect(heading(first)).toHaveText("People");
  const second = await theo.open("/people");
  // Without signing out first, as after a visit to a provider.
  await become(theo, nora);
  await second.evaluate(() => localStorage.setItem("aulora.signed-in", "another"));
  await expect(title(first)).toHaveText("Someone else is signed in now", { timeout: 30_000 });
});

test.describe("while something asks for a proof", () => {
  // The browser may keep what goes through a service worker from the test.
  test.use({ serviceWorkers: "block" });

  test("the question goes with the account that it was for", async ({ member }) => {
    const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
    const asked = [];
    // As the server answers somebody who signed in long ago.
    await theo.context.route("**/v2/auth/factor/enroll", async (route) => {
      asked.push(route.request().method());
      const json = { code: "confirm_required", message: "Confirm that it's you." };
      await route.fulfill({ status: 403, json });
    });
    const page = await theo.open("/settings");
    await view(page).getByRole("button", { name: "Set it up" }).click();
    const question = page.getByRole("dialog", { name: "Confirm that it's you" });
    await expect(question).toBeVisible();

    await replace(theo, nora);
    await expect(title(page)).toHaveText("Someone else is signed in now", { timeout: 30_000 });
    await page.getByRole("button", { name: "Continue" }).click();
    await expect(heading(page)).toHaveText("Chat");
    // An open question would be above the page, and let nobody through to it.
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(view(page).getByText(nora.email)).toBeVisible();
    await expect(question).toHaveCount(0);
    // What waited for it isn't done as somebody else.
    expect(asked).toHaveLength(1);
  });
});

test("a sign-in that was given up signs nobody in later", async ({ member, page, context }) => {
  const nora = await member("Nora Finch");
  const browser = new Person(context);
  const field = (name) => page.getByRole("textbox", { name, exact: true });
  const press = (name) => page.getByRole("button", { name, exact: true }).click();
  /** Proves a new address, and goes back before the server has answered. */
  const giveUp = async () => {
    const email = fresh("theo");
    await press("Create an account");
    await field("Name").fill("Theo Park");
    await field("Email").fill(email);
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await press("Create account");
    await expect(title(page)).toHaveText("Confirm your address");
    await field("Code from the mail").fill(await mailed(context, email, CODE));
    await stage(context, "hold", { path: "/v2/auth/verify" });
    const asked = page.waitForRequest((one) => one.url().endsWith("/v2/auth/verify"));
    await press("Continue");
    await asked;
    await press("Back");
    await expect(title(page)).toHaveText("Sign in to Aulora");
  };
  await page.goto("/");
  await giveUp();
  const ended = page.waitForResponse((one) => one.url().endsWith("/v2/auth/sign-out"));
  await stage(context, "hold");
  await ended;
  await expect(browser.ask("identity.me")).rejects.toThrow(/401/);
  await expect(title(page)).toHaveText("Sign in to Aulora");

  // The next person is quicker than that answer.
  await giveUp();
  await signIn(page, nora);
  // Hers waits for its turn, and the page says that it waits.
  await expect(page.getByText("Waiting for the server…")).toBeVisible();
  await stage(context, "hold");
  await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
  await page.waitForTimeout(4_000);
  expect((await browser.ask("identity.me")).email).toBe(nora.email);
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await expect(view(page).getByText(nora.email)).toBeVisible();
});

test("a visit to a provider ends when someone else signs in meanwhile", async ({
  member,
  page,
  context,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const visitor = { sub: fresh("sso"), email: fresh("sam"), name: "Sam Vale", email_verified: true };
  await stage(context, "person", visitor);
  /** Goes to the provider with this button. Meanwhile another tab signs in. */
  const visit = async (page, name, browser, other) => {
    await stage(context, "hold", { path: "/v2/auth/start" });
    const left = page.waitForRequest((one) => one.url().includes("/v2/auth/start?"));
    await page.getByRole("button", { name }).click({ noWaitAfter: true });
    await left;
    await become(browser, other);
    await stage(context, "hold");
  };
  await page.goto("/");
  await visit(page, "Continue with Trail SSO", new Person(context), nora);
  await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
  await signOut(page);
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  // It would go on at once if the page still knew of it.
  await expect(page.getByRole("button", { name: "Continue with Trail SSO" })).toBeVisible();
  await page.waitForTimeout(2_000);
  await expect(title(page)).toHaveText("Sign in to Aulora");
  await expect(new Person(context).ask("identity.me")).rejects.toThrow(/401/);

  // The same with a provider that Theo wanted to connect.
  const own = await theo.open("/settings");
  await visit(own, "Connect Trail SSO", theo, nora);
  await expect(own.getByText(/The provider wasn't connected/)).toBeVisible({ timeout: 30_000 });
  const me = await theo.ask("identity.me");
  expect([me.email, me.providers]).toEqual([nora.email, []]);
});
