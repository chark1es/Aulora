// GitHub in the released client. The fake server plays a workspace, and the test answers what
// the server would read from GitHub.
import { expect, start, test } from "./support.mjs";

// Otherwise the worker makes the requests that these tests answer.
test.use({ serviceWorkers: "block" });

const view = (page) => page.locator("[data-view]:not([inert])");
const heading = (page) => view(page).getByRole("heading", { level: 1 });
const button = (page, name) => view(page).getByRole("button", { name, exact: true });
const dialog = (page, name) => page.getByRole("dialog", { name });

const PULL = "https://github.com/ridgeline/maps/pull/7";
const ISSUE = "https://github.com/ridgeline/maps/issues/12";
const item = (more = {}) => ({
  repository: "ridgeline/maps",
  number: 7,
  kind: "pull",
  title: "Faster maps",
  state: "open",
  draft: false,
  url: PULL,
  author: "mira",
  labels: [],
  updatedAt: "2026-12-01T10:00:00Z",
  ...more,
});
const comment = (id, body) => ({
  id,
  author: "mira",
  body,
  createdAt: "2026-12-01T10:00:00Z",
  updatedAt: "2026-12-01T10:00:00Z",
  url: PULL,
});
const shared = (url, title, more = {}) => ({ url, title, kind: "pull", state: "open", ...more });
const page1 = (items, more = false) => ({ items, more });
const message = (id, seq, author, body) => ({
  id,
  channel: "general",
  seq,
  author,
  at: Date.now() - 60_000 * (10 - seq),
  body,
  thread: null,
  replyTo: null,
  attachments: [],
  mentions: { users: [], roles: [], everyone: false, here: false },
  mentionsMe: false,
  reactions: [],
  replies: null,
  editedAt: null,
  deletedAt: null,
  pinnedAt: null,
  system: null,
});

/** The workspace of one owner. */
class Hall {
  constructor(server, page) {
    this.server = server;
    this.page = page;
    this.asked = [];
    this.github = {};
  }

  answer(name, output, more = {}) {
    return this.server("answer", { name, output, ...more });
  }

  stream(stream, snapshot, kind, data) {
    return this.server("play", { stream, snapshot, kind, data });
  }

  connected(on, account = { id: "7", name: "eli" }, id = "c1") {
    const connection = {
      service: "github",
      state: on ? "active" : "notConnected",
      id: on ? id : null,
      account: on ? account : null,
      access: on ? "write" : null,
      lost: null,
      connectedAt: null,
      restingUntil: null,
    };
    return this.answer("connections.list", [connection]);
  }

  async opens({ connected = true } = {}) {
    await this.server("sign-in");
    await this.stream("user:eli", { member: true, directs: [], more: false, preferences: [] });
    const channel = {
      id: "general",
      kind: "text",
      category: null,
      name: "general",
      topic: null,
      position: 0,
      private: false,
      archived: false,
      joined: true,
      // Bit 22 is `Administrator`.
      permissions: String(1 << 22),
      people: [],
    };
    await this.stream("workspace", {
      workspace: {
        id: "w",
        name: "Ridgeline",
        description: "",
        iconSeed: "ridgeline",
        logo: null,
        owners: ["eli"],
        inviteOnly: false,
        voiceEnabled: false,
        videoEnabled: false,
        screenShareEnabled: false,
        maxCallParticipants: 10,
        addons: ["github", "kanban"],
      },
      roles: [],
      categories: [],
      access: {
        me: {
          user: "eli",
          owner: true,
          nickname: null,
          roles: [],
          timeoutUntil: null,
          permissions: String(1 << 22),
          sections: [],
        },
        channels: [channel],
        more: false,
      },
    });
    await this.connected(connected);
    await this.answer("github.queue", { items: [], syncedAt: Date.now() });
    await this.answer("github.cards", []);
    const owner = { id: 3, account: "ridgeline", selected: true, suspended: false };
    const maps = {
      name: "ridgeline/maps",
      url: "https://github.com/ridgeline/maps",
      private: true,
      archived: false,
      description: null,
    };
    Object.assign(this.github, {
      installations: { ...page1([owner]), installUrl: "https://github.com/apps/x" },
      repositories: page1([maps]),
      items: page1([item()]),
      item: {
        item: item(),
        body: "Tiles load in half the time.",
        createdAt: "2026-12-01T10:00:00Z",
        assignees: [],
        comments: 1,
        pull: {
          base: "main",
          head: "maps",
          additions: 1,
          deletions: 1,
          changedFiles: 1,
          mergeable: true,
          reviewers: [],
        },
      },
      comments: page1([comment(1, "Looks **good**")]),
      reviews: page1([]),
      "review-comments": page1([]),
      files: page1([]),
      resolve: [],
    });
    await this.page.route("**/v2/github/*", async (route) => {
      const name = new URL(route.request().url()).pathname.split("/").at(-1);
      const body = route.request().postDataJSON();
      this.asked.push({ name, body });
      const answer = this.github[name];
      const found = typeof answer === "function" ? await answer(body) : answer;
      if (found.code) return route.fulfill({ status: 400, json: found });
      return route.fulfill({ json: found });
    });
    // Nobody's computer ever asks GitHub itself.
    await this.page.route("https://*.github.com/**", () => {
      throw new Error("the page asked GitHub");
    });
  }
}

/** From now on this browser has no room for anything while `window.full` is true. */
const canBeFull = (page) =>
  page.addInitScript(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (...args) {
      if (window.full) throw new DOMException("There is no room", "QuotaExceededError");
      return put.apply(this, args);
    };
  });

/**
 * The next batch of this browser is stored, and nothing after it. Something else changes while it is
 * on its way, so there is always a later one. A page that goes away can't leave anything either.
 */
const storesOneMore = (page, words) =>
  page.evaluate((words) => {
    const transaction = IDBDatabase.prototype.transaction;
    let isFirst = true;
    IDBDatabase.prototype.transaction = function (...args) {
      const made = transaction.apply(this, args);
      if (args[1] === "readwrite" && isFirst) {
        isFirst = false;
        made.addEventListener("complete", () => (window.full = true));
        setTimeout(() => {
          const field = document.querySelector("[data-view]:not([inert]) textarea");
          Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(
            field,
            words,
          );
          field.dispatchEvent(new Event("input", { bubbles: true }));
        });
      }
      return made;
    };
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (key.startsWith("aulora-journal-")) throw new DOMException("No room", "QuotaExceededError");
      return setItem.call(this, key, value);
    };
  }, words);

/** How often a comment has left for the server so far. */
const counts = (hall) => {
  let sent = 0;
  return async () => {
    const { log } = await hall.server("log");
    sent += log.filter(({ frame }) => frame?.name === "github.comment").length;
    return sent;
  };
};

const withHall = test.extend({
  hall: async ({ page, server }, use) => use(new Hall(server, page)),
});

withHall("someone finds a pull request and reads its changes", async ({ page, hall }) => {
  await hall.opens();
  await hall.answer("github.queue", {
    items: [{ reason: "reviewRequested", item: item() }],
    syncedAt: Date.now(),
  });
  hall.github.files = page1([
    {
      path: "src/maps.rs",
      previousPath: null,
      status: "modified",
      additions: 1,
      deletions: 1,
      patch: "@@ -3,2 +3,2 @@\n one\n-slow();\n+fast();",
    },
    {
      path: "map.png",
      previousPath: null,
      status: "modified",
      additions: 0,
      deletions: 0,
      patch: null,
    },
  ]);
  await start(page, "/github");
  await expect(heading(page)).toHaveText("GitHub");
  const waits = view(page).getByRole("list", { name: "Your review is wanted" });
  await expect(waits.getByRole("link")).toHaveText(["Faster maps"]);
  await waits.getByRole("link").click();
  await expect(heading(page)).toHaveText("Faster maps #7");
  await expect(page).toHaveTitle(/^Faster maps #7/);
  await expect(view(page)).toContainText("Tiles load in half the time.");
  await expect(view(page).locator("strong")).toHaveText("good");
  // Nobody knows here whether its checks passed, so nothing says that it is ready.
  await expect(view(page)).toContainText("No conflicts with the base branch");

  await button(page, "Changes").click();
  await button(page, "src/maps.rs · Changed · +1 −1").click();
  const lines = view(page).getByRole("list", { name: "src/maps.rs" }).getByRole("listitem");
  await expect(lines).toHaveCount(4);
  await expect(lines.nth(2)).toContainText("Removed: 4slow();");
  await expect(lines.nth(3)).toContainText("Added: 4fast();");
  await button(page, "map.png · Changed · +0 −0").click();
  await expect(view(page)).toContainText("There are no lines to show");

  await view(page).getByRole("link", { name: "ridgeline/maps", exact: true }).click();
  await expect(heading(page)).toHaveText("ridgeline/maps");
  await button(page, "Closed").click();
  await expect
    .poll(() => hall.asked.filter(({ name }) => name === "items").at(-1)?.body.filter)
    .toBe("closed");
});

withHall("a refresh shows the changes of the last commit", async ({ page, hall }) => {
  await hall.opens();
  const path = "src/maps.rs";
  const now = (call) => page1([
    {
      path,
      previousPath: null,
      status: "modified",
      additions: 1,
      deletions: 1,
      patch: `@@ -3,2 +3,2 @@\n one\n-slow();\n+${call}();`,
    },
  ]);
  hall.github.files = now("first");
  await start(page, "/github/ridgeline/maps/pull/7");
  await button(page, "Changes").click();
  const named = button(page, `${path} · Changed · +1 −1`);
  await named.click();
  const added = view(page).getByRole("list", { name: path, exact: true }).getByRole("listitem").last();
  await expect(added).toContainText("first();");
  // The file is the same one, and its lines are others. It stays open.
  hall.github.files = now("second");
  await button(page, "Refresh").click();
  await expect(added).toContainText("second();");
  await expect(view(page).getByText("first();")).toHaveCount(0);

  // The same if nobody looks at them.
  await button(page, "Conversation").click();
  hall.github.files = now("third");
  await button(page, "Refresh").click();
  await button(page, "Changes").click();
  await expect(added).toContainText("third();");

  // An answer from before the refresh comes too late.
  const gate = Promise.withResolvers();
  const files = () => hall.asked.filter(({ name }) => name === "files").length;
  hall.github.files = async () => {
    await gate.promise;
    return now("fourth");
  };
  const before = files();
  await button(page, "Refresh").click();
  await expect.poll(files).toBe(before + 1);
  hall.github.files = now("fifth");
  await button(page, "Refresh").click();
  await expect(added).toContainText("fifth();");
  gate.resolve();
  await page.waitForTimeout(500);
  await expect(added).toContainText("fifth();");

  // If they don't come, nothing old stands there as if it were new.
  hall.github.files = { code: "unavailable", message: "GitHub is resting." };
  await button(page, "Refresh").click();
  await expect(view(page).getByText("GitHub is resting.")).toBeVisible();
  await expect(named).toHaveCount(0);
  hall.github.files = now("sixth");
  await button(page, "Try again").click();
  await expect(added).toContainText("sixth();");
});

withHall("a comment that was removed at GitHub goes once one is posted", async ({ page, hall }) => {
  await hall.opens();
  let all = ["One", "Two", "Three"].map((body, at) => comment(at + 1, body));
  hall.github.comments = ({ page }) => page1(all.slice(2 * page - 2, 2 * page), all.length > 2 * page);
  await start(page, "/github/ridgeline/maps/pull/7");
  const said = view(page).getByRole("article").getByRole("article").locator(".document-text");
  await expect(said).toHaveText(["One", "Two"]);
  await button(page, "Show more").click();
  await expect(said).toHaveText(["One", "Two", "Three"]);
  // One is gone from the first page, so what comes after it has moved there.
  all = [all[0], all[2], comment(4, "Ship it")];
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  await view(page).getByRole("textbox", { name: "Write a comment" }).fill("Ship it");
  await button(page, "Comment").click();
  await expect(said).toHaveText(["One", "Three", "Ship it"]);
});

withHall("only what didn't come is asked for again", async ({ page, hall }) => {
  await hall.opens();
  const owner = (id, account) => ({ id, account, selected: true, suspended: false });
  const owners = page1([owner(3, "ridgeline"), owner(4, "summit")], true);
  hall.github.installations = { ...owners, installUrl: null };
  const [maps] = hall.github.repositories.items;
  let rests = true;
  hall.github.repositories = ({ installation }) => {
    if (installation === 3) return page1([maps]);
    if (rests) return { code: "unavailable", message: "GitHub is resting." };
    return page1([{ ...maps, name: "summit/huts", url: "https://github.com/summit/huts" }]);
  };
  await start(page, "/github");
  const list = page.getByRole("navigation", { name: "Repositories" }).filter({ visible: true });
  await expect(list.getByText("GitHub is resting.")).toBeVisible();
  await expect(list.getByRole("link", { name: /^ridgeline\/maps/ })).toBeVisible();
  rests = false;
  await list.getByRole("button", { name: "Try again" }).click();
  await expect(list.getByRole("link", { name: /^summit\/huts/ })).toBeVisible();
  await expect(list.getByText("GitHub is resting.")).toHaveCount(0);
  await expect(list.getByRole("button", { name: "Show more owners" })).toBeVisible();
  // Nobody has asked for more owners.
  const asked = hall.asked.filter(({ name }) => name === "installations");
  expect(asked.map(({ body }) => body.page)).toEqual([1]);
});

withHall("a list begins anew once access is back", async ({ page, hall }) => {
  await hall.opens();
  let may = true;
  const pages = (first, second) => ({ page }) => {
    if (page === 1) return page1([first], true);
    return may ? page1([second]) : { code: "not_found", message: "That doesn’t exist there." };
  };
  const owner = (id, account) => ({ id, account, selected: true, suspended: false });
  const owners = pages(owner(3, "ridgeline"), owner(4, "summit"));
  hall.github.installations = (body) => ({ ...owners(body), installUrl: null });
  hall.github.items = pages(item(), item({ number: 8, title: "Slow tiles" }));
  const asked = (name) =>
    hall.asked.filter((one) => one.name === name).map(({ body }) => body.page);
  await start(page, "/github/ridgeline/maps");
  const list = view(page).getByRole("list", { name: "Pull request (Open)" });
  await expect(list.getByRole("link")).toHaveCount(1);
  may = false;
  await button(page, "Show more").click();
  await expect(view(page).getByText("That doesn’t exist there.")).toBeVisible();
  await expect(list.getByRole("link")).toHaveCount(0);
  may = true;
  await button(page, "Try again").click();
  await expect(list.getByRole("link")).toHaveCount(1);
  await button(page, "Show more").click();
  await expect(list.getByRole("link")).toHaveCount(2);
  expect(asked("items")).toEqual([1, 2, 1, 2]);

  // The same for the owners. One whose repositories don't come is in nobody's way.
  const [maps] = hall.github.repositories.items;
  hall.github.repositories = ({ installation }) =>
    installation === 3 ? { code: "unavailable", message: "GitHub is resting." } : page1([maps]);
  hall.asked.length = 0;
  await start(page, "/github");
  const directory = page.getByRole("navigation", { name: "Repositories" }).filter({ visible: true });
  await expect(directory.getByText("GitHub is resting.")).toBeVisible();
  may = false;
  await directory.getByRole("button", { name: "Show more owners" }).click();
  await expect(directory.getByText("That doesn’t exist there.")).toBeVisible();
  await expect(directory.getByRole("heading", { name: "ridgeline" })).toHaveCount(0);
  may = true;
  await directory.getByRole("button", { name: "Try again" }).click();
  await expect(directory.getByRole("heading", { name: "ridgeline" })).toBeVisible();
  await directory.getByRole("button", { name: "Show more owners" }).click();
  await expect(directory.getByRole("heading", { name: "summit" })).toBeVisible();
  expect(asked("installations")).toEqual([1, 2, 1, 2]);
});

withHall("repositories that come too late stand in nobody's way", async ({ page, hall }) => {
  await hall.opens();
  const owner = (id, account) => ({ id, account, selected: true, suspended: false });
  let may = true;
  hall.github.installations = ({ page }) => {
    if (page > 1 && !may) return { code: "not_found", message: "That doesn’t exist there." };
    const all = page > 1 ? page1([owner(4, "summit")]) : page1([owner(3, "ridgeline")], true);
    return { ...all, installUrl: null };
  };
  const [maps] = hall.github.repositories.items;
  const named = (name) => ({ ...maps, name, url: `https://github.com/${name}` });
  const gate = Promise.withResolvers();
  const asked = [];
  hall.github.repositories = async ({ installation, page }) => {
    if (installation === 4) return page1([]);
    asked.push(page);
    if (page === 1) return page1([maps], true);
    // Only the first question about this page takes so long.
    if (asked.filter((one) => one > 1).length === 1) await gate.promise;
    return page1([named("ridgeline/huts")]);
  };
  await start(page, "/github");
  const list = page.getByRole("navigation", { name: "Repositories" }).filter({ visible: true });
  const link = (name) => list.getByRole("link", { name: new RegExp(`^${name}`) });
  const more = list.getByRole("button", { name: "Show more repositories of ridgeline" });
  await more.click();
  await expect.poll(() => asked).toEqual([1, 2]);
  may = false;
  await list.getByRole("button", { name: "Show more owners" }).click();
  await expect(list.getByText("That doesn’t exist there.")).toBeVisible();
  await expect(link("ridgeline/maps")).toHaveCount(0);
  may = true;
  await list.getByRole("button", { name: "Try again" }).click();
  await expect(link("ridgeline/maps")).toBeVisible();
  gate.resolve();
  await page.waitForTimeout(500);
  await expect(link("ridgeline/maps")).toBeVisible();
  await expect(link("ridgeline/huts")).toHaveCount(0);
  await more.click();
  await expect(link("ridgeline/huts")).toBeVisible();
  expect(asked).toEqual([1, 2, 1, 2]);
});

withHall("words that GitHub refuses come back to be sent again", async ({ page, hall }) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await page.reload();
  await expect(field).toHaveValue("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sending" });
  await button(page, "Comment").click();
  await expect(view(page).getByText("Your comment is on its way to GitHub.")).toBeVisible();
  await expect(field).toHaveValue("");
  await hall.answer("github.sent", { state: "failed", message: "This conversation is locked." });
  await hall.stream(
    "user:eli",
    { member: true, directs: [], more: false, preferences: [] },
    "github.comment",
    { id: "m1" },
  );
  await expect(view(page).getByText("This conversation is locked.")).toBeVisible();
  await expect(field).toHaveValue("Ship it");

  await hall.answer("github.comment", "m2");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  hall.github.comments = page1([comment(1, "Looks good"), comment(2, "Ship it")]);
  await button(page, "Comment").click();
  // Comments are articles within the article of the pull request.
  const comments = view(page).getByRole("article").getByRole("article");
  await expect(comments.filter({ hasText: "Ship it" })).toBeVisible();
  await expect(field).toHaveValue("");
});

withHall("words that came back go out as somebody else only after a yes", async ({ page, hall }) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "failed", message: "This conversation is locked." });
  await button(page, "Comment").click();
  await expect(view(page).getByText("This conversation is locked.")).toBeVisible();
  const sent = [];
  const accounts = async () => {
    const { log } = await hall.server("log");
    const own = log.map(({ frame }) => frame).filter((frame) => frame?.name === "github.comment");
    sent.push(...own.map(({ args }) => args.account));
    return sent;
  };
  await expect.poll(accounts).toEqual(["7"]);

  // Another account is connected by the time somebody comes back to them.
  await hall.connected(true, { id: "8", name: "eli-work" });
  await page.reload();
  await expect(field).toHaveValue("Ship it");
  await button(page, "Comment").click();
  const question = dialog(page, "Send it as eli-work?");
  await expect(question).toContainText("You wrote this with another GitHub account.");
  await page.keyboard.press("Escape");
  await expect(question).toHaveCount(0);
  await expect(field).toHaveValue("Ship it");
  expect(await accounts()).toEqual(["7"]);

  await hall.answer("github.comment", "m2");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  await button(page, "Comment").click();
  await question.getByRole("button", { name: "Send as eli-work", exact: true }).click();
  await expect(field).toHaveValue("");
  await expect.poll(accounts).toEqual(["7", "8"]);
  // What they write from now on is theirs.
  await field.fill("Thank you");
  await button(page, "Comment").click();
  await expect.poll(accounts).toEqual(["7", "8", "8"]);
});

withHall("a comment goes out only after a yes as somebody else than it was begun with", async ({
  page,
  hall,
}) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  // Nothing of it was ever sent. Another account is connected before that.
  await hall.connected(true, { id: "8", name: "eli-work" }, "c2");
  await page.reload();
  await expect(field).toHaveValue("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const count = counts(hall);
  await button(page, "Comment").click();
  const question = dialog(page, "Send it as eli-work?");
  await expect(question).toContainText("You wrote this with another GitHub account.");
  expect(await count()).toBe(0);
  await question.getByRole("button", { name: "Send as eli-work", exact: true }).click();
  await expect(field).toHaveValue("");
  await expect.poll(count).toBe(1);
});

withHall("a comment from before that names no account asks for a yes", async ({ page, hall }) => {
  await hall.opens();
  // GitHub hasn't said yet whose this connection is.
  await hall.connected(true, null);
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await hall.connected(true, { id: "8", name: "eli-work" }, "c2");
  await page.reload();
  await expect(field).toHaveValue("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const count = counts(hall);
  await button(page, "Comment").click();
  const question = dialog(page, "Send it as eli-work?");
  await expect(question).toContainText("Aulora doesn’t know with which GitHub account");
  expect(await count()).toBe(0);
  await question.getByRole("button", { name: "Send as eli-work", exact: true }).click();
  await expect(field).toHaveValue("");
  await expect.poll(count).toBe(1);
});

withHall("a comment that this browser couldn't take never leaves by itself", async ({ page, hall }) => {
  await hall.opens();
  await page.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await expect(field).toBeVisible();
  await hall.server("outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // Nothing that is stored can be read after two weeks, until the server says yes again.
  await page.evaluate(() => (window.shift = 15 * 24 * 60 * 60 * 1000));
  await field.fill("Ship it");
  await button(page, "Comment").click();
  await expect(view(page).getByText(/so it wasn’t sent/)).toBeVisible();
  // They think better of it.
  await field.fill("");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  // The server has more to say than it repeats, so everything of GitHub is looked at again.
  const eli = { member: true, directs: [], more: false, preferences: [] };
  await hall.stream("user:eli", eli, "read", {});
  await hall.server("log");
  const seen = [];
  const look = async () => {
    const { log } = await hall.server("log");
    seen.push(...log);
    return seen;
  };
  await hall.server("outage", { on: false });
  const asks = async () => (await look()).some(({ query }) => query === "github.queue");
  await expect.poll(asks, { timeout: 45_000 }).toBe(true);
  await field.fill("Looks good");
  await button(page, "Comment").click();
  const sent = async () =>
    (await look())
      .map(({ frame }) => frame)
      .filter((frame) => frame?.name === "github.comment")
      .map(({ args }) => args.body);
  await expect.poll(sent).toEqual(["Looks good"]);
});

withHall("refused words are still there after their page was closed", async ({ page, hall }) => {
  await hall.opens();
  const own = () => view(page).getByRole("textbox", { name: "Write a comment" });
  await start(page, "/github/ridgeline/maps/pull/7");
  await own().fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sending" });
  await button(page, "Comment").click();
  await expect(own()).toHaveValue("");
  // The page is closed before GitHub says no. Otherwise the words are back in their field.
  await page.goto("about:blank");
  await hall.answer("github.sent", { state: "failed", message: "This conversation is locked." });
  await start(page, "/github");
  const refused = view(page).getByRole("list", { name: "Comments that didn’t arrive" });
  await expect(refused).toContainText("This conversation is locked.");
  await expect(refused).toContainText("Ship it");
  await page.reload();
  await expect(refused).toContainText("Ship it");
  await refused.getByRole("link", { name: "ridgeline/maps#7" }).click();
  await expect(own()).toHaveValue("Ship it");
  await expect(view(page).getByText("This conversation is locked.")).toBeVisible();
  // The field has them now, and nobody else.
  await start(page, "/github");
  await expect(heading(page)).toHaveText("GitHub");
  await expect(refused).toHaveCount(0);
});

withHall("words that came back are a draft, also if the page closes at once", async ({ page, hall }) => {
  await hall.opens();
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await start(page, "/github/ridgeline/maps/pull/7");
  await field.fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "failed", message: "This conversation is locked." });
  await button(page, "Comment").click();
  await expect(view(page).getByText("This conversation is locked.")).toBeVisible();
  await page.goto("about:blank");
  await start(page, "/github/ridgeline/maps/pull/7");
  await expect(field).toHaveValue("Ship it");
  // They are there once, and not in the list as well.
  await start(page, "/github");
  await expect(heading(page)).toHaveText("GitHub");
  await expect(view(page).getByRole("list", { name: "Comments that didn’t arrive" })).toHaveCount(0);
});

withHall("a page that closes before the answer sends no second comment", async ({ page, hall }) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  // The server can have it, and nobody hears of that.
  const failure = { code: "unavailable", message: "Not now." };
  await hall.answer("github.comment", null, { failure });
  const sent = [];
  const count = async () => {
    const { log } = await hall.server("log");
    const own = log.map(({ frame }) => frame).filter((frame) => frame?.name === "github.comment");
    sent.push(...own);
    return sent.length;
  };
  await button(page, "Comment").click();
  await expect(field).toHaveValue("");
  await expect.poll(count).toBe(1);
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  await page.reload();
  await expect.poll(count).toBeGreaterThan(1);
  await expect(field).toHaveValue("");
  expect(new Set(sent.map((frame) => frame.op)).size).toBe(1);
  expect(sent[0].args).toMatchObject({ account: "7", body: "Ship it" });
});

withHall("a comment doesn't leave before this browser has it", async ({ page, hall }) => {
  await hall.opens();
  await canBeFull(page);
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await page.evaluate(() => (window.full = true));
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const sent = [];
  const count = async () => {
    const { log } = await hall.server("log");
    const own = log.map(({ frame }) => frame).filter((frame) => frame?.name === "github.comment");
    sent.push(...own);
    return sent.length;
  };
  await button(page, "Comment").click();
  // A crash would forget that it was sent, and somebody would send it again. Nobody says that it
  // wasn't sent, because the next start can find it.
  const waits = view(page).getByText(/^This browser can’t store this right now/);
  await expect(waits).toContainText("It leaves by itself", { timeout: 20_000 });
  await expect(field).toHaveValue("Ship it");
  await expect(button(page, "Comment")).toBeDisabled();
  expect(await count()).toBe(0);

  await page.evaluate(() => (window.full = false));
  await expect(field).toHaveValue("", { timeout: 60_000 });
  await expect.poll(count).toBe(1);
  await expect(waits).toHaveCount(0);
});

withHall("a comment that is stored leaves, whatever else can't be", async ({ page, hall }) => {
  await hall.opens();
  await canBeFull(page);
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const count = counts(hall);
  await expect(page.getByText(/^This browser can't store your work right now/)).toHaveCount(0);
  await storesOneMore(page, "Ship it, and more");
  await button(page, "Comment").click();
  await expect.poll(count, { timeout: 20_000 }).toBe(1);
  expect(await page.evaluate(() => window.full)).toBe(true);
  await expect(view(page).getByText(/can’t store this right now/)).toHaveCount(0);
  // What was typed since is the next one.
  await expect(field).toHaveValue("Ship it, and more");
});

withHall("a comment that was posted is no draft after a crash", async ({ page, hall }) => {
  await hall.opens();
  await canBeFull(page);
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const count = counts(hall);
  await expect(page.getByText(/^This browser can't store your work right now/)).toHaveCount(0);
  // The browser has the comment, and nothing of what comes after it.
  await storesOneMore(page, "Ship it");
  await button(page, "Comment").click();
  await expect.poll(() => page.evaluate(() => window.full)).toBe(true);
  await expect.poll(count).toBe(1);
  // The next start is on another page, which finishes it.
  await start(page, "/github");
  await expect(heading(page)).toHaveText("GitHub");
  await expect.poll(count, { timeout: 20_000 }).toBe(2);
  await start(page, "/github/ridgeline/maps/pull/7");
  await expect(heading(page)).toHaveText("Faster maps #7");
  await expect(field).toHaveValue("");
});

withHall("a comment that isn't stored yet waits through another connection", async ({ page, hall }) => {
  await hall.opens();
  await canBeFull(page);
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await page.evaluate(() => (window.full = true));
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "sent", url: PULL });
  const count = counts(hall);
  await button(page, "Comment").click();
  // The same account is connected anew meanwhile, and everything of GitHub is read again.
  await hall.connected(true, undefined, "c2");
  const read = hall.asked.length;
  const eli = { member: true, directs: [], more: false, preferences: [] };
  await hall.stream("user:eli", eli, "connection", {});
  await expect.poll(() => hall.asked.length).toBeGreaterThan(read);
  await expect(page.getByText(/This browser can’t store this right now/).first()).toBeVisible({
    timeout: 20_000,
  });
  // The page was drawn anew, and its field is for the next comment. The words are still there to read.
  const waiting = view(page).getByRole("list", { name: "Comments that haven’t left yet" });
  await expect(waiting).toContainText("Ship it");
  await expect(field).toHaveValue("");
  expect(await count()).toBe(0);

  await page.evaluate(() => (window.full = false));
  await expect(waiting).toHaveCount(0, { timeout: 60_000 });
  await expect.poll(count).toBe(1);
  await expect(field).toHaveValue("");
});

withHall("nobody says that a comment is there or not if nobody knows", async ({ page, hall }) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  const field = view(page).getByRole("textbox", { name: "Write a comment" });
  await field.fill("Ship it");
  await hall.answer("github.comment", "m1");
  await hall.answer("github.sent", { state: "unsure" });
  hall.github.comments = page1([comment(1, "Looks good"), comment(2, "Ship it")]);
  await button(page, "Comment").click();
  await expect(view(page).getByText("your comment may be there already")).toBeVisible();
  // They can look here, and send it again or not.
  const comments = view(page).getByRole("article").getByRole("article");
  await expect(comments.filter({ hasText: "Ship it" })).toBeVisible();
  await expect(field).toHaveValue("Ship it");
});

withHall("what someone may no longer see goes from the page", async ({ page, hall }) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  await expect(heading(page)).toHaveText("Faster maps #7");
  const gone = { code: "not_found", message: "That doesn’t exist there." };
  hall.github.item = gone;
  await button(page, "Refresh").click();
  await expect(view(page).getByText("That doesn’t exist there.")).toBeVisible();
  await expect(heading(page)).toHaveText("ridgeline/maps#7");
  await expect(view(page).getByText("Tiles load in half the time.")).toHaveCount(0);

  await view(page).getByRole("link", { name: "ridgeline/maps", exact: true }).click();
  const list = view(page).getByRole("list", { name: "Pull request (Open)" });
  await expect(list.getByRole("link")).toHaveCount(1);
  hall.github.items = gone;
  await button(page, "Refresh").click();
  await expect(view(page).getByText("That doesn’t exist there.")).toBeVisible();
  await expect(list.getByRole("link")).toHaveCount(0);
  // Something else than an empty list.
  await expect(view(page).getByText("There is nothing like that here.")).toHaveCount(0);
});

withHall("a failure that says nothing about rights leaves the page as it was", async ({
  page,
  hall,
}) => {
  await hall.opens();
  await start(page, "/github/ridgeline/maps/pull/7");
  await expect(heading(page)).toHaveText("Faster maps #7");
  hall.github.item = { code: "unavailable", message: "GitHub doesn’t answer." };
  await button(page, "Refresh").click();
  await expect(view(page).getByText("GitHub doesn’t answer.")).toBeVisible();
  await expect(view(page)).toContainText("Tiles load in half the time.");
});

withHall("a card is made after someone read what others will see", async ({ page, hall }) => {
  await hall.opens();
  hall.github.preview = { id: "p1", private: true, shared: shared(PULL, "Faster maps") };
  const summary = { id: "b1", name: "Launch", private: false, archived: false, updatedAt: 1 };
  await hall.stream("boards", [summary]);
  await hall.stream("board:b1", {
    board: {
      id: "b1",
      name: "Launch",
      description: "",
      columns: [
        { id: "todo", name: "To do" },
        { id: "done", name: "Done" },
      ],
      labels: [],
      private: false,
      members: [],
      creator: "eli",
      archived: false,
      createdAt: 1,
      updatedAt: 1,
      revision: 1,
      damaged: false,
    },
    cards: [],
  });
  await hall.answer("board.create_card", "k1");
  await start(page, "/github/ridgeline/maps/pull/7");
  await button(page, "Make a card").click();
  const form = dialog(page, "Make a card");
  await expect(form).toContainText("Everyone who can see the board will see “Faster maps”");
  await expect(form).toContainText("This comes from a private repository.");
  await expect(form.getByRole("textbox", { name: "Title of the card" })).toHaveValue("Faster maps");
  await form.getByLabel("Column").selectOption({ label: "Done" });
  await form.getByRole("button", { name: "Make the card" }).click();
  await expect(page).toHaveURL(/\/board\/b1\/card\/k1$/);
});

withHall("a card can be made once its preview has come, in the column that was chosen", async ({
  page,
  hall,
  server,
}) => {
  await hall.opens();
  hall.github.preview = { code: "unavailable", message: "GitHub is resting." };
  const summary = { id: "b1", name: "Launch", private: false, archived: false, updatedAt: 1 };
  await hall.stream("boards", [summary]);
  const board = (...columns) => ({
    board: {
      id: "b1",
      name: "Launch",
      description: "",
      columns: columns.map((name) => ({ id: name.toLowerCase(), name })),
      labels: [],
      private: false,
      members: [],
      creator: "eli",
      archived: false,
      createdAt: 1,
      updatedAt: 1,
      revision: 1,
      damaged: false,
    },
    cards: [],
  });
  await hall.stream("board:b1", board("Soon", "Done"));
  await hall.answer("board.create_card", "k1");
  await start(page, "/github/ridgeline/maps/pull/7");
  await button(page, "Make a card").click();
  const form = dialog(page, "Make a card");
  const make = form.getByRole("button", { name: "Make the card" });
  await expect(form.getByText("GitHub is resting.")).toBeVisible();
  await expect(form.getByText(/^Looking what others will see/)).toHaveCount(0);
  await expect(make).toBeDisabled();
  hall.github.preview = { id: "p1", private: true, shared: shared(PULL, "Faster maps") };
  await form.getByRole("button", { name: "Try again" }).click();
  await expect(form).toContainText("Everyone who can see the board will see “Faster maps”");
  await expect(form.getByText("GitHub is resting.")).toHaveCount(0);

  // The board comes anew after a while without a connection.
  const column = form.getByLabel("Column");
  await column.selectOption({ label: "Done" });
  await server("outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await hall.stream("board:b1", board("Soon", "Now", "Done"), "nothing", {});
  await server("outage", { on: false });
  await expect(column.getByRole("option")).toHaveText(["Soon", "Now", "Done"], { timeout: 30_000 });
  await expect(column).toHaveValue("done");
  await make.click();
  await expect(page).toHaveURL(/\/board\/b1\/card\/k1$/);
  const { log } = await server("log");
  const made = log.find(({ frame }) => frame?.name === "board.create_card").frame;
  expect(made.args.column).toBe("done");
});

withHall("the title of a card is still there after a reload", async ({ page, hall }) => {
  await hall.opens();
  hall.github.preview = { id: "p1", private: true, shared: shared(PULL, "Faster maps") };
  await hall.stream("boards", []);
  await start(page, "/github/ridgeline/maps/pull/7");
  const form = dialog(page, "Make a card");
  const title = form.getByRole("textbox", { name: "Title of the card" });
  await button(page, "Make a card").click();
  await expect(title).toHaveValue("Faster maps");
  await title.fill("Print the maps");
  await page.reload();
  await button(page, "Make a card").click();
  await expect(form).toContainText("Everyone who can see the board will see “Faster maps”");
  await expect(title).toHaveValue("Print the maps");
  // The title at GitHub isn't theirs, so nobody keeps that.
  await title.fill("Faster maps");
  hall.github.preview = { id: "p2", private: true, shared: shared(PULL, "Even faster maps") };
  await page.reload();
  await button(page, "Make a card").click();
  await expect(title).toHaveValue("Even faster maps");
});

withHall("a card gets a link that somebody chooses from GitHub", async ({ page, hall }) => {
  await hall.opens();
  const issue = item({ number: 12, kind: "issue", title: "Slow tiles", url: ISSUE });
  hall.github.items = ({ kind }) => page1([kind === "issue" ? issue : item()]);
  const summary = {
    id: "k1",
    column: "todo",
    title: "Tiles",
    priority: "none",
    labels: [],
    assignees: [],
    startAt: null,
    dueAt: null,
    estimateMinutes: null,
    hasNotes: false,
    checklistDone: 0,
    checklistTotal: 0,
    links: 0,
    files: 0,
    timer: { trackedMs: 0, running: null },
    archived: false,
    creator: "eli",
    createdAt: 1,
    updatedAt: 1,
    revision: 1,
    damaged: false,
  };
  const board = {
    id: "b1",
    name: "Launch",
    description: "",
    columns: [{ id: "todo", name: "To do" }],
    labels: [],
    private: false,
    members: [],
    creator: "eli",
    archived: false,
    createdAt: 1,
    updatedAt: 1,
    revision: 1,
    damaged: false,
  };
  const card = { board: "b1", summary, notes: "", checklist: [], githubLinks: [], links: [], files: [] };
  await hall.stream("board:b1", { board, cards: [summary] });
  const comments = { comments: [], next: null };
  await hall.stream("card:k1", { card, comments, activity: [] });
  await hall.answer("board.update_card", 2);
  await start(page, "/board/b1/card/k1");
  await button(page, "Choose from GitHub").click();
  const form = dialog(page, "Choose from GitHub");
  await form.getByLabel("Repository").selectOption("ridgeline/maps");
  await expect(form.getByRole("list", { name: "Open pull requests" })).toContainText("Faster maps");
  await form.getByRole("list", { name: "Open issues" }).getByRole("button").click();
  await expect(form).toHaveCount(0);
  await expect(page.getByRole("link", { name: "ridgeline/maps #12" })).toBeVisible();
});

const talk = (...messages) => ({ window: { messages, older: false, newer: false }, read: 9 });

withHall("a reader without an account sees only what the author shared", async ({ page, hall }) => {
  await hall.opens({ connected: false });
  const one = message("m1", 1, "mira", `See ${PULL} and ${ISSUE}`);
  await hall.stream("chat:general", talk(one, message("m2", 2, "mira", "Lunch?")));
  await hall.answer("github.cards", [{ message: "m1", shared: shared(PULL, "Faster maps") }]);
  await start(page, "/chat/general");
  const cards = view(page).getByRole("list", { name: "From GitHub" });
  await expect(cards.getByRole("listitem")).toHaveCount(1);
  await expect(cards).toContainText("Faster maps");
  await expect(cards).toContainText("ridgeline/maps#7 · Pull request, open");
  // Nothing was asked about the other link, and nobody is told that there is more.
  expect(hall.asked).toEqual([]);
  await expect(button(page, /Show others/)).toHaveCount(0);
});

withHall("an author shows others a title, and takes it back", async ({ page, hall }) => {
  await hall.opens();
  await hall.stream("chat:general", talk(message("m1", 1, "eli", `See ${PULL}`)));
  hall.github.resolve = [{ url: PULL, now: shared(PULL, "Faster maps") }];
  hall.github.preview = { id: "p1", private: true, shared: shared(PULL, "Faster maps") };
  await start(page, "/chat/general");
  const cards = view(page).getByRole("list", { name: "From GitHub" });
  await expect(cards).toContainText("Only you see this, with your account");
  await button(page, "Show others the title of ridgeline/maps#7").click();
  const question = dialog(page, "Show others the title?");
  await expect(question).toContainText("Everyone who can read this will see “Faster maps”");
  await expect(question).toContainText("private repository");

  await hall.answer("github.shareLink", null);
  await hall.answer("github.cards", [{ message: "m1", shared: shared(PULL, "Faster maps") }]);
  await question.getByRole("button", { name: "Show it" }).click();
  await expect(question).toHaveCount(0);
  const again = talk(message("m1", 1, "eli", `See ${PULL}`));
  await hall.stream("chat:general", again, "github", { message: "m1" });
  await expect(cards).not.toContainText("Only you see this");

  await hall.answer("github.unshareLink", null);
  await button(page, "Hide the title of ridgeline/maps#7 from others").click();
  await hall.answer("github.cards", []);
  await hall.stream("chat:general", again, "github", { message: "m1" });
  await expect(cards).toContainText("Only you see this, with your account");
});

withHall("nobody shows others the title of another link than they chose", async ({
  page,
  hall,
  server,
}) => {
  await hall.opens();
  await hall.stream("chat:general", talk(message("m1", 1, "eli", `See ${PULL} and ${ISSUE}`)));
  const issue = shared(ISSUE, "Slow tiles", { kind: "issue" });
  hall.github.resolve = [
    { url: PULL, now: shared(PULL, "Faster maps") },
    { url: ISSUE, now: issue },
  ];
  const gate = Promise.withResolvers();
  hall.github.preview = async ({ url }) => {
    if (url !== PULL) return { id: "p12", private: true, shared: issue };
    await gate.promise;
    return { id: "p7", private: true, shared: shared(PULL, "Faster maps") };
  };
  const previews = () => hall.asked.filter(({ name }) => name === "preview").length;
  await start(page, "/chat/general");
  const question = dialog(page, "Show others the title?");
  const agree = question.getByRole("button", { name: "Show it" });
  await button(page, "Show others the title of ridgeline/maps#7").click();
  await expect(agree).toBeDisabled();
  await expect.poll(previews).toBe(1);
  await question.getByRole("button", { name: "Close" }).click();
  await button(page, "Show others the title of ridgeline/maps#12").click();
  await expect(question).toContainText("“Slow tiles”");
  // The answer about the first one comes last.
  gate.resolve();
  await page.waitForTimeout(500);
  await expect(question).toContainText("“Slow tiles”");
  await expect(question).not.toContainText("Faster maps");
  await hall.answer("github.shareLink", null);
  await agree.click();
  await expect(question).toHaveCount(0);
  const { log } = await server("log");
  const sent = log.filter(({ frame }) => frame?.name === "github.shareLink");
  expect(sent.map(({ frame }) => frame.args.preview)).toEqual(["p12"]);
});

withHall("what waits is asked for again after a long time away", async ({ page, hall, server }) => {
  await hall.opens();
  await start(page, "/github");
  await expect(heading(page)).toHaveText("GitHub");
  const waits = view(page).getByRole("list", { name: "Your review is wanted" });
  await expect(waits).toHaveCount(0);
  await server("outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  const items = [{ reason: "reviewRequested", item: item() }];
  await hall.answer("github.queue", { items, syncedAt: Date.now() });
  // The page hears of this only as part of a new snapshot.
  const eli = { member: true, directs: [], more: false, preferences: [] };
  await hall.stream("user:eli", eli, "github.queue", {});
  await server("outage", { on: false });
  await expect(waits.getByRole("link")).toHaveText(["Faster maps"], { timeout: 30_000 });
});

withHall("without an account the page says how to connect one", async ({ page, hall }) => {
  await hall.opens({ connected: false });
  await start(page, "/github");
  await expect(view(page)).toContainText("Connect your GitHub account");
  await view(page).getByRole("link", { name: "Connected accounts" }).click();
  await expect(heading(page)).toHaveText("Connected accounts");
});
