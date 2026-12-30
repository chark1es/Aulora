// Planning a meeting in the released client while the server gives no answer. The fake one plays a
// workspace, and does each operation once, like the real one.
import { Hall } from "./hall.mjs";
import { expect, start, test } from "./support.mjs";

test.use({ serviceWorkers: "block" });

const view = (page) => page.locator("[data-view]:not([inert])");
const heading = (page) => view(page).getByRole("heading", { level: 1 });
const button = (within, name) => within.getByRole("button", { name, exact: true });
const planning = (page) => page.getByRole("dialog", { name: "Plan a meeting" });
// Nobody knows then whether the server has done it.
const silence = { code: "unavailable", message: "Not now." };
// The connection tries a few times by itself before it says so.
const GIVES_UP = { timeout: 40_000 };

const porch = {
  id: "porch",
  kind: "voice",
  name: "Porch",
  topic: null,
  category: null,
  position: 0,
  private: false,
  archived: false,
  joined: true,
  slowmodeSeconds: 0,
  permissions: String(1 << 22),
  people: [],
};
const planned = (id, title) => ({
  id,
  title,
  description: "",
  startsAt: Date.now() + 3_600_000,
  durationMinutes: 30,
  leadMinutes: 5,
  opensAt: Date.now() + 3_300_000,
  endsAt: Date.now() + 5_400_000,
  channel: "porch",
  inviteOnly: false,
  people: [],
  roles: [],
  createdBy: "eli",
  status: "scheduled",
  locked: false,
  call: null,
  invited: true,
  hosts: true,
  early: true,
  copied: false,
});

/** From now on the clock of the page can be set: `window.shift` is in milliseconds. */
const hasClock = (page) =>
  page.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });
/**
 * Nothing that is stored can be read any more until the server says yes again, as after weeks without
 * it. Not with weeks that go by: then the page connects anew by itself, and nobody knows when.
 */
const locksStore = (page) => page.evaluate(() => (window.shift = -60 * 60 * 1000));

class Planner extends Hall {
  async opens() {
    const sections = [["meetings", "available"]];
    await super.opens({ sections, addons: ["scheduledCalls"], channels: [porch] });
    await this.has([]);
  }

  async has(meetings) {
    const all = { meetings, own: [], waiting: [] };
    await this.stream("meetings", all, "meetings", all);
  }

  /** Somebody turns meetings off, or on again. */
  offers(addons) {
    return this.stream("workspace", null, "workspace", { ...this.workspace, addons });
  }

  fails(failure, more = {}) {
    return this.server("answer", { name: "meetings.create", failure, ...more });
  }

  /** The operation and the content of each time that a meeting was sent. */
  async tries() {
    const frames = (await this.read()).map(({ frame }) => frame);
    const own = frames.filter((one) => one?.type === "command" && one.name === "meetings.create");
    return own.map(({ op, args }) => ({ op, title: args.title }));
  }
}

async function plan(page, title) {
  await start(page, "/meetings");
  await button(view(page), "Plan a meeting").click();
  const form = planning(page);
  await form.getByRole("textbox", { name: "Title" }).fill(title);
  await form.getByRole("combobox", { name: "Where" }).selectOption("porch");
  await button(form, "Plan the meeting").click();
  return form;
}

test("a meeting without an answer is sent again as the same one", async ({ page, server }) => {
  const hall = new Planner(server);
  await hall.opens();
  await hall.fails(silence);
  const form = await plan(page, "Trail review");
  await expect(form.getByRole("alert")).toContainText("The server hasn’t answered yet", GIVES_UP);
  // Nobody makes another meeting of it, and nobody sends a second one.
  await expect(form.getByRole("textbox", { name: "Title" })).toBeDisabled();
  await expect(button(form, "Plan the meeting")).toBeDisabled();
  await hall.has([planned("m1", "Trail review")]);
  await hall.answer("meetings.create", "m1");
  await expect(form).toHaveCount(0, GIVES_UP);
  await expect(heading(page)).toHaveText("Trail review");
  const tries = await hall.tries();
  expect(tries.length).toBeGreaterThan(1);
  expect(new Set(tries.map(({ op }) => op)).size).toBe(1);
});

test("a page that closes before the answer plans no second meeting", async ({ page, server }) => {
  const hall = new Planner(server);
  await hall.opens();
  await hall.fails(silence);
  const form = await plan(page, "Trail review");
  await expect.poll(async () => (await hall.tries()).length).toBeGreaterThan(0);
  await page.reload();
  // Whoever wants to plan it again finds that it is still on its way.
  await button(view(page), "Plan a meeting").click();
  await expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("Trail review");
  await expect(button(form, "Plan the meeting")).toBeDisabled();
  await hall.answer("meetings.create", "m1");
  await expect(form).toHaveCount(0, GIVES_UP);
  const before = await hall.tries();
  expect(before.length).toBeGreaterThan(1);
  expect(new Set(before.map(({ op }) => op)).size).toBe(1);

  // It is done, so the next page has nothing to send, and the form is empty again.
  await page.reload();
  await button(view(page), "Plan a meeting").click();
  await expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("");
  expect(await hall.tries()).toHaveLength(before.length);
});

test("a meeting that was refused can be changed, and is another one then", async ({
  page,
  server,
}) => {
  const hall = new Planner(server);
  await hall.opens();
  await hall.fails({ code: "conflict", message: "There are too many meetings." }, { once: true });
  await hall.answer("meetings.create", "m2");
  await hall.has([planned("m2", "Roof review")]);
  const form = await plan(page, "Trail review");
  await expect(form.getByRole("alert")).toHaveText("There are too many meetings.");
  await form.getByRole("textbox", { name: "Title" }).fill("Roof review");
  await button(form, "Plan the meeting").click();
  await expect(heading(page)).toHaveText("Roof review");
  const [first, second] = await hall.tries();
  expect([first.title, second.title]).toEqual(["Trail review", "Roof review"]);
  expect(second.op).not.toBe(first.op);
});

test("a meeting that this browser remembers late leaves the form alone", async ({ page, server }) => {
  const hall = new Planner(server);
  await hall.opens();
  await hasClock(page);
  await hall.fails(silence);
  const form = await plan(page, "Trail review");
  await expect.poll(async () => (await hall.tries()).length).toBeGreaterThan(0);
  await page.reload();
  const begin = button(view(page), "Plan a meeting");
  await expect(begin).toBeVisible();
  // Meetings are off for a while, and then this browser can't read what it had.
  await hall.offers([]);
  await expect(begin).toHaveCount(0);
  await locksStore(page);
  await hall.offers(["scheduledCalls"]);
  await begin.click();
  const title = form.getByRole("textbox", { name: "Title" });
  await expect(title).toHaveValue("");
  await title.fill("Roof review");
  await form.getByRole("combobox", { name: "Where" }).selectOption("porch");
  await hall.answer("meetings.create", "m1");
  await hall.has([planned("m1", "Roof review")]);
  await server("drop");
  await expect(form.getByRole("alert")).toContainText("You planned another meeting here earlier", {
    timeout: 30_000,
  });
  await expect(title).toHaveValue("Roof review");
  await expect(title).toBeEnabled();

  // The one from before goes on once this one is done, and is still the same.
  const trail = async () => (await hall.tries()).filter((one) => one.title === "Trail review");
  const before = (await trail()).length;
  await button(form, "Plan the meeting").click();
  await expect(form).toHaveCount(0, GIVES_UP);
  await expect.poll(async () => (await trail()).length, GIVES_UP).toBeGreaterThan(before);
  expect(new Set((await trail()).map(({ op }) => op)).size).toBe(1);
  expect((await hall.tries()).some((one) => one.title === "Roof review")).toBe(true);
});
