// Whoever types is quicker than the server. What comes late fills only what nobody has touched.
import { OWNER, expect, heading, slow, stage, test, view } from "./people.mjs";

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

/** Goes to another address as a link does, so the page isn't loaded again. */
async function goTo(page, path) {
  await page.evaluate((path) => {
    history.pushState(null, "", path);
    dispatchEvent(new PopStateEvent("popstate"));
  }, path);
  await expect(heading(page)).not.toBeEmpty();
}
/** More views than stay in the page, so one from before goes unless something holds it. */
async function goAround(page) {
  const others = ["appearance", "servers", "log"].map((name) => `/settings/${name}`);
  for (const path of [...others, "/people", "/for-you", "/chat"]) await goTo(page, path);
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

  test("an earlier answer about the account puts no earlier name back", async ({ member }) => {
    const theo = await member("Theo Park");
    const page = await theo.open("/settings");
    const name = field(view(page), "Name");
    await expect(name).toHaveValue("Theo Park");
    const save = () => view(page).getByRole("button", { name: "Save the name" }).click();
    const called = async () => (await theo.ask("identity.me")).name;
    const { asked, letThrough } = await holdOne(theo, "identity.me");
    await name.fill("Theo Lake");
    await save();
    await asked;
    await name.fill("Theo Ridge");
    const newer = page.waitForResponse("**/v2/query/identity.me");
    await save();
    await (await newer).finished();
    await expect.poll(called).toBe("Theo Ridge");
    letThrough();
    // Time enough for the one from before.
    await page.waitForTimeout(1_000);
    await expect(name).toHaveValue("Theo Ridge");
    await save();
    await page.waitForTimeout(1_000);
    expect(await called()).toBe("Theo Ridge");
  });

  test("an earlier value for signing in never replaces its correction", async ({ owner }) => {
    const [id, other] = ["GITHUB_CLIENT_ID", "GOOGLE_CLIENT_ID"];
    const sent = [];
    let gate = null;
    await owner.context.route("**/v2/admin/sign-in", async (route) => {
      const { set, clear } = route.request().postDataJSON();
      const key = set[0]?.[0] ?? clear[0];
      sent.push([key, set[0]?.[1] ?? null]);
      const own = key === id ? gate : null;
      if (own) gate = null;
      // It hasn't reached the server yet.
      await own?.promise;
      await route.continue();
    });
    const now = async (key) =>
      (await owner.ask("identity.settings")).settings.find((one) => one.key === key).value;
    const page = await owner.open("/admin/sign-in");
    const own = (key) => page.getByRole("textbox", { name: new RegExp(`^${key} \\(`) });
    const row = (key) => view(page).getByRole("listitem").filter({ has: own(key) });
    const save = async (key, value) => {
      await view(page).locator(own(key)).fill(value);
      await row(key).getByRole("button", { name: "Save", exact: true }).click();
    };
    const ours = () => sent.filter(([key]) => key === id).map(([, value]) => value);
    try {
      const first = (gate = Promise.withResolvers());
      await save(id, "synthetic-one");
      await expect.poll(ours).toEqual(["synthetic-one"]);
      await save(id, "synthetic-two");
      // Another setting has nothing to do with it, and doesn't wait.
      await save(other, "synthetic-other");
      await expect.poll(() => now(other)).toBe("synthetic-other");
      expect(ours()).toEqual(["synthetic-one"]);
      first.resolve();
      await expect.poll(() => now(id)).toBe("synthetic-two");
      await expect(row(id).getByRole("button", { name: /^Go back/ })).toBeVisible();
      await expect(view(page).locator(own(id))).toHaveValue("synthetic-two");

      // Going back to the environment's value is a change like the others.
      const second = (gate = Promise.withResolvers());
      await save(id, "synthetic-three");
      await expect.poll(ours).toEqual(["synthetic-one", "synthetic-two", "synthetic-three"]);
      await row(id).getByRole("button", { name: /^Go back/ }).click();
      await page.waitForTimeout(1_000);
      expect(ours()).toHaveLength(3);
      second.resolve();
      await expect.poll(ours).toHaveLength(4);
      await expect.poll(() => now(id)).toBe(null);
      await expect(view(page).locator(own(id))).toHaveValue("");
    } finally {
      await owner.post("/v2/admin/sign-in", { clear: [id, other] });
    }
  });

  /** Takes each change of the mail settings in place of the server, and the first once `gate` is open. */
  async function takesMail(owner, gate = Promise.resolve()) {
    const given = [];
    await owner.context.route("**/v2/admin/mail", async (route) => {
      given.push(route.request().postDataJSON());
      if (given.length === 1) await gate;
      await route.fulfill({ json: null });
    });
    const page = await owner.open("/admin/mail");
    const { sender } = await owner.ask("mail.settings");
    await expect(field(view(page), "Sender")).toHaveValue(sender);
    const save = () => view(page).getByRole("button", { name: "Save", exact: true }).click();
    return { given, page, save };
  }

  test("a password that waits is saved after its page had to make room", async ({ owner }) => {
    const gate = Promise.withResolvers();
    const { given, page, save } = await takesMail(owner, gate.promise);
    const password = view(page).getByLabel(/^Password/);
    await password.fill("synthetic-one");
    await save();
    await expect.poll(() => given.length).toBe(1);
    await password.fill("synthetic-two");
    await save();
    await goAround(page);
    gate.resolve();
    await expect
      .poll(() => given.map((one) => one.password))
      .toEqual(["synthetic-one", "synthetic-two"]);
  });

  test("a port that nobody sees doesn't stop Resend", async ({ owner }) => {
    const { given, page, save } = await takesMail(owner);
    await field(view(page), "Port").fill("");
    await view(page).getByLabel("Send with").selectOption("resend");
    await expect(field(view(page), "Port")).toHaveCount(0);
    await view(page).getByLabel(/^API key/).fill("synthetic-key");
    await save();
    await expect(view(page).getByText("Saved. Send a test now.")).toBeVisible();
    expect(given).toHaveLength(1);
    expect(given[0]).toMatchObject({ provider: "resend", resendKey: "synthetic-key" });
  });

  test("mail never says that it is saved beside why it isn't", async ({ owner }) => {
    const gate = Promise.withResolvers();
    const { given, page, save } = await takesMail(owner, gate.promise);
    await save();
    await expect.poll(() => given.length).toBe(1);
    await field(view(page), "Port").fill("none");
    await save();
    gate.resolve();
    await expect(view(page).getByText(/^The port is a number/)).toBeVisible();
    await expect(view(page).getByText("Saved. Send a test now.")).toHaveCount(0);
    expect(given).toHaveLength(1);
  });

  test("a note or a text about somebody that can't be read never looks like none", async ({
    member,
  }) => {
    const [theo, nora] = [await member(unique("Theo")), await member(unique("Nora"))];
    await nora.run("people.set_bio", { bio: "Keeps the huts" });
    const write = async (body) => {
      const seen = (await theo.ask("people.note", { about: nora.user }))?.updatedAt ?? null;
      await theo.run("people.write_note", { about: nora.user, body, seen });
    };
    await write("Has the key");
    const refuse = (route) =>
      route.fulfill({ status: 503, json: { code: "unavailable", message: "Not today." } });
    for (const name of ["profile", "note"]) {
      await theo.context.route(`**/v2/query/people.${name}`, refuse);
    }
    const page = await theo.open(`/people/${nora.user}`);
    const note = field(view(page), "Your private note");
    const lost = view(page).getByText("Your private note couldn't be loaded. Not today.");
    const silent = view(page).getByText(/^What is said here about this person couldn't be loaded/);
    await expect(lost).toBeVisible();
    await expect(silent).toBeVisible();
    await expect(view(page).getByText("Loading your note…")).toHaveCount(0);
    await theo.context.unroute("**/v2/query/people.note", refuse);
    await view(page).getByRole("button", { name: "Try again" }).last().click();
    await expect(note).toHaveValue("Has the key");
    await expect(lost).toHaveCount(0);
    // The other one comes by itself.
    await expect(silent).toBeVisible();
    await theo.context.unroute("**/v2/query/people.profile", refuse);
    await expect(view(page).getByText("Keeps the huts")).toBeVisible({ timeout: 30_000 });
    await expect(silent).toHaveCount(0);

    // The page stays, and what changes elsewhere comes to it.
    await write("Has the key of the boat");
    await expect(note).toHaveValue("Has the key of the boat");
    await goTo(page, "/people");
    await nora.run("people.set_bio", { bio: "Keeps the boats" });
    await goTo(page, `/people/${nora.user}`);
    await expect(view(page).getByText("Keeps the boats")).toBeVisible();
  });

  test("a note from another device isn't replaced before this page has heard of it", async ({
    member,
  }) => {
    const [theo, nora] = [await member(unique("Theo")), await member(unique("Nora"))];
    const kept = async () => (await theo.ask("people.note", { about: nora.user })).body;
    const page = await theo.open(`/people/${nora.user}`);
    const note = field(view(page), "Your private note");
    await expect(note).toBeVisible();
    await expect(view(page).getByText("Loading your note…")).toHaveCount(0);
    const { asked, letThrough } = await holdOne(theo, "people.note");
    await theo.run("people.write_note", { about: nora.user, body: "Knows the huts" });
    await asked;
    await note.fill("Moves in May");
    await view(page).getByRole("button", { name: "Save the note" }).click();
    const theirs = view(page).getByText(/^Your saved note says this/);
    await expect(theirs).toBeVisible();
    expect(await kept()).toBe("Knows the huts");
    letThrough();
    await page.waitForTimeout(1_000);
    await expect(theirs).toBeVisible();
    await expect(note).toHaveValue("Moves in May");
    await view(page).getByRole("button", { name: "Save the note" }).click();
    await expect.poll(kept).toBe("Moves in May");
    await expect(theirs).toHaveCount(0);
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

test("a save that waits leaves after its page had to make room", async ({ member }) => {
  const [theo, nora] = [await member(unique("Theo")), await member(unique("Nora"))];
  await theo.run("people.set_bio", { bio: "Keeps the huts" });
  await theo.run("people.write_note", { about: nora.user, body: "Keeps the huts" });
  const { held, hold: keep, release } = await slow(theo);
  for (const [path, name, action, now] of [
    [
      "/settings",
      "About you",
      "Save the text",
      async () => (await theo.ask("people.profile", { user: theo.user })).bio,
    ],
    [
      `/people/${nora.user}`,
      "Your private note",
      "Save the note",
      async () => (await theo.ask("people.note", { about: nora.user })).body,
    ],
  ]) {
    const page = await theo.open(path);
    const own = field(view(page), name);
    await expect(own).toHaveValue("Keeps the huts");
    const save = () => view(page).getByRole("button", { name: action }).click();
    keep();
    await own.fill("Keeps the maps");
    await save();
    await expect.poll(now).toBe("Keeps the maps");
    await expect.poll(() => held.length).toBeGreaterThan(0);
    // The field has the same text again as before, and looks as if nothing had changed.
    await own.fill("Keeps the huts");
    await save();
    await goAround(page);
    expect(await now()).toBe("Keeps the maps");
    release();
    await expect.poll(now).toBe("Keeps the huts");
    await goTo(page, path);
    await expect(own).toHaveValue("Keeps the huts");
    await page.close();
  }
});

test("the settings show a status that was set somewhere else since", async ({ member }) => {
  const theo = await member("Theo Park");
  await theo.run("people.set_status_text", { text: "On the ridge", until: null });
  const page = await theo.open("/settings");
  const text = field(view(page), "Status text");
  await expect(text).toHaveValue("On the ridge");
  await goTo(page, "/chat");
  const list = page.getByRole("navigation", { name: "Channels" });
  await list.getByRole("button", { name: /^Theo Park/ }).click();
  const dialog = page.getByRole("dialog", { name: "Your status" });
  await expect(field(dialog, "Status text")).toHaveValue("On the ridge");
  await dialog.getByRole("combobox", { name: "Status" }).selectOption("dnd");
  await field(dialog, "Status text").fill("In the hut");
  await dialog.getByRole("button", { name: "Save the status" }).click();
  await expect.poll(async () => (await theo.ask("people.status")).presence.text.text).toBe("In the hut");
  await dialog.getByRole("button", { name: "Close" }).click();
  await goTo(page, "/settings");
  await expect(text).toHaveValue("In the hut");
  await expect(view(page).getByRole("combobox", { name: "Status" })).toHaveValue("dnd");

  // What is typed here stays, and nothing replaces the other one without a choice.
  await text.fill("At the lake");
  await theo.run("people.set_status_text", { text: "On the road", until: null });
  await expect(view(page).getByText(OTHERS)).toBeVisible();
  await expect(text).toHaveValue("At the lake");
  await view(page).getByRole("button", { name: "Take theirs" }).click();
  await expect(text).toHaveValue("On the road");
});

test("a comment that was set back during a save is still a change in the next dialog", async ({
  owner,
}) => {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: unique("Trail work") });
  const card = await owner.run("board.create_card", { board, column: "todo", title: "Buy tar" });
  await owner.run("board.add_comment", { card, body: "Which color?", mentions: [] });
  const now = async () => (await owner.ask("board.comments", { card })).comments[0].body;
  const page = await owner.open(`/board/${board}/card/${card}`);
  const dialog = page.getByRole("dialog");
  const words = dialog.getByRole("textbox", { name: "Comment" });
  const press = (name) => dialog.getByRole("button", { name, exact: true }).click();
  const edit = () => view(page).getByRole("button", { name: /^Edit the comment/ }).click();
  const saving = dialog.getByText("Saving…");
  try {
    await edit();
    await words.fill("Which green?");
    // Until then the server hasn't heard of it.
    await stage(owner.context, "slow", { ms: 6_000 });
    await press("Save");
    await words.fill("Which color?");
    await press("Close");
    await edit();
    await expect(words).toHaveValue("Which color?");
    await expect(saving).toBeVisible();
    await press("Close");
    await expect.poll(now, { timeout: 20_000 }).toBe("Which green?");
    await stage(owner.context, "slow");
    await expect(view(page).getByText("Which green?", { exact: true })).toBeVisible();
    await edit();
    await expect(words).toHaveValue("Which color?");
    await expect(saving).toHaveCount(0);
    await press("Save");
    await expect(dialog).toHaveCount(0);
    expect(await now()).toBe("Which color?");

    // A dialog that is open when the answer comes knows that it was one's own change.
    await edit();
    await words.fill("Which red?");
    await stage(owner.context, "slow", { ms: 6_000 });
    await press("Save");
    await press("Close");
    await edit();
    await expect(words).toHaveValue("Which red?");
    await expect(saving).toBeVisible();
    await expect.poll(now, { timeout: 20_000 }).toBe("Which red?");
    await stage(owner.context, "slow");
    await expect(saving).toHaveCount(0);
    await expect(dialog.getByText(/changed somewhere else/)).toHaveCount(0);
    await expect(dialog.getByText(/^You began this change earlier/)).toHaveCount(0);
    await words.fill("Which blue?");
    await press("Discard my changes");
    await expect(words).toHaveValue("Which red?");
  } finally {
    await stage(owner.context, "slow");
    await owner.run("board.delete", { board });
  }
});
