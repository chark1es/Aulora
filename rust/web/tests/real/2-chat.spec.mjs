// Channels and conversations, with the real server and two people.
import { randomBytes, randomUUID } from "node:crypto";
import {
  SITE,
  choose,
  composer,
  expect,
  heading,
  measure,
  menu,
  messages,
  phone,
  row,
  stage,
  test,
  titled,
  view,
  write,
} from "./people.mjs";

const refusal = (stream, code) => ({
  type: "closed",
  stream,
  error: { code, message: "The server couldn't finish that. Try again." },
});

test("two people talk, and the client says nothing to the console", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("field-guide");
  const errors = [];
  owner.context.on("console", (line) => line.type() === "error" && errors.push(line.text()));
  owner.context.on("weberror", (error) => errors.push(String(error.error())));
  const [mine, theirs] = [await owner.open(`/chat/${id}`), await theo.open(`/chat/${id}`)];
  await expect(heading(mine)).toHaveText(/^field-guide/);
  await expect(mine).toHaveTitle(titled("field-guide.*"));
  await write(theirs, "The trail is **open** again");
  await expect(row(mine, "The trail is open again")).toHaveCount(1);
  await expect(row(mine, "The trail").locator("strong")).toHaveText("open");
  await expect(row(mine, "The trail").getByRole("link", { name: "Theo Park" })).toBeVisible();
  // Spoken, because it arrived while someone was reading.
  await expect(mine.getByText("Theo Park: The trail is **open** again")).toHaveCount(1);
  await write(mine, "On my way");
  await expect(row(theirs, "On my way")).toHaveCount(1);
  await expect(row(mine, "On my way")).toHaveCount(1);
  await expect(composer(mine)).toHaveValue("");
  await expect(view(mine).getByRole("list", { name: "Not sent yet" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("a message is edited, reacted to, quoted, pinned and deleted", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("changes");
  const [mine, theirs] = [await owner.open(`/chat/${id}`), await theo.open(`/chat/${id}`)];
  await write(mine, "Meet at eigth");
  await choose(mine, "Meet at eigth", "Edit");
  await mine.getByRole("textbox", { name: "Text" }).fill("Meet at eight");
  await mine.getByRole("button", { name: "Save" }).click();
  await expect(row(theirs, "Meet at eight")).toContainText("(edited)");

  await choose(theirs, "Meet at eight", "thumbs up");
  const chip = row(mine, "Meet at eight").getByRole("button", { name: /^👍/ });
  await expect(chip).toHaveAttribute("aria-pressed", "false");
  await expect(chip).toContainText("1");
  await chip.focus();
  await mine.keyboard.press("Enter");
  await expect(chip).toHaveAttribute("aria-pressed", "true");
  await expect(chip).toContainText("2");
  // The same button, not a new one in its place.
  await expect(chip).toBeFocused();
  await choose(mine, "Meet at eight", "Who reacted");
  const reacted = mine.getByRole("dialog", { name: "Who reacted" }).getByRole("list", { name: "👍 2" });
  await expect(reacted.getByRole("listitem")).toHaveText(["Theo Park", "Mira Solen"]);
  await mine.keyboard.press("Escape");
  await expect(reacted).toHaveCount(0);
  await chip.click();
  await expect(chip).toContainText("1");

  await choose(theirs, "Meet at eight", "Reply");
  await expect(view(theirs).getByText(/^Replying to/)).toBeVisible();
  // One can type at once, without going to the field.
  await expect(composer(theirs)).toBeFocused();
  await theirs.keyboard.type("I'll bring tea");
  await theirs.keyboard.press("Enter");
  const reply = row(mine, "I'll bring tea");
  await expect(reply.getByRole("link", { name: /Meet at eight/ })).toBeVisible();

  // Someone else's message offers no change of it.
  await row(theirs, "Meet at eight").first().getByRole("button", { name: /^Actions for/ }).click();
  const dialog = theirs.getByRole("dialog");
  await expect(dialog.getByRole("button", { name: "Copy text" })).toBeVisible();
  for (const name of ["Edit", "Delete", "Pin"]) {
    await expect(dialog.getByRole("button", { name, exact: true })).toHaveCount(0);
  }
  await theirs.keyboard.press("Escape");

  // The first, because the reply quotes these words too.
  await row(mine, "Meet at eight").first().getByRole("button", { name: /^Actions for/ }).click();
  await mine.getByRole("dialog").getByRole("button", { name: "Pin", exact: true }).click();
  await expect(messages(theirs).getByText("pinned a message")).toBeVisible();
  await menu(theirs, "Pinned messages");
  await expect(theirs.getByRole("dialog")).toContainText("Meet at eight");
  await expect(theirs.getByRole("dialog")).not.toContainText("I'll bring tea");
  await theirs.getByRole("dialog").getByRole("button", { name: "Close" }).click();

  await row(mine, "Meet at eight").first().getByRole("button", { name: /^Actions for/ }).click();
  await mine.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await mine.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  // Its words are gone, also from the quote.
  await expect(messages(theirs).getByText("Meet at eight")).toHaveCount(0);
  await expect(row(theirs, "I'll bring tea")).toContainText("Message deleted");
});

test("one's own messages stand on the right for whoever wants that", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("sides");
  await theo.say(id, "From Theo");
  await owner.say(id, "From me");
  const page = await owner.open("/settings/appearance");
  const side = (name) => view(page).getByRole("radio", { name });
  await expect(side("On the left, like all others")).toBeChecked();
  await page.evaluate(() => localStorage.setItem("aulora.ownSide", "right"));
  await page.goto(`/chat/${id}`);
  /** How far the words of a message are from the left and from the right edge of the list. */
  const gaps = async (text) => {
    const [list, words] = [
      await view(page).getByRole("list", { name: "Messages" }).boundingBox(),
      await row(page, text).getByText(text, { exact: true }).boundingBox(),
    ];
    return [words.x - list.x, list.x + list.width - words.x - words.width];
  };
  await expect(row(page, "From me")).toBeVisible();
  let [left, right] = await gaps("From me");
  expect(left).toBeGreaterThan(right);
  [left, right] = await gaps("From Theo");
  expect(right).toBeGreaterThan(left);
  // The button for its actions stays beside it and can be used.
  await choose(page, "From me", "Reply");
  await expect(view(page).getByText(/^Replying to/)).toBeVisible();
  await page.goto("/settings/appearance");
  await expect(side("On the right")).toBeChecked();
  await side("On the left, like all others").check();
  await page.goto(`/chat/${id}`);
  await expect(row(page, "From me")).toBeVisible();
  [left, right] = await gaps("From me");
  expect(right).toBeGreaterThan(left);
});

test("a thread has its own place, and can answer in the channel too", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("threads");
  const { id: root } = await owner.say(id, "Which map do we print?");
  const page = await theo.open(`/chat/${id}`);
  await choose(page, "Which map", "Open thread");
  await expect(page).toHaveURL(new RegExp(`/chat/${id}/thread/${root}$`));
  const panel = view(page).getByRole("region", { name: "Thread" });
  const reply = panel.getByRole("textbox", { name: /^Reply in the thread/ });
  await reply.fill("The one with contour lines");
  await panel.getByRole("checkbox", { name: "Also send to the channel" }).check();
  await reply.press("Enter");
  await expect(panel.getByRole("list", { name: "Replies" })).toContainText("contour lines");
  await panel.getByRole("button", { name: "Close thread" }).click();
  await expect(row(page, "Which map").getByRole("link", { name: /^1 reply/ })).toBeVisible();
  await expect(row(page, "contour lines")).toHaveCount(1);

  // A link into the thread leads there from outside, and the owner is in it.
  const mine = await owner.open(`/chat/${id}/thread/${root}`);
  await expect(view(mine).getByRole("region", { name: "Thread" })).toContainText("contour lines");
  // Its writer follows it, so it is in their list.
  await page.goto("/chat");
  await expect(view(page).getByRole("region", { name: "Your threads" })).toContainText("Which map");
});

test("a thread and the people have room at every width", async ({ owner, newChannel }) => {
  test.skip(phone(), "It is about windows between a phone and a desktop.");
  const id = await newChannel("narrow");
  const { id: root } = await owner.say(id, "Which way round?");
  const page = await owner.open(`/chat/${id}/thread/${root}`);
  const reply = view(page).getByRole("textbox", { name: /^Reply in the thread/ });
  await expect(reply).toBeVisible();
  const height = page.viewportSize().height;
  /** Whoever is on screen is wide enough to write in, and the other one is away. */
  const fits = async (field, other, width) => {
    await expect(field).toBeVisible();
    const box = await field.boundingBox();
    expect(box.width, `${width}`).toBeGreaterThan(150);
    expect(box.x + box.width, `${width}`).toBeLessThanOrEqual(width);
    if (await other.isVisible()) {
      expect((await other.boundingBox()).width, `${width}`).toBeGreaterThan(150);
    }
  };
  for (const width of [720, 800, 900, 980, 1100]) {
    await page.setViewportSize({ width, height });
    await fits(reply, composer(page), width);
  }
  await view(page).getByRole("button", { name: "Close thread" }).click();
  await view(page).getByRole("button", { name: "Who is here" }).click();
  const people = view(page).getByRole("complementary", { name: "Who is here" });
  for (const width of [720, 980]) {
    await page.setViewportSize({ width, height });
    await fits(people, composer(page), width);
  }
});

test("a name can be chosen by keyboard, and calls that person", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("mentions");
  const theirs = await theo.open("/people");
  const mine = await owner.open(`/chat/${id}`);
  await composer(mine).click();
  await composer(mine).pressSequentially("Look, @the");
  const names = view(mine).getByRole("listbox", { name: "Suggestions" });
  await expect(names.getByRole("option", { name: /Theo Park/ }).first()).toBeVisible();
  await expect(composer(mine)).toHaveAttribute("aria-activedescendant", /.+/);
  await composer(mine).press("Enter");
  await expect(composer(mine)).toHaveValue("Look, @Theo Park ");
  await composer(mine).pressSequentially("the lake");
  await composer(mine).press("Enter");
  await expect(row(mine, "Look,").locator(".name")).toHaveText("@Theo Park");
  const rail = theirs.getByRole("navigation", { name: "Aulora" });
  await expect(rail.getByRole("link", { name: "Chat, 1 for you" })).toBeVisible();
  await theirs.goto(`/chat/${id}`);
  await expect(row(theirs, "Look,")).toBeVisible();
  // Reading it takes the number away. Channels of other tests can be unread.
  await expect(rail.getByRole("link", { name: /^Chat(, new activity)?$/ })).toBeVisible();
});

test("somebody who is let in later can be named too", async ({ owner, member, newChannel }) => {
  const [theo, thea] = [await member("Theo Park"), await member("Thea Holm")];
  const id = await newChannel("let-in", [theo]);
  const page = await owner.open(`/chat/${id}`);
  const path = "/v2/query/access.readers";
  let count = 0;
  page.on("request", (request) => (count += request.url().endsWith(path) ? 1 : 0));
  const names = view(page).getByRole("listbox", { name: "Suggestions" });
  const option = (name) => names.getByRole("option", { name });
  await composer(page).click();
  await composer(page).pressSequentially("Ask @the");
  await expect(option(/Theo Park/)).toHaveAttribute("aria-selected", "true");
  await expect(names.getByRole("option")).toHaveCount(1);
  expect(count).toBe(1);

  // Nobody tells this page of it.
  await owner.run("access.add_channel_member", { channel: id, user: thea.user });
  await page.evaluate(() => {
    const now = Date.now.bind(Date);
    Date.now = () => now() + 20_000;
  });
  await stage(owner.context, "hold", { path });
  await composer(page).fill("");
  await composer(page).pressSequentially("Ask @the");
  // Whoever was known can be chosen until the answer is here.
  await expect(option(/Theo Park/)).toHaveAttribute("aria-selected", "true");
  await stage(owner.context, "hold");
  await expect(option(/Thea Holm/)).toBeVisible();
  // She stands above him, and the choice stays where it was.
  await expect(names.getByRole("option").first()).toContainText("Thea Holm");
  await expect(option(/Theo Park/)).toHaveAttribute("aria-selected", "true");
  await composer(page).press("ArrowUp");
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("Ask @Thea Holm ");
  await composer(page).pressSequentially("or @theo");
  await composer(page).press("Escape");
  expect(count).toBe(2);
  await write(page, "Ask @Thea Holm first");
  await expect(row(page, "Ask").locator(".name")).toHaveText("@Thea Holm");
  const { messages: held } = await owner.ask("chat.history", { channel: id, from: { type: "newest" } });
  expect(held.map((message) => message.mentions.users)).toEqual([[thea.user]]);
});

test("an emoji is found by its code, by its name and by keys", async ({ owner, newChannel }) => {
  const id = await newChannel("emojis");
  const page = await owner.open(`/chat/${id}`);
  const field = composer(page);
  const names = view(page).getByRole("listbox", { name: "Suggestions" });
  await field.pressSequentially("Well :tad");
  // The list is loaded with the first code.
  await expect(names.getByRole("option", { name: /:tada:/ })).toHaveAttribute("aria-selected", "true");
  await field.press("Enter");
  await expect(field).toHaveValue("Well 🎉");
  await field.pressSequentially(" :smile");
  await expect(names).toBeVisible();
  await field.press("Escape");
  await expect(names).toHaveCount(0);
  await field.press(":");
  await expect(field).toHaveValue("Well 🎉 😄");
  await expect(names).toHaveCount(0);
  // A face stays what it is, and so does code.
  await field.pressSequentially(" `:x:` :-P");
  await expect(names).toHaveCount(0);
  await field.press("Enter");
  await expect(row(page, "Well 🎉 😄 :x: :-P")).toBeVisible();

  const picker = page.getByRole("dialog", { name: "Choose an emoji" });
  const search = picker.getByRole("combobox", { name: "Search emojis" });
  const marked = picker.getByRole("gridcell", { selected: true });
  const open = view(page).getByRole("button", { name: "Add an emoji" });
  await field.fill("Up ! now");
  await field.evaluate((area) => area.setSelectionRange(3, 4));
  await open.click();
  await search.fill("rocket");
  await expect(marked).toHaveAccessibleName("rocket");
  await expect(picker.getByRole("status")).toHaveText(/ found$/);
  await search.press("Enter");
  await expect(picker).toHaveCount(0);
  // It takes the place of what was selected, and one goes on writing behind it.
  await expect(field).toHaveValue("Up 🚀 now");
  await expect(field).toBeFocused();
  await page.keyboard.type("!");
  await expect(field).toHaveValue("Up 🚀! now");
  // Without a choice, one goes on writing in the same place too.
  await open.click();
  await expect(picker).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(picker).toHaveCount(0);
  await expect(field).toBeFocused();
  const caret = () => field.evaluate((area) => [area.selectionStart, area.selectionEnd]);
  await expect.poll(caret).toEqual(["Up 🚀!".length, "Up 🚀!".length]);

  await open.click();
  await search.press("ArrowDown");
  // The last one that was used comes first.
  await expect(marked).toHaveAccessibleName("rocket");
  await search.press("ArrowRight");
  await expect(marked).toHaveAccessibleName("grinning face with smiling eyes");
  await search.press("Control+End");
  await expect(marked).toBeInViewport();
  await search.press("Control+Home");
  await expect(marked).toHaveAccessibleName("rocket");
  await picker.getByRole("button", { name: "Flags" }).click();
  await expect(picker.getByRole("gridcell", { name: "chequered flag" })).toBeInViewport();
  await picker.getByRole("button", { name: "dark skin tone", exact: true }).click();
  await search.fill("thumbs up");
  await picker.getByRole("gridcell", { name: "thumbs up, dark skin tone" }).click();
  await expect(field).toHaveValue("Up 🚀!👍🏿 now");
  // Two people can have a tone each.
  await open.click();
  await search.fill("women holding hands");
  await expect(marked).toHaveAccessibleName(/^women holding hands/);
  await search.press("Shift+F10");
  const both = picker.getByRole("group", { name: "With these skin tones" });
  await expect(both.getByRole("button").first()).toBeFocused();
  await both.getByRole("button", { name: "All emojis" }).click();
  await expect(both).toHaveCount(0);
  await expect(search).toBeFocused();
  await picker.getByRole("gridcell", { name: /^women holding hands/ }).click({ button: "right" });
  await both.getByRole("button", { name: "women holding hands, light and dark skin tones" }).click();
  await expect(field).toHaveValue("Up 🚀!👍🏿👩🏻‍🤝‍👩🏿 now");
  await field.press("Enter");

  await row(page, "Up 🚀!").getByRole("button", { name: /^Actions for/ }).click();
  const dialog = page.getByRole("dialog", { name: "Message" });
  await expect(dialog.getByRole("button", { name: "thumbs up, dark skin tone" })).toBeVisible();
  await dialog.getByRole("button", { name: "Another emoji" }).click();
  await search.fill("eyes");
  await expect(marked).toHaveAccessibleName("eyes");
  await search.press("Enter");
  const chip = row(page, "Up 🚀!").getByRole("button", { name: /^👀/ });
  await expect(chip).toHaveAttribute("aria-pressed", "true");
});

test("buttons write a mention, a channel and a block of code", async ({
  owner,
  member,
  newChannel,
}) => {
  await member("Theo Park");
  const id = await newChannel("buttons");
  const page = await owner.open(`/chat/${id}`);
  const field = composer(page);
  const button = (name) => view(page).getByRole("button", { name });
  const names = view(page).getByRole("listbox", { name: "Suggestions" });
  await field.fill("Ask");
  await button("Mention someone").click();
  await expect(field).toHaveValue("Ask @");
  await expect(names).toBeVisible();
  await field.pressSequentially("theo p");
  await names.getByRole("option", { name: /Theo Park/ }).first().click();
  await expect(field).toHaveValue("Ask @Theo Park ");
  await button("Mention a channel").click();
  await expect(field).toHaveValue("Ask @Theo Park #");
  await expect(names).toBeVisible();
  await field.fill("let tea = 2;");
  await field.press("ControlOrMeta+a");
  await button("Code block").click();
  await expect(field).toHaveValue("```\nlet tea = 2;\n```");
  await expect(field).toBeFocused();
  await field.press("Enter");
  await expect(row(page, "let tea = 2;").locator("pre")).toBeVisible();
});

test("blanks at the end are neither sent nor saved", async ({ owner, member, newChannel }) => {
  // No other test has somebody whose name begins like this.
  await member("Wilma Quast");
  const id = await newChannel("blanks");
  const page = await owner.open(`/chat/${id}`);
  const newest = async () => {
    const question = { channel: id, from: { type: "newest" } };
    return (await owner.ask("chat.history", question)).messages.map((one) => one.body);
  };
  // Choosing a name leaves a space for the next word.
  await composer(page).pressSequentially("Look, @wil");
  await expect(view(page).getByRole("listbox", { name: "Suggestions" })).toBeVisible();
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("Look, @Wilma Quast ");
  await composer(page).press("Enter");
  await expect.poll(newest).toEqual(["Look, @Wilma Quast"]);
  await choose(page, "Look,", "Edit");
  await page.getByRole("textbox", { name: "Text" }).fill("  indented \n\n");
  await page.getByRole("button", { name: "Save" }).click();
  await expect.poll(newest).toEqual(["  indented"]);
  // Nothing but blanks is no message.
  await composer(page).fill(" \n ");
  await composer(page).press("Enter");
  await write(page, "the end");
  await expect.poll(newest).toEqual(["  indented", "the end"]);
});

test("unread messages are marked, and reading moves the mark", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("unread");
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  const unread = async () => (await theo.ask("chat.unread", { channels: [id] }))[0];
  await expect.poll(async () => (await unread()).unread).toBe(0);
  await page.goto("/people");
  await expect(heading(page)).toHaveText("People");
  for (let n = 1; n <= 60; n++) await owner.say(id, `line ${n}`);
  if (!phone()) {
    await page.goto("/chat");
    const list = page.getByRole("navigation", { name: "Channels" }).first();
    await expect(list.getByRole("link", { name: /^unread-.*60 unread messages/ })).toBeVisible();
  }
  await page.goto(`/chat/${id}`);
  await expect(row(page, "line 60")).toBeVisible();
  await view(page).getByRole("button", { name: "Go to the first unread message" }).click();
  await expect(row(page, /line 1(?!\d)/)).toBeInViewport();
  await expect(row(page, /line 1(?!\d)/)).toContainText("New");
});

test("a slow answer about what is unread doesn't lose the place", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("slow");
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  const read = async () => (await theo.ask("chat.unread", { channels: [id] }))[0];
  await expect.poll(async () => (await read()).unread).toBe(0);
  const { read: before } = await read();
  await page.goto("/people");
  await expect(heading(page)).toHaveText("People");
  for (let n = 1; n <= 30; n++) await owner.say(id, `line ${n}`);
  // The messages come from this browser and the socket, long before this.
  await stage(owner.context, "hold", { path: "/v2/query/chat.unread" });
  await page.goto(`/chat/${id}`);
  await expect(row(page, "line 30")).toBeVisible();
  // Longer than it takes to count as read.
  await page.waitForTimeout(1_500);
  expect((await read()).read).toBe(before);
  await stage(owner.context, "hold");
  await view(page).getByRole("button", { name: "Go to the first unread message" }).click();
  await expect(row(page, /line 1(?!\d)/)).toContainText("New");
  // Now it counts what is read, up to the end.
  await expect(row(page, /line 1(?!\d)/)).toBeFocused();
  await page.keyboard.press("End");
  await expect(row(page, "line 30")).toBeInViewport();
  await expect.poll(async () => (await read()).unread).toBe(0);
});

test("counts that come after the list of channels has changed stop nothing", async ({
  owner,
  newChannel,
}) => {
  await newChannel("before");
  await stage(owner.context, "hold", { path: "/v2/query/chat.unread" });
  const asked = owner.context.waitForEvent("request", (one) => one.url().endsWith("/chat.unread"));
  const page = await owner.open("/chat");
  await asked;
  const id = await newChannel("after");
  const link = page.locator(`a[href="/chat/${id}"]:visible`);
  await expect(link).toHaveCount(1);
  await stage(owner.context, "hold");
  // The client still asks, sends and hears.
  await link.click();
  await write(page, "still here");
  await expect(row(page, "still here")).toBeVisible();
  await expect.poll(async () => (await owner.ask("chat.unread", { channels: [id] }))[0].read).toBeGreaterThan(0);
});

test("the mark stands over the first missed message, and nothing missed is spoken", async ({
  owner,
  member,
  newChannel,
}) => {
  test.skip(phone(), "The list of channels isn't beside another view there.");
  const theo = await member("Theo Park");
  const id = await newChannel("missed");
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  const unread = async () => (await theo.ask("chat.unread", { channels: [id] }))[0].unread;
  await expect.poll(unread).toBe(0);
  await page.goto("/chat");
  for (let n = 1; n <= 3; n++) await owner.say(id, `line ${n}`);
  const list = page.getByRole("navigation", { name: "Channels" });
  // The counts are known before the channel is opened.
  await list.getByRole("link", { name: /^missed-.*3 unread messages/ }).click();
  await expect(row(page, "line 3")).toBeVisible();
  await expect(row(page, "line 1")).toContainText("New");
  await expect(row(page, "line 2")).not.toContainText("New");
  await expect(page.getByText(/^Mira Solen: line/)).toHaveCount(0);
  // What arrives now is spoken.
  await owner.say(id, "good morning");
  await expect(page.getByText("Mira Solen: good morning")).toHaveCount(1);
  // Each group of channels has the name of its own heading.
  await expect(list.getByRole("list", { name: "Conversations" })).toHaveCount(1);
  await expect(list.getByRole("list", { name: "Channels" })).toHaveCount(1);
});

test("what arrives is spoken in the thread too, and never from behind it", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("aloud");
  const { id: thread } = await owner.say(id, "Where do we meet?");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "Where do we meet?")).toBeVisible();
  await choose(page, "Where do we meet?", "Open thread");
  const panel = view(page).getByRole("region", { name: "Thread" });
  await expect(panel.getByRole("textbox", { name: /^Reply in the thread/ })).toBeVisible();
  await expect(panel.getByText("Loading…")).toHaveCount(0);
  await page.evaluate(() => {
    window.spoken = [];
    const region = document.querySelector("p.quiet[role=status]");
    const hear = () => window.spoken.push(region.textContent.trim());
    new MutationObserver(hear).observe(region, { childList: true, characterData: true, subtree: true });
  });
  const spoken = async () =>
    (await page.evaluate(() => window.spoken)).filter((words) => words.startsWith("Mira Solen: "));
  await owner.say(id, "At the boat house", { thread });
  await expect.poll(spoken).toEqual(["Mira Solen: At the boat house"]);
  await owner.say(id, "Who has the key?");
  await owner.say(id, "Bring a lamp", { thread });
  await expect(panel).toContainText("Bring a lamp");
  // A phone has room for one of the two, and the channel is behind its thread there.
  const channel = phone() ? [] : ["Mira Solen: Who has the key?"];
  const all = ["Mira Solen: At the boat house", ...channel, "Mira Solen: Bring a lamp"];
  await expect.poll(spoken).toEqual(all);
});

test("whoever replies follows the thread from then on", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("joins");
  const { id: thread } = await owner.say(id, "Which map do we print?");
  const page = await theo.open(`/chat/${id}/thread/${thread}`);
  const panel = view(page).getByRole("region", { name: "Thread" });
  const reply = panel.getByRole("textbox", { name: /^Reply in the thread/ });
  await expect(reply).toBeVisible();
  await expect(panel.getByText("Loading…")).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "Follow", exact: true })).toBeVisible();
  await reply.fill("The one with contour lines");
  await reply.press("Enter");
  await expect(panel.getByRole("button", { name: "Following" })).toBeVisible();
  // They can still leave it.
  await panel.getByRole("button", { name: "Following" }).click();
  await expect(panel.getByRole("button", { name: "Follow", exact: true })).toBeVisible();
});

test("a channel, a person and a message are found by keys alone", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member(`Theo ${randomUUID().slice(0, 6)}`);
  const [name] = (await owner.ask("people.by_id", { users: [theo.user] })).map((one) => one.name);
  // No other test has a channel of this name, so it is the first that is found.
  const id = await newChannel("belvedere");
  await owner.say(id, "The larch has fallen over the path");
  const page = await owner.open("/chat");
  const button = page.getByRole("button", { name: /^Go to/ }).filter({ visible: true });
  // The page says which keys it takes, because a Mac has others.
  const keys = await button.getAttribute("aria-keyshortcuts");
  const dialog = page.getByRole("dialog", { name: "Go to" });
  const field = dialog.getByRole("combobox");
  await page.keyboard.press(keys);
  await expect(field).toBeFocused();
  await page.keyboard.press(keys);
  await expect(dialog).toHaveCount(0);

  await page.keyboard.press(keys);
  await field.fill("belvedere");
  await expect(dialog.getByRole("option", { selected: true })).toContainText("belvedere");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/chat/${id}$`));

  await page.keyboard.press(keys);
  await field.fill(name);
  // The server finds people, so they come a moment later.
  await expect(dialog.getByRole("option").filter({ hasText: "person" })).toContainText(name);
  await page.keyboard.press("Enter");
  await expect(heading(page)).toHaveText(name);

  await page.keyboard.press(keys);
  await field.fill("board");
  await expect(dialog.getByRole("option").last()).toHaveText(/^Search messages for “board”/);
  await field.fill("larch");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Enter");
  const search = page.getByRole("dialog", { name: "Search messages" });
  await expect(search.getByRole("textbox", { name: "Words" })).toHaveValue("larch");
});

// From the first state of a stream on, everything waits: what somebody may do comes with it, and
// so do the channels. Returns the page with "Go to" open, and what lets everything through.
async function goingEarly(owner) {
  const held = [];
  let isOpen = false;
  await owner.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    server.onMessage((message) => {
      const waits = !isOpen && (held.length || String(message).includes('"type":"snapshot"'));
      if (waits) held.push(() => page.send(message));
      else page.send(message);
    });
  });
  const page = await owner.open("/chat");
  // On a phone the button comes with the list of channels, and the keys are the same.
  const button = page.locator('button[aria-haspopup="dialog"][aria-keyshortcuts]').first();
  const keys = await button.getAttribute("aria-keyshortcuts");
  await expect.poll(() => held.length).toBeGreaterThan(0);
  await page.keyboard.press(keys);
  const dialog = page.getByRole("dialog", { name: "Go to" });
  await expect(dialog.getByRole("combobox")).toBeFocused();
  const letThrough = () => {
    isOpen = true;
    for (const send of held) send();
  };
  return { page, dialog, letThrough };
}

test("the keys for going somewhere work as soon as their button is there", async ({ owner }) => {
  const { page, dialog, letThrough } = await goingEarly(owner);
  await page.keyboard.type("Settings");
  letThrough();
  await expect(dialog.getByRole("option", { selected: true })).toContainText("Settings");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/settings$/);
});

test.describe("before the page knows its channels", () => {
  // The browser may keep what goes through a service worker from the test.
  test.use({ serviceWorkers: "block" });

  test("Enter goes to the channel, not to the search in messages", async ({
    owner,
    newChannel,
  }) => {
    const id = await newChannel("gazebo");
    const { page, dialog, letThrough } = await goingEarly(owner);
    const people = page.waitForResponse(
      (one) =>
        one.url().endsWith("/v2/query/people.directory") &&
        one.request().postData()?.includes("gazebo"),
    );
    await page.keyboard.type("gazebo");
    // The search is all that the page can offer yet, also once the server knows nobody.
    await people;
    await expect(dialog.getByRole("option")).toHaveText([/^Search messages for “gazebo”/]);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    letThrough();
    await expect(page).toHaveURL(new RegExp(`/chat/${id}$`));
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });
});

test("Enter doesn't wait forever for channels that never come", async ({ owner }) => {
  const { page, dialog } = await goingEarly(owner);
  await page.keyboard.type("pergola");
  await expect(dialog.getByRole("option")).toHaveText([/^Search messages for “pergola”/]);
  await page.keyboard.press("Enter");
  const search = page.getByRole("dialog", { name: "Search messages" });
  await expect(search.getByRole("textbox", { name: "Words" })).toHaveValue("pergola");
});

test.describe("a slow answer about people", () => {
  // The browser may keep what goes through a service worker from the test.
  test.use({ serviceWorkers: "block" });

  test("going to a person never leads to somebody whom nobody looked for", async ({
    owner,
    member,
  }) => {
    const wanda = `Wanda ${randomUUID().slice(0, 6)}`;
    const quentin = `Quentin ${randomUUID().slice(0, 6)}`;
    await member(wanda);
    await member(quentin);
    const page = await owner.open("/chat");
    const button = page.getByRole("button", { name: /^Go to/ }).filter({ visible: true });
    await page.keyboard.press(await button.getAttribute("aria-keyshortcuts"));
    const dialog = page.getByRole("dialog", { name: "Go to" });
    const field = dialog.getByRole("combobox");
    const people = dialog.getByRole("option").filter({ hasText: "person" });
    await field.fill(wanda.slice(0, -2));
    await expect(people).toHaveText([new RegExp(wanda)]);

    // From here on the test lets each answer through by itself.
    const path = "/v2/query/people.directory";
    const held = [];
    await owner.context.route(`**${path}`, async (route) => {
      await new Promise((letThrough) => held.push(letThrough));
      await route.continue();
    });
    // Whoever was found for other words is gone at once.
    await field.fill(quentin);
    await expect(people).toHaveCount(0);
    await expect.poll(() => held.length).toBe(1);
    // Whoever has the new words in their name stays.
    await field.fill(wanda);
    await expect(people).toHaveText([new RegExp(wanda)]);
    await expect.poll(() => held.length).toBe(2);
    await field.fill(quentin);
    await expect.poll(() => held.length).toBe(3);
    await page.keyboard.press("Enter");

    // The answer to the older words changes nothing, and Enter still waits.
    const older = page.waitForResponse((one) => one.url().endsWith(path));
    held[1]();
    await (await older).finished();
    await expect(people).toHaveCount(0);
    await expect(dialog).toBeVisible();
    held[2]();
    await expect(dialog).toHaveCount(0);
    await expect(heading(page)).toHaveText(quentin);
    held[0]();
  });

  test("showing more goes on from the words that stand there now", async ({ owner, member }) => {
    const wanda = `Wanda ${randomUUID().slice(0, 6)}`;
    const theirs = await member(wanda);
    const path = "/v2/query/people.directory";
    // As if there were more people than fit on the first page.
    await owner.context.route(`**${path}`, async (route) => {
      const response = await route.fetch();
      const next = { label: "wanda", user: theirs.user };
      await route.fulfill({ response, json: { ...(await response.json()), next } });
    });
    const page = await owner.open("/people");
    const more = view(page).getByRole("button", { name: "Show more" });
    await expect(more).toBeVisible();
    // Not while an answer is still being changed.
    await owner.context.unrouteAll({ behavior: "wait" });

    const held = [];
    await owner.context.route(`**${path}`, async (route) => {
      const { search, after } = route.request().postDataJSON();
      await new Promise((letThrough) => held.push({ search, after: after ?? null, letThrough }));
      await route.continue();
    });
    await view(page).getByRole("textbox", { name: "Find by name" }).fill(wanda);
    await expect.poll(() => held.length).toBe(1);
    await more.click();
    await expect.poll(() => held.length).toBe(2);
    // The place in the list of everybody would skip some of those who are asked for now.
    expect(held.map(({ search, after }) => [search, after])).toEqual([
      [wanda, null],
      [wanda, null],
    ]);
    for (const { letThrough } of held) letThrough();
    await expect(more).toHaveCount(0);
    const people = view(page).getByRole("list", { name: "People" }).getByRole("listitem");
    await expect(people).toHaveCount(1);
    await expect(people).toContainText(wanda);
  });
});

test("who is here stands beside the channel, by role", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const nora = await member("Nora Lind");
  const crew = `Crew ${randomUUID().slice(0, 6)}`;
  const role = await owner.run("access.create_role", { name: crew, permissions: "0", hoisted: true });
  await owner.run("access.assign_role", { user: theo.user, role });
  const id = await newChannel("camp", [theo, nora]);
  await theo.open("/chat");
  const page = await owner.open(`/chat/${id}`);
  await view(page).getByRole("button", { name: "Who is here" }).click();
  const list = view(page).getByRole("complementary", { name: "Who is here" });
  const group = (name) => list.getByRole("region", { name: new RegExp(`^${name}`) });
  await expect(group(crew).getByRole("link", { name: "Theo Park, Online" })).toBeVisible();
  await expect(group("Online").getByRole("link", { name: /, Online$/ })).toHaveCount(1);
  // Those who are away are counted, and shown on request.
  await expect(group("Offline")).toContainText("1");
  await expect(list.getByText("Nora Lind")).toHaveCount(0);
  await group("Offline").getByRole("button", { name: "Show who is offline" }).click();
  await expect(group("Offline").getByRole("link", { name: "Nora Lind, Offline" })).toBeVisible();
  // It follows who comes and goes.
  await theo.run("people.set_status", { choice: "invisible" });
  await expect(group("Offline").getByRole("link", { name: "Theo Park, Offline" })).toBeVisible();
  await expect(group(crew)).toHaveCount(0);
  await list.getByRole("button", { name: "Close the list" }).click();
  await expect(composer(page)).toBeVisible();

  // Everybody sees a public channel, so there the server makes the groups.
  await owner.run("access.unassign_role", { user: theo.user, role });
  await owner.run("access.assign_role", { user: owner.user, role });
  await page.goto(`/chat/${await newChannel("square")}`);
  await view(page).getByRole("button", { name: "Who is here" }).click();
  await expect(group(crew).getByRole("link", { name: /^Mira Solen, / })).toBeVisible();
  await expect(group("Offline")).toBeVisible();
  await owner.run("access.delete_role", { role });
});

test("whoever makes a channel private reads before who stays in it", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member(`Theo ${randomUUID().slice(0, 6)}`);
  const [{ name }] = await owner.ask("people.by_id", { users: [theo.user] });
  // Nina sees the channel, and isn't in it.
  const nina = await member("Nina Solberg");
  const id = await newChannel("shutting");
  await theo.run("access.join_channel", { channel: id });
  const page = await owner.open(`/chat/${id}`);
  await menu(page, "Channel settings");
  const settings = page.getByRole("dialog", { name: "Channel settings" });
  const toggle = settings.getByRole("checkbox", { name: /^Private: / });
  await toggle.click();
  const question = page.getByRole("dialog", { name: "Make this channel private?" });
  await expect(question.getByRole("listitem")).toHaveCount(2);
  await expect(question.getByRole("listitem").filter({ hasText: name })).toHaveCount(1);
  await expect(question.getByRole("status")).toContainText("2 people stay in it.");
  // Nothing has happened yet.
  await question.getByRole("button", { name: "Close" }).click();
  await expect(toggle).not.toBeChecked();
  await toggle.click();
  await question.getByRole("button", { name: "Make private" }).click();
  await expect(toggle).toBeChecked();
  const inside = async () => {
    const page = await owner.ask("access.channel_members", { channel: id, before: null });
    return page.items.toSorted();
  };
  const both = [owner.user, theo.user].toSorted();
  expect(await inside()).toEqual(both);
  await expect(nina.ask("access.channel", { channel: id })).rejects.toThrow();

  await toggle.click();
  const back = page.getByRole("dialog", { name: "Make this channel public?" });
  await back.getByRole("button", { name: "Make public" }).click();
  await expect(toggle).not.toBeChecked();
  expect(await inside()).toEqual(both);
  expect((await nina.ask("access.channel", { channel: id })).id).toBe(id);
});

test("the list of who is here follows a channel that becomes private", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member(`Theo ${randomUUID().slice(0, 6)}`);
  const [{ name }] = await owner.ask("people.by_id", { users: [theo.user] });
  await theo.open("/chat");
  const id = await newChannel("closing");
  const page = await owner.open(`/chat/${id}`);
  await view(page).getByRole("button", { name: "Who is here" }).click();
  const list = view(page).getByRole("complementary", { name: "Who is here" });
  // In a public channel, the server says who is there and in which groups.
  await expect(list.getByRole("region").first()).toBeVisible();
  await owner.run("access.set_private", { channel: id, private: true, members: [theo.user] });
  // Now they are the few who can read it.
  await expect(list.getByRole("link")).toHaveCount(2);
  await expect(list.getByRole("link", { name: `${name}, Online` })).toBeVisible();
  await expect(list.getByRole("link", { name: /^Mira Solen, / })).toBeVisible();
});

test.describe("late answers, without a service worker", () => {
  // The browser may keep what goes through the worker from the test.
  test.use({ serviceWorkers: "block" });

  test("an older answer about who is here takes nobody away again", async ({ owner, member, newChannel }) => {
    const [theo, ana] = [await member("Theo Park"), await member("Ana Holm")];
    const id = await newChannel("few", [theo]);
    const page = await owner.open(`/chat/${id}`);
    await expect(heading(page)).toHaveText(/^few-/);
    const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
    let isFirst = true;
    await owner.context.route("**/v2/query/access.readers", async (route) => {
      if (!isFirst) return route.continue();
      isFirst = false;
      const response = await route.fetch();
      asked.resolve();
      await gate.promise;
      await route.fulfill({ response });
    });
    await view(page).getByRole("button", { name: "Who is here" }).click();
    await asked.promise;
    const list = view(page).getByRole("complementary", { name: "Who is here" });
    // Each change asks anew. In between, everybody can read it.
    await owner.run("access.set_private", { channel: id, private: false, members: [] });
    await expect(list.getByRole("region").first()).toBeVisible();
    const members = [theo.user, ana.user];
    await owner.run("access.set_private", { channel: id, private: true, members });
    await expect(list.getByRole("heading", { name: /^Offline 2/ })).toBeVisible();
    await list.getByRole("button", { name: "Show who is offline" }).click();
    await expect(list.getByRole("link")).toHaveCount(3);
    const answered = page.waitForResponse("**/v2/query/access.readers");
    gate.resolve();
    await answered;
    await page.waitForTimeout(500);
    await expect(list.getByRole("link")).toHaveCount(3);
  });

  test("whoever follows a thread while it loads goes on following it", async ({
    owner,
    member,
    newChannel,
  }) => {
    const theo = await member("Theo Park");
    const id = await newChannel("chosen");
    const { id: thread } = await owner.say(id, "Which map do we print?");
    await owner.say(id, "The one with contour lines", { thread });
    const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
    await theo.context.route("**/v2/query/chat.thread", async (route) => {
      const response = await route.fetch();
      asked.resolve();
      await gate.promise;
      await route.fulfill({ response });
    });
    const page = await theo.open(`/chat/${id}/thread/${thread}`);
    await asked.promise;
    const panel = view(page).getByRole("region", { name: "Thread" });
    await panel.getByRole("button", { name: "Follow", exact: true }).click();
    await expect(panel.getByRole("button", { name: "Following" })).toBeVisible();
    gate.resolve();
    await expect(panel).toContainText("contour lines");
    await expect(panel.getByRole("button", { name: "Following" })).toBeVisible();
  });
});

test("a channel that was just read for the search still speaks what arrives", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("visited");
  await owner.say(id, "seen before");
  // The search reads each channel once by itself, and the server keeps the stream for a while.
  const visited = new Promise((done) => {
    theo.context.on("page", (page) =>
      page.on("websocket", (socket) =>
        socket.on("framesent", ({ payload }) => {
          if (String(payload).includes(`chat:${id}`)) done();
        }),
      ),
    );
  });
  const page = await theo.open("/chat");
  await visited;
  await page.locator(`a[href="/chat/${id}"]:visible`).click();
  await expect(row(page, "seen before")).toBeVisible();
  const unread = async () => (await theo.ask("chat.unread", { channels: [id] }))[0].unread;
  await expect.poll(unread).toBe(0);
  await owner.say(id, "good morning");
  await expect(page.getByText("Mira Solen: good morning")).toHaveCount(1);
});

test("a webhook has its name, also after it is deleted", async ({ owner, newChannel }) => {
  const channel = await newChannel("reports");
  const token = `awh_${randomBytes(32).toString("base64url")}`;
  const name = `Trail reports ${randomUUID().slice(0, 8)}`;
  const hook = await owner.run("webhooks.create", { channel, name, token });
  const page = await owner.open(`/chat/${channel}`);
  const post = async (content) => {
    const answer = await owner.context.request.post(`${SITE}/api/webhooks/${hook}/${token}`, {
      data: { content },
    });
    expect(answer.ok()).toBe(true);
  };
  await post("The bridge is open");
  await expect(row(page, "The bridge is open")).toBeVisible();
  // What was there before isn't spoken, so the channel has to be read first.
  const unread = async () => (await owner.ask("chat.unread", { channels: [channel] }))[0].unread;
  await expect.poll(unread).toBe(0);
  await post("The bridge is out");
  // The second one stands below the same name, which only the first one has.
  await expect(row(page, "The bridge is out")).toBeVisible();
  const message = row(page, "The bridge is open");
  // Beside the name it says what it is, because anyone can choose one like a member's.
  await expect(message).toContainText(name);
  await expect(message.getByText("Webhook", { exact: true })).toBeVisible();
  await expect(message.getByRole("link", { name })).toHaveCount(0);
  await expect(page.getByText(`${name}: The bridge is out`)).toHaveCount(1);
  await owner.run("webhooks.delete", { webhook: hook });
  await page.reload();
  await expect(message).toContainText(name);
  await expect(page.getByText("Former member")).toHaveCount(0);
});

test("typing is shown and ends", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("typing");
  const [mine, theirs] = [await owner.open(`/chat/${id}`), await theo.open(`/chat/${id}`)];
  await expect(composer(theirs)).toBeVisible();
  await expect(composer(mine)).toBeVisible();
  await composer(theirs).pressSequentially("hm");
  await expect(view(mine).getByText("Theo Park is typing…")).toBeVisible();
  await composer(theirs).fill("");
  await expect(view(mine).getByText("Theo Park is typing…")).toHaveCount(0);
});

test("older messages load, and a link leads to one of them", async ({ owner, newChannel }) => {
  const id = await newChannel("history");
  const sent = [];
  for (let n = 1; n <= 250; n++) sent.push(await owner.say(id, `entry ${n}.`));
  const began = Date.now();
  const page = await owner.open(`/chat/${id}`);
  await expect(row(page, "entry 250.")).toBeVisible();
  measure("real-first-open-ms", Date.now() - began);
  await row(page, "entry 250.").focus();
  for (const from of [151, 51, 1]) {
    // To the first one that is loaded, which loads the page before it.
    await expect(async () => {
      await page.keyboard.press("Home");
      await expect(row(page, `entry ${from}.`)).toBeFocused({ timeout: 500 });
    }).toPass();
  }
  await page.goto(`/chat/${id}/message/${sent[29].id}`);
  await expect(row(page, "entry 30.")).toBeFocused();
  await expect(row(page, "entry 30.")).toBeInViewport();
  await view(page).getByRole("button", { name: "Go to the newest message" }).click();
  await expect(row(page, "entry 250.")).toBeInViewport();
  // From this browser, before the server answers.
  await page.goto("/people");
  await expect(heading(page)).toHaveText("People");
  const again = Date.now();
  await page.goto(`/chat/${id}`);
  await expect(row(page, "entry 250.")).toBeVisible();
  measure("real-second-open-ms", Date.now() - again);
});

test("a break hides no message, and what was missed in it isn't read out", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("break");
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  await owner.say(id, "heard live");
  await expect(page.getByText("Mira Solen: heard live")).toHaveCount(1);
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  const { id: first } = await owner.say(id, "missed one");
  await owner.say(id, "missed two");
  // The server sends each message once, with what it is now.
  await owner.run("chat.edit", { message: first, body: "missed one, changed" });
  await stage(owner.context, "outage", { on: false });
  await expect(row(page, "missed two")).toBeVisible();
  await expect(row(page, "missed one, changed")).toBeVisible();
  const texts = await messages(page).getByRole("listitem").allInnerTexts();
  const at = (text) => texts.findIndex((one) => one.includes(text));
  expect(at("missed one, changed")).toBeLessThan(at("missed two"));
  // Long enough for a name to be found and said.
  await page.waitForTimeout(500);
  await expect(page.getByText(/^Mira Solen: missed/)).toHaveCount(0);
  await owner.say(id, "good morning");
  await expect(page.getByText("Mira Solen: good morning")).toHaveCount(1);
});

test("a link into the past leaves no hole in what this browser keeps", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("hole");
  const sent = [];
  for (let n = 1; n <= 230; n++) sent.push(await owner.say(id, `entry ${n}.`));
  // Newer messages are long on their way.
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  await theo.context.route("**/v2/query/chat.history", async (route) => {
    if (route.request().postDataJSON().from.type === "after") {
      asked.resolve();
      await gate.promise;
    }
    await route.continue();
  });
  // Nothing of the channel is here yet, and the message is found before that comes.
  await stage(owner.context, "slow", { ms: 300 });
  const page = await theo.open(`/chat/${id}/message/${sent[59].id}`);
  await expect(row(page, "entry 60.")).toBeFocused();
  await stage(owner.context, "slow");
  // To the end of the channel, and not of what is loaded here.
  await menu(page, "Mark as read");
  const unread = async () => (await theo.ask("chat.unread", { channels: [id] }))[0].unread;
  await expect.poll(unread).toBe(0);
  /** To the first one that is loaded, which loads the page before it. */
  const up = (from) =>
    expect(async () => {
      await page.keyboard.press("Home");
      await expect(row(page, `entry ${from}.`)).toBeFocused({ timeout: 500 });
    }).toPass();
  await row(page, "entry 60.").focus();
  await page.keyboard.press("End");
  await asked.promise;
  // Whoever goes to the start meanwhile gets the older ones all the same. They can be here
  // already, if the start was near before the end was.
  await page.keyboard.press("Home");
  await expect(view(page).locator("li:focus")).toContainText(/entry (40|1)\./);
  gate.resolve();
  await up(1);
  await page.goto("/people");
  await expect(heading(page)).toHaveText("People");
  await page.goto(`/chat/${id}`);
  await expect(row(page, "entry 230.")).toBeVisible();
  await row(page, "entry 230.").focus();
  for (const from of [131, 31, 1]) await up(from);
});

test("what was read on another device isn't new here", async ({ owner, member, newChannel }) => {
  test.skip(phone(), "The list of channels isn't beside another view there.");
  const theo = await member("Theo Park");
  const [id, other] = [await newChannel("elsewhere"), await newChannel("meanwhile")];
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  const unread = async () => (await theo.ask("chat.unread", { channels: [id] }))[0].unread;
  await expect.poll(unread).toBe(0);
  const list = page.getByRole("navigation", { name: "Channels" });
  await page.locator(`a[href="/chat/${other}"]:visible`).click();
  await expect(page).toHaveURL(new RegExp(`/chat/${other}$`));
  let last;
  for (let n = 1; n <= 3; n++) last = await owner.say(id, `line ${n}`);
  const waits = list.getByRole("link", { name: /^elsewhere-.*3 unread messages/ });
  await expect(waits).toBeVisible();
  await theo.run("chat.mark_read", { channel: id, seq: last.seq });
  await expect(waits).toHaveCount(0);
  await page.locator(`a[href="/chat/${id}"]:visible`).click();
  await expect(row(page, "line 3")).toBeVisible();
  await expect(row(page, "line 1")).not.toContainText("New");
});

test("a late answer about what is unread doesn't undo what has come since", async ({
  owner,
  member,
  newChannel,
}) => {
  test.skip(phone(), "The list of channels isn't beside another view there.");
  const theo = await member("Theo Park");
  const [id, other] = [await newChannel("late"), await newChannel("open")];
  const { seq } = await owner.say(id, "seen elsewhere");
  const page = await theo.open(`/chat/${other}`);
  const list = page.getByRole("navigation", { name: "Channels" });
  const waits = (some) => list.getByRole("link", { name: new RegExp(`^late-.*${some}`) });
  await expect(waits("1 unread message")).toBeVisible();
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  await theo.context.route("**/v2/query/chat.unread", async (route) => {
    // The server says what is true now, and that takes its time.
    const response = await route.fetch();
    asked.resolve();
    await gate.promise;
    await route.fulfill({ response });
  });
  // The page asks once another device has read something.
  await theo.run("chat.mark_read", { channel: id, seq });
  await asked.promise;
  for (let n = 1; n <= 2; n++) await owner.say(id, `line ${n}`);
  await expect(waits("2 unread messages")).toBeVisible();
  const answered = page.waitForResponse("**/v2/query/chat.unread");
  gate.resolve();
  await answered;
  await page.waitForTimeout(500);
  await expect(waits("2 unread messages")).toBeVisible();
});

test("a thread counts as seen only while someone can see it", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("glance");
  const { id: root } = await owner.say(id, "Which map do we print?");
  const page = await theo.open(`/chat/${id}/thread/${root}`);
  const panel = view(page).getByRole("region", { name: "Thread" });
  await expect(panel).toContainText("Which map");
  /** Another tab or window covers the page, or not any more. */
  const cover = (state) =>
    page.evaluate((state) => {
      Object.defineProperty(document, "visibilityState", { get: () => state, configurable: true });
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true }));
    }, state);
  await cover("hidden");
  const mentions = { users: [theo.user] };
  await owner.say(id, "@Theo Park this one?", { thread: root, mentions });
  await expect(panel.getByRole("list", { name: "Replies" })).toContainText("this one?");
  const threads = async () => (await theo.ask("chat.unread", { channels: [id] }))[0].threads;
  // Longer than it takes to count as read.
  await page.waitForTimeout(1_500);
  expect(await threads()).toBe(1);
  await cover("visible");
  await expect.poll(threads).toBe(0);
});

test("a thread that couldn't be loaded can be asked for again", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const channels = [await newChannel("torn"), await newChannel("whole")];
  for (const id of channels) {
    const { id: thread } = await owner.say(id, "Which map do we print?");
    await owner.say(id, "The one with contour lines", { thread });
  }
  const [id, other] = channels;
  const page = await theo.open(`/chat/${id}`);
  const refusal = { code: "unavailable", message: "The server couldn't finish that. Try again." };
  await theo.context.route("**/v2/query/chat.thread", (route) =>
    route.fulfill({ status: 503, json: refusal }),
  );
  const open = () => row(page, "Which map").getByRole("link", { name: /^1 reply/ }).click();
  await open();
  const panel = view(page).getByRole("region", { name: "Thread" });
  await expect(panel.getByText(refusal.message)).toBeVisible();
  await owner.say(id, "Said in the channel");
  // On a phone the thread stands in front of the channel, which nobody reads out then.
  if (!phone()) await expect(page.getByText("Mira Solen: Said in the channel")).toHaveCount(1);
  const replies = panel.getByRole("list", { name: "Replies" });
  await expect(replies.getByRole("listitem")).toHaveCount(0);
  await theo.context.unroute("**/v2/query/chat.thread");
  await panel.getByRole("button", { name: "Try again" }).click();
  await expect(replies.getByRole("listitem")).toHaveCount(1);
  await expect(replies).toContainText("contour lines");
  await expect(panel.getByText(refusal.message)).toHaveCount(0);
  if (phone()) return;

  // Both channels stay in the page, each with its thread.
  await page.locator(`a[href="/chat/${other}"]:visible`).click();
  await expect(page).toHaveURL(new RegExp(`/chat/${other}$`));
  await open();
  await expect(panel).toContainText("contour lines");
  const twice = await page.evaluate(() => {
    const ids = [...document.querySelectorAll("[id]")].map((one) => one.id);
    return ids.filter((id, at) => ids.indexOf(id) !== at);
  });
  expect(twice).toEqual([]);
});

test("going to the newest message twice loses none that comes meanwhile", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("twice");
  const sent = [];
  // A channel comes with its newest 100, and the page before them can come before the link's
  // message is found. With entry 5 in either, all would be here, and nothing offers to go on.
  for (let n = 1; n <= 230; n++) sent.push(await owner.say(id, `entry ${n}.`));
  // Both answers are read before the next message, and come after it.
  const held = [];
  await theo.context.route("**/v2/query/chat.history", async (route) => {
    const { from, limit } = route.request().postDataJSON();
    // The notices ask too, for a few.
    if (limit) return route.continue();
    if (from.type === "newest") {
      const response = await route.fetch();
      held.push(() => route.fulfill({ response }));
    } else if (from.type === "after") {
      // Or the end would be here without going to it.
      await route.abort();
    } else {
      await route.continue();
    }
  });
  const page = await theo.open(`/chat/${id}/message/${sent[4].id}`);
  await expect(row(page, "entry 5.")).toBeFocused();
  const newest = view(page).getByRole("button", { name: "Go to the newest message" });
  await newest.click();
  await newest.click();
  await expect.poll(() => held.length).toBe(2);
  await owner.say(id, "meanwhile");
  // Nothing on the page says that it has heard this.
  await page.waitForTimeout(1_000);
  await held[0]();
  await held[1]();
  await expect(newest).toHaveCount(0);
  await owner.say(id, "after that");
  await expect(row(page, "after that")).toBeVisible();
  await expect(row(page, "entry 230.")).toHaveCount(1);
  await expect(row(page, "meanwhile")).toHaveCount(1);
});

test("the list of pins follows what happens to them", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("pins");
  const pin = async (text, pinned = true) => {
    const { id: message } = typeof text === "string" ? await owner.say(id, text) : text;
    await owner.run("chat.pin", { message, pinned });
    return { id: message };
  };
  const old = await pin("Which map do we print?");
  await pin("Meet at the hut");
  const page = await theo.open(`/chat/${id}`);
  // The rows are behind the dialog, where nobody finds them by their role.
  const lines = view(page).locator(".timeline").getByText("pinned a message");
  await expect(lines).toHaveCount(2);
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  await theo.context.route("**/v2/query/chat.pins", async (route) => {
    const response = await route.fetch();
    asked.resolve();
    await gate.promise;
    await route.fulfill({ response });
  });
  await menu(page, "Pinned messages");
  await asked.promise;
  await pin(old, false);
  const latest = await pin("The boat leaves at nine");
  await expect(lines).toHaveCount(3);
  gate.resolve();
  const dialog = page.getByRole("dialog", { name: "Pinned messages" });
  await expect(dialog.getByRole("article")).toHaveCount(2);
  await expect(dialog.getByRole("article").first()).toContainText("The boat leaves at nine");
  await expect(dialog).not.toContainText("Which map");
  // It goes on doing so once it is here.
  await owner.run("chat.edit", { message: latest.id, body: "The boat leaves at ten" });
  await expect(dialog.getByRole("article").first()).toContainText("at ten");
  await owner.run("chat.delete", { message: latest.id });
  await expect(dialog.getByRole("article")).toHaveCount(1);
  await expect(dialog).toContainText("Meet at the hut");
});

test("what comes late after a refused stream isn't read out", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("refused");
  await owner.say(id, "seen before");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "seen before")).toBeVisible();
  await owner.say(id, "heard live");
  await expect(page.getByText("Mira Solen: heard live")).toHaveCount(1);
  // The connection stays. The page asks for this stream again after a while.
  const refused = refusal(`chat:${id}`, "unavailable");
  refused.error.retryAfterMs = 4_000;
  await stage(owner.context, "say", refused);
  const behind = view(page).getByText(/^Newer messages may be missing/);
  await expect(behind).toBeVisible();
  await owner.say(id, "missed");
  await expect(behind).toHaveCount(0);
  await expect(row(page, "missed")).toBeVisible();
  // Long enough for a name to be found and said.
  await page.waitForTimeout(500);
  await expect(page.getByText("Mira Solen: missed")).toHaveCount(0);
  await owner.say(id, "good morning");
  await expect(page.getByText("Mira Solen: good morning")).toHaveCount(1);
});

test("a message that is found late takes nobody back", async ({ owner, member, newChannel }) => {
  test.skip(phone(), "The list of channels isn't beside another view there.");
  const theo = await member("Theo Park");
  const [id, other] = [await newChannel("left"), await newChannel("right")];
  const { id: thread } = await owner.say(id, "Which map do we print?");
  const { id: reply } = await owner.say(id, "The one with contour lines", { thread });
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "Which map")).toBeVisible();
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  await theo.context.route("**/v2/query/chat.locate", async (route) => {
    asked.resolve();
    await gate.promise;
    await route.continue();
  });
  // As a link in a message does, without a new page.
  await page.evaluate((path) => {
    const link = document.createElement("a");
    link.href = path;
    document.querySelector("[data-view]:not([inert])").append(link);
    link.click();
    link.remove();
  }, `/chat/${id}/message/${reply}`);
  await asked.promise;
  await page.locator(`a[href="/chat/${other}"]:visible`).click();
  await expect(page).toHaveURL(new RegExp(`/chat/${other}$`));
  const found = page.waitForResponse("**/v2/query/chat.locate");
  gate.resolve();
  await found;
  await page.waitForTimeout(500);
  await expect(page).toHaveURL(new RegExp(`/chat/${other}$`));
  // Whoever goes back still wants it.
  await page.goBack();
  await expect(page).toHaveURL(new RegExp(`/chat/${id}/thread/${thread}$`));
  await expect(view(page).getByRole("region", { name: "Thread" })).toContainText("contour lines");
});

test("the list of threads follows what happens in them", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("busy-threads", [theo]);
  const { id: thread } = await owner.say(id, "Which map do we print?");
  await theo.say(id, "The one with contour lines", { thread });
  const page = await theo.open("/chat");
  const threads = view(page).getByRole("region", { name: "Your threads" });
  await expect(threads.getByRole("article")).toContainText("Which map do we print?");
  await expect(threads.getByRole("article")).toContainText("1 in the thread");
  await owner.say(id, "Both, please", { thread });
  await expect(threads.getByRole("article")).toContainText("2 in the thread");
  await owner.run("chat.edit", { message: thread, body: "Which map goes to the printer?" });
  await expect(threads.getByRole("article")).toContainText("goes to the printer");
  await owner.run("chat.delete", { message: thread });
  await expect(threads.getByRole("article")).toContainText("Message deleted");
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });
  await expect(threads.getByRole("article")).toHaveCount(0);
});

test("a thread that was read elsewhere stays read, however late an answer comes", async ({
  owner,
  member,
  newChannel,
}) => {
  test.skip(phone(), "The list of channels isn't beside another view there.");
  const theo = await member("Theo Park");
  const [id, other] = [await newChannel("called"), await newChannel("open")];
  const { id: thread, seq } = await owner.say(id, "Which map do we print?");
  const mentions = { users: [theo.user] };
  const reply = await owner.say(id, "@Theo Park this one?", { thread, mentions });
  const page = await theo.open(`/chat/${other}`);
  const link = page.locator(`a[href="/chat/${id}"]:visible`);
  await expect(link).toHaveAccessibleName(/thread mentions you/);
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  let isFirst = true;
  await theo.context.route("**/v2/query/chat.unread", async (route) => {
    if (!isFirst) return route.continue();
    isFirst = false;
    const response = await route.fetch();
    asked.resolve();
    await gate.promise;
    await route.fulfill({ response });
  });
  // The page asks because of this, and again because of the thread.
  await theo.run("chat.mark_read", { channel: id, seq });
  await asked.promise;
  await theo.run("chat.see_thread", { thread, seq: reply.seq });
  await expect(link).not.toHaveAccessibleName(/thread mentions you/);
  gate.resolve();
  await page.waitForTimeout(1_000);
  await expect(link).not.toHaveAccessibleName(/thread mentions you/);
});

test("a channel that somebody gets back is there again without a new page", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("returned", [theo]);
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });
  await expect(heading(page)).toHaveText("Not available");
  await owner.run("access.add_channel_member", { channel: id, user: theo.user });
  await expect(heading(page)).toHaveText(/^returned-/);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await owner.say(id, "Welcome back");
  await expect(row(page, "Welcome back")).toBeVisible();
  await write(page, "Thank you");
  await expect(row(page, "Thank you")).toBeVisible();
});

test("a draft survives a reload, and an unsent message survives an outage", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("offline");
  const page = await owner.open(`/chat/${id}`);
  await composer(page).fill("half a thought");
  await page.reload();
  await expect(composer(page)).toHaveValue("half a thought");

  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await write(page, "written without a connection");
  await write(page, "and a second one");
  const waiting = view(page).getByRole("list", { name: "Not sent yet" });
  await expect(waiting.getByRole("listitem")).toHaveCount(2);
  await expect(composer(page)).toHaveValue("");
  // The page starts from what the browser has, so give it its server back.
  await stage(owner.context, "outage", { on: false });
  await page.reload();
  await expect(row(page, "written without a connection")).toHaveCount(1);
  await expect(row(page, "and a second one")).toHaveCount(1);
  await expect(waiting).toHaveCount(0);
  const { messages: held } = await owner.ask("chat.history", {
    channel: id,
    from: { type: "newest" },
  });
  expect(held.map((m) => m.body)).toEqual(["written without a connection", "and a second one"]);
});

test("the first words on a new device survive closing the tab at once", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("first-words");
  await owner.say(id, "What do you think?");
  const page = await theo.open(`/chat/${id}`);
  await composer(page).fill("half a thought");
  const closed = page.waitForEvent("close");
  await page.close({ runBeforeUnload: true });
  await closed;
  const next = await theo.open(`/chat/${id}`);
  await expect(composer(next)).toHaveValue("half a thought");
});

/** Writes many messages in one channel, and checks what the server has then. */
async function flood(owner, id) {
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  const waiting = view(page).getByRole("list", { name: "Not sent yet" });
  const all = [];
  return {
    page,
    waiting,
    async send(count, what) {
      for (let n = 1; n <= count; n++) {
        all.push(`${what} ${n}`);
        await write(page, all.at(-1));
      }
    },
    async arrived() {
      await expect(waiting).toHaveCount(0, { timeout: 60_000 });
      const question = { channel: id, from: { type: "newest" }, limit: 100 };
      const { messages: held } = await owner.ask("chat.history", question);
      expect(held.map((message) => message.body)).toEqual(all);
      await expect(row(page, all.at(-1))).toHaveCount(1);
    },
  };
}

test("many messages at once arrive once and in order", async ({ owner, newChannel }) => {
  const { page, waiting, send, arrived } = await flood(owner, await newChannel("many"));
  await send(20, "quickly");
  await arrived();
  // These are all due together once the server is back.
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await send(20, "offline");
  await expect(waiting.getByRole("listitem")).toHaveCount(20);
  await stage(owner.context, "outage", { on: false });
  await arrived();
});

test("a message that the server refuses for its limit keeps its place", async ({
  owner,
  newChannel,
}) => {
  const [id, other] = [await newChannel("limit"), await newChannel("other-device")];
  // As released: thirty at once, and then three a second.
  await stage(owner.context, "limit", { on: true });
  let refused = 0;
  owner.context.on("page", (page) =>
    page.on("websocket", (socket) =>
      socket.on("framereceived", ({ payload }) => {
        if (String(payload).includes('"rate_limited"')) refused++;
      }),
    ),
  );
  const { send, arrived } = await flood(owner, id);
  // Another device of the same person uses all of it up. What comes right after
  // that is more than the server takes in this time.
  const taken = () =>
    owner.say(other, "filler").then(
      () => true,
      () => false,
    );
  let fillers = 0;
  while (await taken()) expect(++fillers).toBeLessThan(200);
  await send(15, "after that");
  await arrived();
  // Otherwise this has shown nothing.
  expect(refused).toBeGreaterThan(0);
});

test("a busy server costs nobody a draft or an unsent message", async ({ owner, newChannel }) => {
  const id = await newChannel("busy");
  await owner.say(id, "already here");
  const page = await owner.open(`/chat/${id}`);
  await expect(row(page, "already here")).toBeVisible();
  await composer(page).fill("still thinking");
  for (const stream of [`chat:${id}`, `activity:${id}`, "workspace"]) {
    await stage(owner.context, "say", refusal(stream, "unavailable"));
  }
  // It asks for the streams again by itself.
  await owner.say(id, "after the trouble");
  await expect(row(page, "after the trouble")).toBeVisible();
  await expect(row(page, "already here")).toBeVisible();
  await expect(composer(page)).toHaveValue("still thinking");

  // Now with a message that the server can't have yet, and a draft.
  await stage(owner.context, "mute", { on: true });
  await write(page, "waits in line");
  await composer(page).fill("one more");
  const waiting = view(page).getByRole("list", { name: "Not sent yet" });
  await expect(waiting.getByRole("listitem")).toHaveCount(1);
  await stage(owner.context, "say", refusal(`chat:${id}`, "unavailable"));
  await expect(waiting.getByRole("listitem")).toHaveCount(1);
  await expect(composer(page)).toHaveValue("one more");
  await expect(view(page).getByText(/^Newer messages may be missing/)).toBeVisible();
  await stage(owner.context, "mute", { on: false });
  await page.reload();
  await expect(row(page, "waits in line")).toHaveCount(1);
  await expect(waiting).toHaveCount(0);
  await expect(composer(page)).toHaveValue("one more");
  await expect(page.getByText(/unsent message/)).toHaveCount(0);
});

test("losing a channel takes it away at once, also from this browser", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("secret-plans", [theo]);
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await composer(page).fill("a private draft");
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });
  await expect(heading(page)).toHaveText("Not available");
  await expect(page.getByText("The hut is behind the ridge")).toHaveCount(0);
  await expect(page.getByRole("link", { name: /^secret-plans/ })).toHaveCount(0);
  // Their own words aren't lost with it.
  await expect(page.getByRole("group", { name: "What you wrote" })).toHaveText("a private draft");
  // Back again, nothing of the draft is left.
  await owner.run("access.add_channel_member", { channel: id, user: theo.user });
  await page.goto("/people");
  await page.goto(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await expect(composer(page)).toHaveValue("");
});

test("a channel lost while the browser was closed leaves no draft in it", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("old-plans", [theo]);
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await composer(page).fill("a private draft");
  await page.close();
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });
  const again = await theo.open(`/chat/${id}`);
  await expect(heading(again)).toHaveText("Not available");
  await expect(again.getByText("The hut is behind the ridge")).toHaveCount(0);
  await expect(composer(again)).toHaveCount(0);
  // Closed at once, so that the next start has to finish the deletion.
  await again.close();
  await owner.run("access.add_channel_member", { channel: id, user: theo.user });
  const last = await theo.open(`/chat/${id}`);
  await expect(row(last, "The hut is behind the ridge")).toBeVisible();
  await expect(composer(last)).toHaveValue("");
});

test("whoever loses a channel can copy what they hadn't sent", async ({
  owner,
  member,
  newChannel,
}) => {
  // Somewhere else to go, at the end.
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const theo = await member("Theo Park");
  const id = await newChannel("lost-plans", [theo]);
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await write(page, "a message that waits");
  const waiting = view(page).getByRole("list", { name: "Not sent yet" });
  await expect(waiting.getByRole("listitem")).toHaveCount(1);
  await composer(page).fill("half a thought");
  await page.close({ runBeforeUnload: true });
  await expect.poll(() => page.isClosed()).toBe(true);
  await stage(owner.context, "outage", { on: false });
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });

  const again = await theo.open("/people");
  const words = again.getByRole("group", { name: "What you wrote" });
  await expect(words).toHaveText(["half a thought", "a message that waits"]);
  await expect(again.getByText(/^You can't open the place where you wrote this/)).toBeVisible();
  // They stay while the reader goes elsewhere, and go when the reader says so.
  await again.getByRole("link", { name: "Notes", exact: true }).filter({ visible: true }).click();
  await expect(heading(again)).toHaveText("Notes");
  await expect(words).toHaveCount(2);
  await again.getByRole("button", { name: "Dismiss" }).click();
  await expect(words).toHaveCount(0);
  // Nothing of them is stored.
  await again.reload();
  await expect(heading(again)).toHaveText("Notes");
  await expect(words).toHaveCount(0);
});

test("whoever is removed while the browser is closed finds nothing of it there", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("old-plans");
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await composer(page).fill("half a thought");
  await page.reload();
  await expect(composer(page)).toHaveValue("half a thought");
  await page.close();
  await owner.run("access.kick", { user: theo.user });

  const again = await theo.open("/chat");
  await expect(heading(again)).toHaveText("Join Ridgeline");
  const words = again.getByRole("group", { name: "What you wrote" });
  await expect(words).toHaveText("half a thought");
  // Whoever comes back finds the channel as the server has it, and none of the draft. The words
  // cover nothing, on a phone too: nobody has to give them up first.
  await view(again).getByRole("button", { name: "Join" }).click();
  await expect(heading(again)).toHaveText("Chat");
  await again.goto(`/chat/${id}`);
  await expect(row(again, "The hut is behind the ridge")).toBeVisible();
  await expect(composer(again)).toHaveValue("");
  await expect(words).toHaveCount(0);
});

/** Changes the last byte of every stored draft, and says how many there are. */
const damage = (page) =>
  page.evaluate(async () => {
    const done = (request) =>
      new Promise((resolve, reject) => {
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
      });
    let count = 0;
    for (const { name } of await indexedDB.databases()) {
      const database = await done(indexedDB.open(name));
      if (database.objectStoreNames.contains("cells")) {
        const cells = database.transaction("cells", "readwrite").objectStore("cells");
        for (const key of await done(cells.getAllKeys())) {
          // After the 16 bytes of its scope comes the table: see `cells.rs`. Drafts are in 4.
          if (new Uint8Array(key)[16] !== 4) continue;
          const value = new Uint8Array(await done(cells.get(key)));
          value[value.length - 1] ^= 1;
          await done(cells.put(value, key));
          count += 1;
        }
      }
      database.close();
    }
    return count;
  });

test("a damaged draft is said, and a new one can take its place", async ({ owner, newChannel }) => {
  const id = await newChannel("torn");
  const page = await owner.open(`/chat/${id}`);
  await composer(page).fill("half a thought");
  await expect.poll(() => damage(page)).toBeGreaterThan(0);
  await page.close();
  const again = await owner.open(`/chat/${id}`);
  await expect(again.getByText(/is damaged in this browser/)).toBeVisible();
  await expect(composer(again)).toHaveValue("");
  await composer(again).fill("another one");
  await again.reload();
  await expect(composer(again)).toHaveValue("another one");
  await expect(again.getByText(/is damaged in this browser/)).toHaveCount(0);
});

test("whoever loses a channel hears of words that can't be read any more", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("torn-plans", [theo]);
  await owner.say(id, "The hut is behind the ridge");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "The hut is behind the ridge")).toBeVisible();
  await composer(page).fill("half a thought");
  await expect.poll(() => damage(page)).toBeGreaterThan(0);
  await page.close();
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });

  const again = await theo.open("/people");
  await expect(again.getByText(/^This browser can't read everything/)).toBeVisible();
  await expect(again.getByRole("group", { name: "What you wrote" })).toHaveCount(0);
  await again.getByRole("button", { name: "Dismiss" }).click();
  await expect(again.getByText(/^This browser can't read everything/)).toHaveCount(0);
});

test("a change to a sent message waits until it is saved, and isn't lost with the channel", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("half-changed", [theo]);
  await theo.say(id, "Meet at the bridge");
  await theo.say(id, "Bring a rope");
  const page = await theo.open(`/chat/${id}`);
  const field = page.getByRole("dialog", { name: "Edit message" }).getByRole("textbox", { name: "Text" });
  const earlier = page.getByText(/^You began this change earlier/);
  await choose(page, "Meet at the bridge", "Edit");
  await field.fill("Meet at the mill");
  // Closing the dialog, or the page, doesn't end it.
  await page.keyboard.press("Escape");
  await expect(field).toHaveCount(0);
  await page.reload();
  await expect(row(page, "Meet at the bridge")).toBeVisible();
  // Each message has its own.
  await choose(page, "Bring a rope", "Edit");
  await expect(field).toHaveValue("Bring a rope");
  await expect(earlier).toHaveCount(0);
  await page.keyboard.press("Escape");
  await choose(page, "Meet at the bridge", "Edit");
  await expect(field).toHaveValue("Meet at the mill");
  await expect(earlier).toBeVisible();
  await page.getByRole("button", { name: "Discard my changes" }).click();
  await expect(field).toHaveValue("Meet at the bridge");
  await field.fill("Meet at the ford");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(field).toHaveCount(0);
  await expect(row(page, "Meet at the ford")).toBeVisible();
  // Nothing is left of what was saved.
  await page.reload();
  await choose(page, "Meet at the ford", "Edit");
  await expect(field).toHaveValue("Meet at the ford");
  await expect(earlier).toHaveCount(0);

  await field.fill("Meet at the old mill");
  await owner.run("access.remove_channel_member", { channel: id, user: theo.user });
  await expect(page.getByRole("group", { name: "What you wrote" })).toHaveText(
    "Meet at the old mill",
  );
  await expect(field).toHaveCount(0);
});

test("what is typed while a change is being saved isn't lost", async ({ owner, newChannel }) => {
  const id = await newChannel("typed-on");
  await owner.say(id, "Meet at the bridge");
  const page = await owner.open(`/chat/${id}`);
  const field = page.getByRole("dialog", { name: "Edit message" }).getByRole("textbox", { name: "Text" });
  const save = page.getByRole("button", { name: "Save", exact: true });
  /** Saves `first`, and has `then` typed before the server has heard of it. */
  const goOn = async (first, then) => {
    await field.fill(first);
    await stage(owner.context, "slow", { ms: 3_000 });
    await save.click();
    await field.fill(then);
  };
  /** Until the page has the server's answer. What comes on the same line after it is here. */
  const answered = async (body, next) => {
    await expect(row(page, body)).toBeVisible({ timeout: 20_000 });
    await stage(owner.context, "slow");
    await owner.say(id, next);
    await expect(row(page, next)).toBeVisible();
  };
  await choose(page, "Meet at the bridge", "Edit");
  await goOn("Meet at the mill", "Meet at the mill at nine");
  await answered("Meet at the mill", "First");
  await expect(field).toHaveValue("Meet at the mill at nine");
  // It is a change to what was just saved.
  await page.getByRole("button", { name: "Discard my changes" }).click();
  await expect(field).toHaveValue("Meet at the mill");
  await field.fill("Meet at the mill at ten");
  await save.click();
  await expect(field).toHaveCount(0);
  await expect(row(page, "Meet at the mill at ten")).toBeVisible();

  // The same if the dialog is closed before the answer is here.
  await choose(page, "Meet at the mill at ten", "Edit");
  await goOn("Meet at the hut", "Meet at the hut, all of us");
  await page.keyboard.press("Escape");
  await expect(field).toHaveCount(0);
  await answered("Meet at the hut", "Second");
  await choose(page, "Meet at the hut", "Edit");
  await expect(field).toHaveValue("Meet at the hut, all of us");
  await expect(page.getByText(/^You began this change earlier/)).toBeVisible();
});

test("search finds words here, and forgets what was deleted", async ({ owner, newChannel }) => {
  const id = await newChannel("archive");
  const old = await owner.say(id, "The heliotrope compass points north");
  const lamp = await owner.say(id, "The lamp is broken");
  for (let n = 0; n < 120; n++) await owner.say(id, `filler ${n}`);
  const [read, gate] = [[], Promise.withResolvers()];
  await owner.context.route("**/v2/query/chat.archive", async (route) => {
    read.push(route.request().postDataJSON().channel);
    await gate.promise;
    await route.continue();
  });
  const page = await owner.open(`/chat/${id}`);
  await expect(row(page, "filler 119")).toBeVisible();
  await menu(page, "Search in this channel");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Words" }).fill("helio");
  await dialog.getByRole("button", { name: "Search" }).click();
  // The past of this channel comes before the others, of which the other tests leave so many
  // that a look into each takes more than 20 seconds.
  await expect.poll(() => read, { timeout: 10_000 }).toEqual([id]);
  await expect(dialog.getByText("Nothing found so far.")).toBeVisible();
  // Its old words are still on their way, and nobody has to search again for the new ones.
  await owner.run("chat.edit", { message: lamp.id, body: "The helio lamp is mended" });
  await expect(dialog.getByRole("article")).toContainText("The helio lamp is mended");
  await owner.run("chat.delete", { message: lamp.id });
  await expect(dialog.getByRole("article")).toHaveCount(0);
  gate.resolve();
  // It is on the second page, and what was deleted meanwhile doesn't come back with that.
  await expect(dialog.getByText("1 message")).toBeVisible({ timeout: 10_000 });
  expect(read.slice(0, 2)).toEqual([id, id]);
  // What becomes of a message on screen is there at once.
  await owner.run("chat.edit", { message: old.id, body: "The heliotrope compass points south" });
  await expect(dialog.getByText("points south")).toBeVisible();
  await dialog.getByRole("button", { name: "Show" }).click();
  await expect(row(page, "heliotrope")).toBeFocused();
  await owner.run("chat.delete", { message: old.id });
  await expect(messages(page).getByText("heliotrope")).toHaveCount(0);
  await menu(page, "Search in this channel");
  await dialog.getByRole("textbox", { name: "Words" }).fill("heliotrope");
  await dialog.getByRole("button", { name: "Search" }).click();
  await expect(dialog.getByText("Nothing found.")).toBeVisible();

  const last = await owner.say(id, "Another heliotrope");
  await expect(async () => {
    await dialog.getByRole("button", { name: "Search" }).click();
    await expect(dialog.getByText("1 message")).toBeVisible({ timeout: 1_000 });
  }).toPass();
  await owner.run("chat.delete", { message: last.id });
  await expect(dialog.getByText("Nothing found.")).toBeVisible();

  // Nothing is left of the first page, and there are more.
  const empty = (route) => route.fulfill({ json: [] });
  await page.route("**/v2/query/chat.messages", empty, { times: 1 });
  await dialog.getByRole("textbox", { name: "Words" }).fill("filler");
  await dialog.getByRole("button", { name: "Search" }).click();
  await expect(dialog.getByText(/^The newest 50 messages/)).toBeVisible();
  await expect(dialog.getByRole("article")).toHaveCount(50);
});

test("an open search finds a message again that gets the words of the next search", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("again");
  const lamp = await owner.say(id, "The first lamp");
  const page = await owner.open(`/chat/${id}`);
  await expect(row(page, "The first lamp")).toBeVisible();
  await menu(page, "Search in this channel");
  const dialog = page.getByRole("dialog");
  const words = dialog.getByRole("textbox", { name: "Words" });
  await words.fill("lamp");
  await words.press("Enter");
  await expect(dialog.getByRole("article")).toContainText("The first lamp");
  await words.fill("kettle");
  await words.press("Enter");
  await expect(dialog.getByText("Nothing found.")).toBeVisible();
  await owner.run("chat.edit", { message: lamp.id, body: "The first kettle" });
  await expect(dialog.getByRole("article")).toContainText("The first kettle");
});

test("search finds what was changed and answered in a channel that isn't open", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("closed");
  const [plain, root] = [await owner.say(id, "Bring the lamp"), await owner.say(id, "Who drives?")];
  const page = await theo.open("/chat");
  const button = () => page.getByRole("button", { name: "Search messages" }).filter({ visible: true });
  const dialog = page.getByRole("dialog", { name: "Search messages" });
  const find = async (words, texts) => {
    await button().click();
    await dialog.getByRole("textbox", { name: "Words" }).fill(words);
    await page.keyboard.press("Enter");
    if (texts.length === 0) await expect(dialog.getByText("Nothing found.")).toBeVisible();
    // The other tests leave many channels, and reading all of them once takes longer than this.
    await expect(dialog.getByRole("article")).toHaveCount(texts.length, { timeout: 8_000 });
    for (const text of texts) await expect(dialog.getByRole("article").filter({ hasText: text })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  };
  await find("lamp", ["Bring the lamp"]);
  // Neither moves the last message of the channel.
  await owner.run("chat.edit", { message: plain.id, body: "Bring the lantern" });
  await owner.say(id, "The ranger does", { thread: root.id });
  await find("lantern", ["Bring the lantern"]);
  await find("ranger", ["The ranger does"]);
  await find("lamp", []);
});

test("the copy of a reply that is refused never reaches the channel", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("refused-copy");
  const root = await owner.say(id, "Shall we?");
  const page = await theo.open(`/chat/${id}/thread/${root.id}`);
  const thread = view(page).getByRole("region", { name: "Thread" });
  const reply = thread.getByRole("textbox", { name: /^Reply in the thread/ });
  await expect(reply).toBeVisible();
  await stage(theo.context, "outage", { on: true, only: "sync" });
  await reply.fill("Only with you");
  await thread.getByRole("checkbox", { name: "Also send to the channel" }).check();
  await reply.press("Enter");
  await owner.run("chat.delete", { message: root.id });
  await stage(theo.context, "outage", { on: false });
  await expect(view(page).getByRole("button", { name: "Try again" })).toBeVisible({ timeout: 30_000 });
  const { messages: held } = await owner.ask("chat.history", { channel: id, from: { type: "newest" } });
  expect(held.map((message) => message.body).filter(Boolean)).toEqual([]);
});

test("without the right to write there is no composer", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("news");
  const page = await theo.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  // Bit 12 is `SendMessages`.
  const deny = String(1 << 12);
  const target = { type: "role", id: "everyone" };
  const scope = { type: "channel", id };
  await owner.run("access.set_overrides", { scope, overrides: [{ target, allow: "0", deny }] });
  await expect(view(page).getByText("You can't write here.")).toBeVisible();
  await expect(composer(page)).toHaveCount(0);
  await owner.run("access.set_overrides", { scope, overrides: [] });
  await expect(composer(page)).toBeVisible();
  await owner.run("access.archive_channel", { channel: id, archived: true });
  await expect(view(page).getByText("This channel is archived.")).toBeVisible();
});

test("a new role counts in a conversation that is open already", async ({ owner, member }) => {
  const theo = await member("Theo Vale");
  const id = await owner.run("access.open_direct", { users: [theo.user] });
  await owner.say(id, "Bring the lamp");
  const page = await theo.open(`/chat/${id}`);
  const own = row(page, "Bring the lamp");
  const actions = page.getByRole("dialog");
  // Somebody else's message goes only with bit 19, `ManageMessages`.
  const remove = actions.getByRole("button", { name: "Delete", exact: true });
  await own.getByRole("button", { name: /^Actions for/ }).click();
  await expect(actions.getByRole("button", { name: "Reply", exact: true })).toBeVisible();
  await expect(remove).toHaveCount(0);
  const permissions = String(1 << 19);
  const role = await owner.run("access.create_role", { name: "tidier", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  await expect(remove).toBeVisible();
  await owner.run("access.unassign_role", { user: theo.user, role });
  await expect(remove).toHaveCount(0);
});

test("looks right with real messages", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("looks");
  await owner.say(id, "Packing list:\n```\npaper map\nwater filter\n```");
  const root = await theo.say(id, "Who has the *spare* batteries? See https://example.org/list.");
  await owner.say(id, "I do", { thread: root.id });
  await theo.run("chat.react", { message: root.id, emoji: "🎉", on: true });
  for (const theme of ["dark", "light"]) {
    const page = await owner.open(`/chat/${id}/thread/${root.id}`);
    await page.evaluate((theme) => localStorage.setItem("aulora.theme", theme), theme);
    await page.reload();
    await expect(view(page).getByRole("region", { name: "Thread" })).toContainText("I do");
    const fits = await page.evaluate(
      () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
    );
    expect(fits).toBe(true);
    await test.info().attach(`chat-${theme}${phone() ? "-phone" : ""}`, {
      body: await page.screenshot(),
      contentType: "image/png",
    });
    await page.close();
  }
});
