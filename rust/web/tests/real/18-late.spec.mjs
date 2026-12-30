// Whoever types is quicker than the server. What comes late fills only what nobody has touched.
import { OWNER, expect, slow, test, view } from "./people.mjs";

const field = (scope, name) => scope.getByRole("textbox", { name, exact: true });
const unique = (name) => `${name}-${Date.now().toString(36)}`;
const OTHERS = "Somebody else has changed this meanwhile.";

/** Answers to this question wait, until the function that comes back is called. */
async function hold(person, question) {
  let letThrough;
  const gate = new Promise((open) => (letThrough = open));
  await person.context.route(`**/v2/query/${question}`, async (route) => {
    await gate;
    await route.continue();
  });
  return letThrough;
}

test("the page for mail leaves alone what is typed before it knows what is saved", async ({
  owner,
}) => {
  const saved = await owner.ask("mail.settings");
  const letThrough = await hold(owner, "mail.settings");
  const page = await owner.open("/admin/mail");
  const sender = field(view(page), "Sender");
  await sender.fill("Trail desk <trail@example.test>");
  await expect(field(view(page), "Host")).toHaveValue("");
  letThrough();
  await expect(field(view(page), "Host")).toHaveValue(saved.host);
  await expect(field(view(page), "Port")).toHaveValue(String(saved.port));
  await expect(view(page).getByLabel("Encryption")).toHaveValue(saved.tls);
  await expect(sender).toHaveValue("Trail desk <trail@example.test>");
  // Nobody else has changed anything, so nobody has to choose.
  await expect(view(page).getByText(OTHERS)).toHaveCount(0);
});

test("two owners don't undo each other's mail settings", async ({ owner }) => {
  const saved = await owner.ask("mail.settings");
  const { provider, sender, host, port, tls, username } = saved;
  const change = (more) => owner.post("/v2/admin/mail", { provider, sender, host, port, tls, username, ...more });
  const now = async () => (await owner.ask("mail.settings")).sender;
  const page = await owner.open("/admin/mail");
  const own = field(view(page), "Sender");
  await expect(own).toHaveValue(sender);
  try {
    await own.fill("Trail desk <trail@example.test>");
    await change({ sender: "Hut desk <hut@example.test>" });
    await view(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect(view(page).getByText(OTHERS)).toBeVisible();
    await expect(own).toHaveValue("Trail desk <trail@example.test>");
    expect(await now()).toBe("Hut desk <hut@example.test>");
    await view(page).getByRole("button", { name: "Keep mine" }).click();
    await view(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(now).toBe("Trail desk <trail@example.test>");
  } finally {
    await change({});
    // Nobody gets a letter before a test has gone out.
    await owner.post("/v2/admin/mail/test", { to: OWNER.email });
  }
});

test("a profile leaves alone what is typed before it is here", async ({ member }) => {
  const theo = await member("Theo Park");
  await theo.run("people.set_bio", { bio: "Keeps the huts" });
  await theo.run("people.set_status_text", { text: "On the ridge", until: null });
  const profile = await hold(theo, "people.profile");
  const status = await hold(theo, "people.status");
  const page = await theo.open("/settings");
  await field(view(page), "About you").fill("Keeps the maps");
  // The name was there before, and the status text isn't touched.
  await expect(field(view(page), "Name")).toHaveValue("Theo Park");
  profile();
  status();
  await expect(field(view(page), "Status text")).toHaveValue("On the ridge");
  await expect(field(view(page), "About you")).toHaveValue("Keeps the maps");
});

test("saving what isn't here yet empties nothing", async ({ member }) => {
  const theo = await member("Theo Park");
  await theo.run("people.set_bio", { bio: "Keeps the huts" });
  await theo.run("people.set_status_text", { text: "On the ridge", until: null });
  const bio = async () => (await theo.ask("people.profile", { user: theo.user })).bio;
  const profile = await hold(theo, "people.profile");
  const status = await hold(theo, "people.status");
  const page = await theo.open("/settings");
  const press = (name) => view(page).getByRole("button", { name, exact: true }).click();
  await press("Save the text");
  await press("Save the status");
  profile();
  status();
  await expect(field(view(page), "About you")).toHaveValue("Keeps the huts");
  await expect(field(view(page), "Status text")).toHaveValue("On the ridge");
  await expect(page.locator("body > .quiet")).toContainText("Saved");
  expect(await bio()).toBe("Keeps the huts");
  expect((await theo.ask("people.status")).presence.text.text).toBe("On the ridge");
  // Whoever has typed by then reads what they would replace.
  const late = await hold(theo, "people.profile");
  await page.reload();
  await field(view(page), "About you").fill("Keeps the maps");
  await press("Save the text");
  late();
  await expect(view(page).getByText("Keeps the huts", { exact: true })).toBeVisible();
  await expect(field(view(page), "About you")).toHaveValue("Keeps the maps");
  expect(await bio()).toBe("Keeps the huts");
  await press("Keep mine");
  await press("Save the text");
  await expect.poll(bio).toBe("Keeps the maps");
});

test("a page asks before it closes over a profile or a note that isn't saved", async ({ member }) => {
  const theo = await member("Theo Park");
  const nora = await member("Nora Finch");
  const closes = async (page) => {
    const asked = page.waitForEvent("dialog");
    const closing = page.close({ runBeforeUnload: true });
    const dialog = await asked;
    expect(dialog.type()).toBe("beforeunload");
    await dialog.accept();
    await closing;
  };
  for (const [path, name] of [
    ["/settings", "About you"],
    [`/people/${nora.user}`, "Your private note"],
  ]) {
    const page = await theo.open(path);
    // Browsers ask only for a page that somebody has used.
    await field(view(page), name).click();
    await field(view(page), name).fill("Three paragraphs");
    await closes(page);
  }
  // Saved, it asks nothing.
  const page = await theo.open("/settings");
  await field(view(page), "About you").click();
  await field(view(page), "About you").fill("Three paragraphs");
  await view(page).getByRole("button", { name: "Save the text" }).click();
  await expect(page.locator("body > .quiet")).toContainText("Saved");
  let asked = false;
  page.on("dialog", (dialog) => {
    asked = true;
    return dialog.accept();
  });
  const gone = page.waitForEvent("close");
  await page.close({ runBeforeUnload: true });
  await gone;
  expect(asked).toBe(false);
});

test("a text about oneself from another device isn't replaced without a word", async ({ member }) => {
  const theo = await member("Theo Park");
  await theo.run("people.set_bio", { bio: "Keeps the huts" });
  const page = await theo.open("/settings");
  const about = field(view(page), "About you");
  await expect(about).toHaveValue("Keeps the huts");
  await about.fill("Keeps the maps");
  await theo.run("people.set_bio", { bio: "Keeps the boats" });
  const bio = async () => (await theo.ask("people.profile", { user: theo.user })).bio;
  await view(page).getByRole("button", { name: "Save the text" }).click();
  await expect(view(page).getByText(OTHERS)).toBeVisible();
  await expect(view(page).getByText("Keeps the boats", { exact: true })).toBeVisible();
  await expect(about).toHaveValue("Keeps the maps");
  expect(await bio()).toBe("Keeps the boats");
  await view(page).getByRole("button", { name: "Keep mine" }).click();
  await view(page).getByRole("button", { name: "Save the text" }).click();
  await expect.poll(bio).toBe("Keeps the maps");
});

test("what is typed after Save isn't saved with it", async ({ member }) => {
  const theo = await member("Theo Park");
  await theo.run("people.set_bio", { bio: "Keeps the huts" });
  const page = await theo.open("/settings");
  const about = field(view(page), "About you");
  await expect(about).toHaveValue("Keeps the huts");
  const bio = async () => (await theo.ask("people.profile", { user: theo.user })).bio;
  // The page asks first whether another device has changed it, and that takes a while.
  const letThrough = await hold(theo, "people.profile");
  const asks = page.waitForRequest("**/v2/query/people.profile");
  await about.fill("Keeps the maps");
  await view(page).getByRole("button", { name: "Save the text" }).click();
  await asks;
  await about.fill("Keeps the maps and is looking for");
  letThrough();
  await expect(page.locator("body > .quiet")).toContainText("Saved");
  expect(await bio()).toBe("Keeps the maps");
  await expect(about).toHaveValue("Keeps the maps and is looking for");
  await expect(view(page).getByText(OTHERS)).toHaveCount(0);
});

test("a note and a nickname stay while something else about the person comes", async ({
  owner,
  member,
}) => {
  const theo = await member(unique("Theo"));
  await owner.run("people.write_note", { about: theo.user, body: "Knows the boat house" });
  const ranger = unique("ranger");
  const role = await owner.run("access.create_role", { name: ranger, permissions: "0" });
  const note = await hold(owner, "people.note");
  const page = await owner.open(`/people/${theo.user}`);
  const nickname = field(view(page), "Nickname in this workspace");
  await nickname.fill("The one with the keys");
  await field(view(page), "Your private note").fill("Has the keys");
  note();
  await owner.run("access.assign_role", { user: theo.user, role });
  await expect(view(page).getByRole("checkbox", { name: ranger })).toBeChecked();
  await expect(nickname).toHaveValue("The one with the keys");
  await expect(field(view(page), "Your private note")).toHaveValue("Has the keys");
  // Saving would replace a note that they haven't seen, so it stands beside theirs.
  await expect(view(page).getByText("Knows the boat house")).toBeVisible();

  // This one is about the same words, so both stand there.
  await owner.run("access.set_nickname", { user: theo.user, nickname: "Keys" });
  await expect(view(page).getByText(OTHERS)).toBeVisible();
  await expect(nickname).toHaveValue("The one with the keys");
  await view(page).getByRole("button", { name: "Take theirs" }).click();
  await expect(nickname).toHaveValue("Keys");
});

test("saving one value for signing in leaves the next one alone", async ({ owner }) => {
  const page = await owner.open("/admin/sign-in");
  const own = (key) => page.getByRole("textbox", { name: new RegExp(`^${key} \\(`) });
  const value = (key) => view(page).locator(own(key));
  // What `has` gets is looked for inside each item, so it can't start at the view.
  const row = (key) => view(page).getByRole("listitem").filter({ has: own(key) });
  try {
    await value("GOOGLE_CLIENT_ID").fill("not saved yet");
    await value("GITHUB_CLIENT_ID").fill("synthetic-client");
    await row("GITHUB_CLIENT_ID").getByRole("button", { name: "Save", exact: true }).click();
    await expect(value("GITHUB_CLIENT_ID")).toHaveAccessibleName("GITHUB_CLIENT_ID (set here)");
    await expect(value("GITHUB_CLIENT_ID")).toHaveValue("synthetic-client");
    await expect(value("GOOGLE_CLIENT_ID")).toHaveValue("not saved yet");
  } finally {
    await owner.post("/v2/admin/sign-in", { clear: ["GITHUB_CLIENT_ID"] });
  }
});

test("an exception never takes the place of those that aren't here yet", async ({
  owner,
  newChannel,
}) => {
  const channel = await newChannel("cellar");
  const scope = { type: "channel", id: channel };
  const [cook, guest] = [unique("cook"), unique("guest")];
  const make = (name) => owner.run("access.create_role", { name, permissions: "0" });
  const roles = { cook: await make(cook), guest: await make(guest) };
  // `PinMessages` and `AddReactions`.
  const [pin, react] = [String(1n << 20n), String(1n << 17n)];
  const refused = (role, deny) => ({ target: { type: "role", id: role }, allow: "0", deny });
  const letThrough = await hold(owner, "access.overrides");
  const page = await owner.open(`/chat/${channel}`);
  await view(page).getByRole("button", { name: "Channel menu" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Channel settings" }).click();
  await expect(dialog.getByRole("heading", { name: "Exceptions for roles and people" })).toBeVisible();
  const add = dialog.getByRole("combobox", { name: "Add an exception for a role" });
  await expect(add).toHaveCount(0);
  letThrough();
  await add.selectOption({ label: cook });
  // Meanwhile somebody else refuses something to both.
  const overrides = [refused(roles.cook, react), refused(roles.guest, react)];
  await owner.run("access.set_overrides", { scope, overrides });
  await dialog.getByRole("combobox", { name: "Pin messages" }).selectOption({ label: "Refused" });
  await dialog.getByRole("button", { name: "Save this exception" }).click();
  await expect(dialog.getByRole("button", { name: "Save this exception" })).toHaveCount(0);
  const now = await owner.ask("access.overrides", { scope });
  const of = (role) => now.find((one) => one.target.id === role);
  expect(of(roles.guest).deny).toBe(react);
  expect(BigInt(of(roles.cook).deny)).toBe(BigInt(react) | BigInt(pin));
});

test.describe("one's own texts, without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("an answer from before a save puts nothing old back", async ({ member }) => {
    const theo = await member("Theo Park");
    await theo.run("people.set_status", { choice: "dnd" });
    await theo.run("people.set_status_text", { text: "On the ridge", until: null });
    const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
    await theo.context.route("**/v2/query/people.status", async (route) => {
      // The server says it now, and it arrives later.
      const response = await route.fetch();
      asked.resolve();
      await gate.promise;
      await route.fulfill({ response });
    });
    const page = await theo.open("/settings");
    await asked.promise;
    await field(view(page), "Status text").fill("In the hut");
    await view(page).getByRole("button", { name: "Save the status" }).click();
    await expect(page.locator("body > .quiet")).toContainText("Saved");
    gate.resolve();
    // This part of the answer is news, so the answer is here.
    await expect(view(page).getByRole("combobox", { name: "Status" })).toHaveValue("dnd");
    await expect(field(view(page), "Status text")).toHaveValue("In the hut");
    expect((await theo.ask("people.status")).presence.text.text).toBe("In the hut");
  });

  test("a text that was typed, saved and emptied again replaces none that nobody has read", async ({
    member,
  }) => {
    const theo = await member("Theo Park");
    await theo.run("people.set_bio", { bio: "Keeps the huts" });
    const letThrough = await hold(theo, "people.profile");
    const page = await theo.open("/settings");
    const about = field(view(page), "About you");
    await about.fill("Keeps the maps");
    await view(page).getByRole("button", { name: "Save the text" }).click();
    await about.fill("");
    letThrough();
    await expect(view(page).getByText(OTHERS)).toBeVisible();
    await expect(view(page).getByText("Keeps the huts", { exact: true })).toBeVisible();
    await expect(about).toHaveValue("");
    const bio = async () => (await theo.ask("people.profile", { user: theo.user })).bio;
    expect(await bio()).toBe("Keeps the huts");
    await view(page).getByRole("button", { name: "Take theirs" }).click();
    await expect(about).toHaveValue("Keeps the huts");
  });

  /** The first answer to this question after the call waits until what comes back is called. */
  async function holdOne(person, question) {
    const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
    const one = async (route) => {
      const response = await route.fetch();
      asked.resolve();
      await gate.promise;
      await route.fulfill({ response });
    };
    await person.context.route(`**/v2/query/${question}`, one, { times: 1 });
    return { asked: asked.promise, letThrough: gate.resolve };
  }

  test("an earlier save never replaces a later text about oneself", async ({ member }) => {
    const theo = await member("Theo Park");
    await theo.run("people.set_bio", { bio: "Keeps the huts" });
    const page = await theo.open("/settings");
    const about = field(view(page), "About you");
    await expect(about).toHaveValue("Keeps the huts");
    const save = () => view(page).getByRole("button", { name: "Save the text" }).click();
    const bio = async () => (await theo.ask("people.profile", { user: theo.user })).bio;
    const { asked, letThrough } = await holdOne(theo, "people.profile");
    await about.fill("Keeps the maps");
    await save();
    await asked;
    await about.fill("Keeps the boats");
    await save();
    // Time enough for the second one, if it didn't wait for the first.
    await page.waitForTimeout(1_000);
    letThrough();
    await expect.poll(bio).toBe("Keeps the boats");
    await page.waitForTimeout(1_000);
    expect(await bio()).toBe("Keeps the boats");
    await expect(about).toHaveValue("Keeps the boats");
    await expect(view(page).getByText(OTHERS)).toHaveCount(0);
  });

  test("an earlier save never replaces later mail settings", async ({ owner }) => {
    const saved = await owner.ask("mail.settings");
    const { provider, sender, host, port, tls, username } = saved;
    const now = async () => (await owner.ask("mail.settings")).sender;
    const page = await owner.open("/admin/mail");
    const own = field(view(page), "Sender");
    await expect(own).toHaveValue(sender);
    const save = () => view(page).getByRole("button", { name: "Save", exact: true }).click();
    try {
      const { asked, letThrough } = await holdOne(owner, "mail.settings");
      await own.fill("Trail desk <trail@example.test>");
      await save();
      await asked;
      await own.fill("Hut desk <hut@example.test>");
      await save();
      await page.waitForTimeout(1_000);
      letThrough();
      await expect.poll(now).toBe("Hut desk <hut@example.test>");
      await page.waitForTimeout(1_000);
      expect(await now()).toBe("Hut desk <hut@example.test>");
      await expect(own).toHaveValue("Hut desk <hut@example.test>");
    } finally {
      await owner.post("/v2/admin/mail", { provider, sender, host, port, tls, username });
      // Nobody gets a letter before a test has gone out.
      await owner.post("/v2/admin/mail/test", { to: OWNER.email });
    }
  });

  test("a status that can't be read says so, and can be asked for again", async ({ member }) => {
    const theo = await member("Theo Park");
    await theo.run("people.set_status", { choice: "dnd" });
    const refuse = (route) =>
      route.fulfill({ status: 503, json: { code: "unavailable", message: "Not today." } });
    await theo.context.route("**/v2/query/people.status", refuse);
    const page = await theo.open("/settings");
    const lost = view(page).getByText("Your status couldn't be loaded.");
    await expect(lost).toBeVisible();
    await theo.context.unroute("**/v2/query/people.status", refuse);
    await view(page).getByRole("button", { name: "Load the status again" }).click();
    await expect(view(page).getByRole("combobox", { name: "Status" })).toHaveValue("dnd");
    await expect(lost).toHaveCount(0);
  });
});

test.describe("lists, without a service worker", () => {
  // The browser may keep what goes through the worker from the test.
  test.use({ serviceWorkers: "block" });

  test("a list that can't be read never looks like an empty one", async ({ owner }) => {
    const refusal = { code: "invalid", message: "Not today." };
    const refuse = (route) => route.fulfill({ status: 400, json: refusal });
    for (const [path, question, none] of [
      ["/admin/bans", "access.bans", "Nobody is banned."],
      ["/admin/invites", "access.allowlist", "Nobody."],
      ["/admin/audit", "access.audit", "Nothing like that is in the log."],
    ]) {
      await owner.context.route(`**/v2/query/${question}`, refuse);
      const page = await owner.open(path);
      await expect(view(page).getByRole("alert").filter({ hasText: "Not today." })).toBeVisible();
      await expect(view(page).getByText(none, { exact: true })).toHaveCount(0);
      await owner.context.unroute(`**/v2/query/${question}`, refuse);
      await view(page).getByRole("button", { name: "Try again" }).click();
      await expect(view(page).getByText("Not today.")).toHaveCount(0);
      await expect(view(page).getByRole("button", { name: "Try again" })).toHaveCount(0);
      await page.close();
    }
  });
});

test("a late answer closes no editor that somebody goes on with", async ({ owner }) => {
  const names = [unique("Lake"), unique("Ridge")];
  for (const name of names) await owner.run("access.create_category", { name });
  const { held, hold: keep, release } = await slow(owner);
  const page = await owner.open("/admin/channels");
  const change = (name) => view(page).getByRole("button", { name: `Change ${name}`, exact: true });
  const dialog = page.getByRole("dialog", { name: "Category" });
  const called = dialog.getByRole("textbox", { name: "Name", exact: true });
  const save = () => dialog.getByRole("button", { name: "Save", exact: true }).click();
  await change(names[0]).click();
  await called.fill(`${names[0]} one`);
  keep();
  await save();
  await expect.poll(() => held.length).toBe(1);
  await called.fill(`${names[0]} two`);
  release();
  await expect(page.locator("body > .quiet")).toContainText("Saved. What you have changed since");
  await expect(called).toHaveValue(`${names[0]} two`);
  // Nor one that is about something else by then.
  keep();
  await save();
  await expect.poll(() => held.length).toBe(1);
  await dialog.getByRole("button", { name: "Close" }).click();
  await change(names[1]).click();
  await called.fill("Half a name");
  release();
  await expect(change(`${names[0]} two`)).toHaveCount(1);
  await expect(called).toHaveValue("Half a name");
  await expect(dialog).toBeVisible();
});
