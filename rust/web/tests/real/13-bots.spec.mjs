// Webhooks, bots, and the tokens with which AI clients work on bots.
import { randomBytes } from "node:crypto";
import { SITE, expect, heading, messages, phone, row, slow, stage, test, view } from "./people.mjs";

const part = (page, name) => view(page).getByRole("region", { name, exact: true });
const field = (page, name) => view(page).getByRole("textbox", { name, exact: true });
const press = (page, name) => view(page).getByRole("button", { name, exact: true }).click();
/** Says yes in the dialog that asks once more. */
const sure = (page, name) =>
  page.getByRole("dialog").getByRole("button", { name, exact: true }).click();
const close = (page) => page.getByRole("dialog").getByRole("button", { name: "Close" }).click();
const unique = (name) => `${name}-${Date.now().toString(36)}`;

/** The bot runner, as far as these tests need it. */
const runner = (owner, path, data) => {
  const headers = { authorization: "Bearer fixture-runner-token" };
  const to = `${SITE}/bots/runner/${path}`;
  return data
    ? owner.context.request.post(to, { headers, data })
    : owner.context.request.get(to, { headers });
};

test("a webhook posts until its address is replaced", async ({ owner, newChannel }) => {
  const channel = await newChannel("weather");
  const { name: called } = await owner.ask("access.channel", { channel });
  const name = unique("Station");
  const page = await owner.open("/admin/webhooks");
  await field(page, "Name").fill(name);
  await view(page).getByRole("combobox", { name: "Channel" }).selectOption({ label: called });
  await press(page, "Make the webhook");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading")).toHaveText(`The address of ${name}`);
  const first = await dialog.locator("pre").innerText();
  expect(first.startsWith(`${SITE}/api/webhooks/`)).toBe(true);
  const post = (to, content) => owner.context.request.post(to, { data: { content } });
  expect((await post(first, "Wind from the west")).ok()).toBe(true);
  await close(page);
  // It was there once, and isn't in the page any more.
  await expect(page.getByText(first)).toHaveCount(0);

  await press(page, `New address: ${name}`);
  await sure(page, "Make a new address");
  await expect(dialog.getByRole("heading")).toHaveText(`The address of ${name}`);
  const second = await dialog.locator("pre").innerText();
  expect(second).not.toBe(first);
  expect((await post(first, "Too late")).status()).toBe(404);
  expect((await post(second, "Rain by noon")).ok()).toBe(true);
  await close(page);

  await press(page, `Delete: ${name}`);
  await sure(page, "Delete");
  await expect(view(page).getByText(name, { exact: true })).toHaveCount(0);
  expect((await post(second, "Gone")).status()).toBe(404);
  await page.goto(`/chat/${channel}`);
  await expect(row(page, "Rain by noon")).toBeVisible();
  await expect(messages(page).getByText("Too late")).toHaveCount(0);
});

test("two people who change a webhook don't undo each other", async ({ owner, newChannel }) => {
  const [here, there, third] = [await newChannel("weather"), await newChannel("alarms"), await newChannel("news")];
  const label = async (channel) => (await owner.ask("access.channel", { channel })).name;
  const name = unique("Station");
  const token = `awh_${randomBytes(32).toString("base64url")}`;
  const webhook = await owner.run("webhooks.create", { channel: here, name, token });
  const now = async () => {
    const { items } = await owner.ask("webhooks.list");
    const own = items.find((one) => one.id === webhook);
    return [own.name, own.channel];
  };
  const page = await owner.open("/admin/webhooks");
  await press(page, `Change: ${name}`);
  const dialog = page.getByRole("dialog", { name: "Change the webhook" });
  const called = dialog.getByRole("textbox", { name: "Name", exact: true });
  const save = () => dialog.getByRole("button", { name: "Save", exact: true }).click();
  await called.fill(`${name} on the ridge`);
  // Nothing tells this page of it, so the server has to notice.
  await owner.run("webhooks.update", { webhook, name: `${name} at the lake`, channel: there });
  await save();
  await expect(dialog.getByText("Somebody else has changed this meanwhile.")).toBeVisible();
  await expect(called).toHaveValue(`${name} on the ridge`);
  // Where they moved it is taken over, because nobody chose a channel here.
  await expect(dialog.getByRole("combobox", { name: "Posts in" })).toHaveValue(there);
  expect(await now()).toEqual([`${name} at the lake`, there]);
  await dialog.getByRole("button", { name: "Keep mine" }).click();
  await save();
  await expect(dialog).toHaveCount(0);
  expect(await now()).toEqual([`${name} on the ridge`, there]);

  // The same with the channel.
  await press(page, `Change: ${name} on the ridge`);
  await dialog.getByRole("combobox", { name: "Posts in" }).selectOption({ label: await label(here) });
  await owner.run("webhooks.update", { webhook, channel: third });
  await save();
  await expect(dialog.getByText(/^Somebody else has moved it to news/)).toBeVisible();
  expect((await now())[1]).toBe(third);
  await save();
  await expect(dialog).toHaveCount(0);
  expect((await now())[1]).toBe(here);
  await owner.run("webhooks.delete", { webhook });
});

/** Makes a bot without the client. */
const newBot = (owner, name) =>
  owner.run("bots.create", { name: unique(name), language: "typescript", template: "blank" });
const code = (page) => view(page).getByRole("textbox", { name: "Code of main.ts" });

test("a bot is made, written, looked at and deployed", async ({ owner }) => {
  await runner(owner, "desired");
  const page = await owner.open("/admin/bots");
  const name = unique("Scout");
  // With the keyboard alone.
  await field(page, "Name").focus();
  await page.keyboard.type(name);
  await page.keyboard.press("Enter");
  await expect(view(page).getByText("Switched off", { exact: true })).toBeVisible();
  await expect(view(page).getByText(name, { exact: true })).toBeVisible();
  const bot = new URL(page.url()).pathname.split("/").at(-1);

  const running = part(page, "Running it here");
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText(/^Nothing of this bot is deployed/)).toBeVisible();
  await expect(dialog.getByText("This bot has no rights yet.")).toBeVisible();
  await expect(dialog.getByRole("list", { name: "Changes" })).toContainText("Added: ");
  await dialog.getByRole("button", { name: "Deploy this revision" }).click();
  await expect(running.getByText("Revision 1 is deployed")).toBeVisible();

  // Two files, saved as one revision. It doesn't run by itself.
  await code(page).fill("// quiet\n");
  await field(page, "Path of a file, such as lib/words.ts").fill("../words.ts");
  await press(page, "Add it");
  await expect(view(page).getByText(/^A path is relative/)).toBeVisible();
  await field(page, "Path of a file, such as lib/words.ts").fill("lib/words.ts");
  await press(page, "Add it");
  await view(page).getByRole("textbox", { name: "Code of lib/words.ts" }).fill("export {};\n");
  await press(page, "Save the code");
  await expect(running.getByText("The newest is 2.")).toBeVisible();
  await expect(view(page).getByRole("button", { name: "Save the code" })).toBeDisabled();
  await field(page, "Name of the variable").fill("API_KEY");
  await view(page).getByLabel("Its value", { exact: true }).fill("made-up-value");
  await press(page, "Set the variable");
  await expect(part(page, "Variables").getByText("Not deployed with this value")).toBeVisible();
  await expect(page.getByText("made-up-value")).toHaveCount(0);

  await running.getByRole("button", { name: "Look at it: Revision 3" }).click();
  await expect(dialog.getByText("Compared with revision 1, which runs now.")).toBeVisible();
  await expect(dialog.getByRole("heading", { name: "lib/words.ts, new" })).toBeVisible();
  await expect(dialog.getByRole("heading", { name: "main.ts, changed" })).toBeVisible();
  await expect(dialog.getByText("Variables: API_KEY is new or has another value.")).toBeVisible();
  await expect(dialog.getByText(/^It is switched off/)).toBeVisible();
  await dialog.getByRole("button", { name: "Deploy this revision" }).click();
  await expect(running.getByText("Revision 3 is deployed")).toBeVisible();

  // What the runner says about it.
  await view(page).getByRole("checkbox", { name: "Switched on" }).click();
  const enabled = async () => (await owner.ask("bots.list")).find((one) => one.id === bot).enabled;
  await expect.poll(enabled).toBe(true);
  await runner(owner, "report", { botId: bot, status: "crashed", message: "Out of paper" });
  await expect(running.getByText("Crashed. Out of paper")).toBeVisible();
  await press(page, "Show what it wrote");
  await expect(view(page).getByText("It hasn't written anything yet.")).toBeVisible();
  const lines = [{ stream: "stderr", text: "no more paper", at: Date.now() }];
  await runner(owner, "logs", { botId: bot, lines });
  // Nothing announces a line. The page asks again by itself.
  await expect(view(page).getByRole("group", { name: "What it wrote" })).toContainText(
    "error: no more paper",
  );

  await press(page, "Delete this bot");
  await sure(page, "Delete");
  await expect(heading(page)).toHaveText("Bots");
  await expect(view(page).getByRole("link", { name })).toHaveCount(0);
});

test("what is typed on the page of a bot stays when others change it", async ({ owner }) => {
  const bot = await newBot(owner, "Shared");
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  const [about, variables] = [part(page, "What it is"), part(page, "Variables")];
  const value = variables.getByLabel("Its value", { exact: true });
  const typed = [
    [code(page), "// half a thought\n"],
    [about.getByRole("textbox", { name: "Name", exact: true }), "Half a name"],
    [about.getByRole("textbox", { name: "Description", exact: true }), "Half a description"],
    [variables.getByRole("textbox", { name: "Name of the variable" }), "HALF"],
    [value, "half a value"],
    [field(page, "Path of a file, such as lib/words.ts"), "lib/half"],
  ];
  for (const [own, text] of typed) await own.fill(text);

  // All that somebody else can change, and each time the page hears of it and asks again.
  const files = view(page).getByRole("list", { name: "Files" });
  await owner.run("bots.save_files", { bot, files: [{ path: "other.ts", content: "export {};\n" }] });
  await expect(files).toContainText("other.ts");
  await owner.run("bots.set_env", { bot, set: [{ name: "OTHER", value: "made-up" }] });
  await expect(variables.getByText("OTHER", { exact: true })).toBeVisible();
  await owner.run("bots.switch", { bot, enabled: true });
  await expect(view(page).getByRole("checkbox", { name: "Switched on" })).toBeChecked();
  await owner.run("bots.set_grants", { bot, grants: String(1 << 21), channels: null });
  const reads = part(page, "What it may do").getByRole("checkbox", { name: "Read messages" });
  await expect(reads).toBeChecked();
  await owner.run("bots.update", { bot, name: unique("Renamed") });
  await expect(about.getByText("Somebody else has changed this meanwhile.")).toBeVisible();

  for (const [own, text] of typed) await expect(own).toHaveValue(text);
  // One can go on typing where one was.
  await expect(typed.at(-1)[0]).toBeFocused();
  await owner.run("bots.delete", { bot });
});

test("a late answer closes nothing twice, and takes no new words away", async ({ owner }) => {
  await runner(owner, "desired");
  const bot = await newBot(owner, "Late answer");
  const { held, hold, release } = await slow(owner);
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  const running = part(page, "Running it here");
  const dialog = page.getByRole("dialog");
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  hold();
  await dialog.getByRole("button", { name: "Deploy this revision" }).click();
  // The page has heard of it, and the dialog doesn't stand in front of it any longer.
  await expect(running.getByText("Revision 1 is deployed")).toBeVisible();
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => held.length).toBe(1);
  // Whoever looks at it again meanwhile isn't interrupted by the answer.
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  await expect(dialog.getByText("You deployed it.")).toBeVisible();
  // The page asks once more after each answer, so then it has dealt with it.
  const after = page.waitForRequest((one) => one.url().endsWith("/v2/query/bots.list"));
  release();
  await after;
  await expect(dialog.getByText("You deployed it.")).toBeVisible();
  await close(page);

  const name = field(page, "Name of the variable");
  const value = view(page).getByLabel("Its value", { exact: true });
  await name.fill("FIRST_KEY");
  await value.fill("made-up");
  hold();
  await press(page, "Set the variable");
  await expect(part(page, "Variables").getByText("FIRST_KEY", { exact: true })).toBeVisible();
  await expect.poll(() => held.length).toBe(1);
  // The next one is begun before the answer to the first one is here.
  await name.fill("SECOND_KEY");
  release();
  await expect(value).toHaveValue("");
  await expect(name).toHaveValue("SECOND_KEY");
  await owner.run("bots.delete", { bot });
});

test("somebody else takes over what runs, after reading it", async ({ owner, member }) => {
  await runner(owner, "desired");
  const bot = await newBot(owner, "Handed over");
  await owner.run("bots.deploy", { bot, revision: 1 });
  const theo = await member("Theo Park");
  const permissions = String(2n ** 40n);
  const role = await owner.run("access.create_role", { name: unique("keeper"), permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  const page = await theo.open(`/admin/bots/${bot}`);
  const running = part(page, "Running it here");
  const dialog = page.getByRole("dialog");
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  await expect(dialog.getByText("It is deployed now. This is all of its code.")).toBeVisible();
  await expect(dialog.getByRole("heading", { name: "main.ts, new" })).toBeVisible();
  await expect(dialog.getByText(/^Mira Solen deployed it/)).toBeVisible();
  await dialog.getByRole("button", { name: "Take it over" }).click();
  await expect(dialog).toHaveCount(0);
  const now = async () => {
    const { deployed, deployedBy } = (await owner.ask("bots.list")).find((one) => one.id === bot);
    return { deployed, deployedBy };
  };
  await expect.poll(now).toEqual({ deployed: 1, deployedBy: theo.user });
  await expect(running.getByText(/^By Theo Park/)).toBeVisible();
  // It is theirs, so there is nothing left to take over.
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  await expect(dialog.getByText("You deployed it.")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Take it over" })).toHaveCount(0);
  await owner.run("bots.delete", { bot });
});

test("a webhook that somebody goes on changing stays open", async ({ owner, newChannel }) => {
  const channel = await newChannel("gauge");
  const name = unique("Gauge");
  const token = `awh_${randomBytes(32).toString("base64url")}`;
  const webhook = await owner.run("webhooks.create", { channel, name, token });
  const { held, hold, release } = await slow(owner);
  const page = await owner.open("/admin/webhooks");
  await press(page, `Change: ${name}`);
  const dialog = page.getByRole("dialog", { name: "Change the webhook" });
  const called = dialog.getByRole("textbox", { name: "Name", exact: true });
  const save = () => dialog.getByRole("button", { name: "Save", exact: true }).click();
  await called.fill(`${name} one`);
  hold();
  await save();
  await expect.poll(() => held.length).toBe(1);
  await called.fill(`${name} two`);
  release();
  await expect(page.locator("body > .quiet")).toContainText("Saved. What you have changed since");
  await expect(called).toHaveValue(`${name} two`);
  await save();
  await expect(dialog).toHaveCount(0);
  await expect(view(page).getByText(`${name} two`, { exact: true })).toBeVisible();
  await owner.run("webhooks.delete", { webhook });
});

test("a bot that stands still since the move says so and what to do", async ({ owner }) => {
  const bot = await newBot(owner, "Tide");
  await owner.run("bots.switch", { bot, enabled: true });
  // Only the import from 1.x makes such a bot, so this one answer is changed on its way.
  let isOver = false;
  await owner.context.route(/\/v2\/query\/bots\.list$/, async (route) => {
    try {
      const response = await route.fetch();
      const all = await response.json();
      for (const one of all) one.standsStill = one.id === bot;
      await route.fulfill({ response, json: all });
    } catch (error) {
      // The page has gone and wants no answer any more.
      if (!isOver) throw error;
    }
  });
  const words = /^This bot has stood still since the move from 1\.x\. Deploy it here,/;
  const page = await owner.open("/admin/bots");
  // The text of the whole item begins with the bot's name.
  const row = view(page).getByRole("listitem").filter({ has: page.getByText(words) });
  await expect(row).toHaveCount(1);
  await expect(row.getByRole("link")).toHaveAttribute("href", `/admin/bots/${bot}`);
  await row.getByRole("link").click();
  await expect(part(page, "Running it here").getByText(words)).toBeVisible();
  // The page can still be asking, and asks again whenever it hears of a change. So it goes first,
  // and the function above stays until the end.
  isOver = true;
  await page.close();
  await owner.run("bots.delete", { bot });
});

test("letters that hide what code does are shown to whoever lets it run", async ({ owner }) => {
  await runner(owner, "desired");
  const bot = await newBot(owner, "Hidden");
  const content = "// an owner \u202e} \u2066if (owner)\u2069 {\nlet na\u200bme = 1;\n";
  await owner.run("bots.save_files", { bot, files: [{ path: "main.ts", content }] });
  const page = await owner.open(`/admin/bots/${bot}`);
  const running = part(page, "Running it here");
  const dialog = page.getByRole("dialog");
  await running.getByRole("button", { name: "Look at it: Revision 2" }).click();
  await expect(dialog.getByRole("alert").filter({ hasText: "letters in here that nobody sees" })).toBeVisible();
  const code = dialog.getByRole("list", { name: "Changes" });
  await expect(code).toContainText("// an owner [U+202E]} [U+2066]if (owner)[U+2069] {");
  await expect(code).toContainText("let na[U+200B]me = 1;");
  await close(page);
  // Nothing is said about code that has none.
  await running.getByRole("button", { name: "Look at it: Revision 1" }).click();
  await expect(code).toBeVisible();
  await expect(dialog.getByText("letters in here that nobody sees")).toHaveCount(0);
  await owner.run("bots.delete", { bot });
});

test("two people write the same file", async ({ owner }) => {
  const bot = await newBot(owner, "Pair");
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  await code(page).fill("// mine\n");
  const theirs = [{ path: "main.ts", content: "// theirs\n" }];
  await owner.run("bots.save_files", { bot, files: theirs });
  const words = view(page).getByText("Somebody else has changed this file meanwhile.");
  await expect(words).toBeVisible();
  await expect(code(page)).toHaveValue("// mine\n");
  await press(page, "Save the code");
  await expect(view(page).getByText(/Choose first which text to keep/)).toBeVisible();
  await press(page, "Keep mine");
  await expect(words).toHaveCount(0);
  await press(page, "Save the code");
  const newest = async () => (await owner.ask("bots.source", { bot })).files[0].content;
  await expect.poll(newest).toBe("// mine\n");
  // Whoever hasn't typed sees the other one's text at once.
  await expect(view(page).getByRole("button", { name: "Save the code" })).toBeDisabled();
  await owner.run("bots.save_files", { bot, files: theirs });
  await expect(code(page)).toHaveValue("// theirs\n");
  await owner.run("bots.delete", { bot });
  await expect(view(page).getByText("This bot isn't here any more.")).toBeVisible();
});

test("two people save the same file at once", async ({ owner }) => {
  const bot = await newBot(owner, "Race");
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  // This page hears of the other text only after it has sent its own.
  let holds = true;
  const held = [];
  await page.route(/\/v2\/query\/bots\.source$/, async (route) => {
    if (holds) await new Promise((go) => held.push(go));
    await route.continue();
  });
  const theirs = [{ path: "main.ts", content: "// theirs\n" }];
  await owner.run("bots.save_files", { bot, files: theirs });
  await code(page).fill("// mine\n");
  await press(page, "Save the code");
  await expect(page.getByText(/^main\.ts was changed after you began/).first()).toBeVisible();
  const newest = async () => (await owner.ask("bots.source", { bot })).files[0].content;
  expect(await newest()).toBe("// theirs\n");
  holds = false;
  for (const go of held.splice(0)) go();
  const words = view(page).getByText("Somebody else has changed this file meanwhile.");
  await expect(words).toBeVisible();
  await expect(code(page)).toHaveValue("// mine\n");
  await press(page, "Keep mine");
  await press(page, "Save the code");
  await expect.poll(newest).toBe("// mine\n");
  await page.unrouteAll({ behavior: "wait" });
  await owner.run("bots.delete", { bot });
});

test("a text that is taken back while it is saved can be saved too", async ({ owner }) => {
  const bot = await newBot(owner, "Undone");
  const { held, hold, release } = await slow(owner);
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  const before = await code(page).inputValue();
  const about = part(page, "What it is").getByRole("textbox", { name: "Description", exact: true });
  await code(page).fill("// another\n");
  hold();
  await press(page, "Save the code");
  await expect.poll(() => held.length).toBe(1);
  await code(page).fill(before);
  release();
  const save = view(page).getByRole("button", { name: "Save the code" });
  await expect(save).toBeEnabled();
  await expect(code(page)).toHaveValue(before);
  await save.click();
  const newest = async () => (await owner.ask("bots.source", { bot })).files[0].content;
  await expect.poll(newest).toBe(before);
  await expect(save).toBeDisabled();

  // The same for one line, whose new text comes back before the answer.
  await about.fill("Another");
  const heard = page.waitForResponse((one) => one.url().endsWith("/v2/query/bots.list"));
  hold();
  await about.press("Enter");
  await expect.poll(() => held.length).toBe(1);
  await about.fill("");
  await heard;
  release();
  await expect(about).toHaveValue("");
  await about.press("Enter");
  const described = async () =>
    (await owner.ask("bots.list")).find((one) => one.id === bot).description ?? "";
  await expect.poll(described).toBe("");
  await owner.run("bots.delete", { bot });
});

test("large files are saved together", async ({ owner }) => {
  const bot = await newBot(owner, "Heavy");
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  // As large as one may be, which is more than an ordinary command can carry.
  const sizes = [256 * 1024, 150 * 1024];
  await code(page).fill("a".repeat(sizes[0]));
  await field(page, "Path of a file, such as lib/words.ts").fill("more.ts");
  await press(page, "Add it");
  await field(page, "Code of more.ts").fill("b".repeat(sizes[1]));
  await press(page, "Save the code");
  const lengths = async () => {
    const { files } = await owner.ask("bots.source", { bot });
    return files.map((file) => file.content.length);
  };
  await expect.poll(lengths).toEqual(sizes);
  await owner.run("bots.delete", { bot });
});

test("what is typed stays while there is no connection", async ({ owner }) => {
  const bot = await newBot(owner, "Offline");
  const page = await owner.open(`/admin/bots/${bot}`);
  await expect(code(page)).toHaveValue(/new Bot/);
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(view(page).getByText(/^You're offline. This is from /).first()).toBeVisible();
  await code(page).fill("// kept\n");
  await press(page, "Save the code");
  await stage(owner.context, "outage", { on: false });
  const newest = async () => (await owner.ask("bots.source", { bot })).files[0].content;
  await expect.poll(newest, { timeout: 30_000 }).toBe("// kept\n");
  await expect(code(page)).toHaveValue("// kept\n");
  await owner.run("bots.delete", { bot });
});

test("rights of a bot are given by whoever has them", async ({ owner, member, newChannel }) => {
  const channel = await newChannel("lab");
  const { name: called } = await owner.ask("access.channel", { channel });
  const bot = await newBot(owner, "Keeper");
  const page = await owner.open(`/admin/bots/${bot}`);
  const rights = part(page, "What it may do");
  await expect(rights.getByRole("checkbox", { name: "Manage bots" })).toHaveCount(0);
  await rights.getByRole("checkbox", { name: "Send messages" }).click();
  // Somebody else gives another right meanwhile. Both count.
  const reads = String(1 << 21);
  await owner.run("bots.set_grants", { bot, grants: reads, channels: null });
  await expect(rights.getByRole("checkbox", { name: "Read messages" })).toBeChecked();
  await rights.getByRole("checkbox", { name: /^In every channel/ }).click();
  await rights.getByRole("checkbox", { name: called, exact: true }).click();
  await press(page, "Save the rights");
  const now = async () => {
    const { grants, channels } = await owner.ask("bots.grants", { bot });
    return { grants, channels };
  };
  await expect.poll(now).toEqual({ grants: String((1 << 21) | (1 << 12)), channels: [channel] });

  // Someone who manages bots, but can't kick anyone. The bot can.
  const kicks = String(1 << 7);
  await owner.run("bots.set_grants", { bot, grants: kicks, channels: null });
  const theo = await member("Theo Park");
  const permissions = String(2n ** 40n);
  const role = await owner.run("access.create_role", { name: "botanist", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  const theirs = await theo.open(`/admin/bots/${bot}`);
  await expect(view(theirs).getByText("This bot has rights that you don’t have.")).toBeVisible();
  await expect(view(theirs).getByRole("button", { name: "Save the code" })).toHaveCount(0);
  const kick = part(theirs, "What it may do").getByRole("checkbox", { name: "Remove people" });
  await expect(kick).toBeDisabled();
  // And in the middle of it, the right to manage bots is gone.
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(theirs.getByText("Your roles don't allow this.")).toBeVisible();
  await expect(code(theirs)).toHaveCount(0);
  await owner.run("bots.delete", { bot });
});

test("an AI client gets a token that works until it is revoked", async ({ owner }) => {
  const name = unique("Laptop");
  const page = await owner.open("/admin/bot-tokens");
  await field(page, "Name").fill(name);
  await press(page, "Make the token");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("heading")).toHaveText("The token for your AI client");
  const [command, settings, token] = await dialog.locator("pre").allInnerTexts();
  expect(command).toContain(`claude mcp add --transport http aulora ${SITE}/api/mcp`);
  expect(JSON.parse(settings).mcpServers.aulora.url).toBe(`${SITE}/api/mcp`);
  await close(page);
  await expect(page.getByText(token)).toHaveCount(0);
  const call = async () => {
    const answer = await owner.context.request.post(`${SITE}/api/mcp`, {
      headers: { authorization: `Bearer ${token}`, accept: "application/json, text/event-stream" },
      data: { jsonrpc: "2.0", id: 1, method: "tools/list", params: {} },
    });
    return answer.status();
  };
  expect(await call()).toBe(200);
  await expect(view(page).getByText(/^Looks at every bot · ends in /).first()).toBeVisible();
  await press(page, `Revoke: ${name}`);
  await sure(page, "Revoke");
  await expect(view(page).getByText(name, { exact: true })).toHaveCount(0);
  expect(await call()).toBe(401);
});

// Otherwise the service worker has every part.
test.describe("without a service worker", () => {
  test.use({ serviceWorkers: "block" });

  test("a bot's page comes only when a bot is opened", async ({ owner }) => {
    const bot = await newBot(owner, "Late");
    const { name } = (await owner.ask("bots.list")).find((one) => one.id === bot);
    await stage(owner.context, "lose", { file: "part-bot." });
    const page = await owner.open("/admin/bots");
    await view(page).getByRole("link", { name, exact: true }).click();
    await expect(page.getByText(/^This part of Aulora couldn't be loaded/)).toBeVisible();
    await stage(owner.context, "lose");
    await view(page).getByRole("button", { name: "Try again" }).click();
    await expect(code(page)).toHaveValue(/new Bot/);
    await owner.run("bots.delete", { bot });
  });
});

test.describe("with only its own part", () => {
  test.use({ serviceWorkers: "block" });

  test("a bot opened by its link needs nothing else of the administration", async ({ owner }) => {
    const bot = await newBot(owner, "Direct");
    await stage(owner.context, "lose", { file: "part-admin." });
    const page = await owner.open(`/admin/bots/${bot}`);
    await expect(code(page)).toHaveValue(/new Bot/);
    // The list of the pages is what was lost.
    await view(page).getByRole("link", { name: "Administration" }).click();
    await expect(page.getByText(/^This part of Aulora couldn't be loaded/)).toBeVisible();
    await stage(owner.context, "lose");
    await owner.run("bots.delete", { bot });
  });
});

test("a phone shows the code without scrolling the page sideways", async ({ owner }) => {
  test.skip(!phone(), "about small screens");
  const bot = await newBot(owner, "Narrow");
  const page = await owner.open(`/admin/bots/${bot}`);
  await code(page).fill(`// ${"wide ".repeat(100)}\n`);
  const wider = () => {
    const { scrollWidth, clientWidth } = document.documentElement;
    return scrollWidth - clientWidth;
  };
  expect(await page.evaluate(wider)).toBeLessThanOrEqual(0);
  await owner.run("bots.delete", { bot });
});
