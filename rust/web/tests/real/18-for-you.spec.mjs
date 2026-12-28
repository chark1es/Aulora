// For you: what waits for someone, the same in every browser, and the way to each of it.
import { OWNER, PASSWORD, Person, expect, heading, menu, row, test, view } from "./people.mjs";

const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const part = (page, name) => view(page).getByRole("region", { name, exact: true });
const entry = (page, name, text) =>
  part(page, name).getByRole("listitem").filter({ hasText: text });

/** A new board with one card. */
async function withCard(owner, title) {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: "Trail work" });
  const card = await owner.run("board.create_card", { board, column: "todo", title });
  return { board, card };
}

/** Someone who may see boards and write there. */
async function worker(owner, member) {
  const theo = await member("Theo Park");
  const permissions = String((1n << 30n) | (1n << 31n) | (1n << 32n));
  const role = await owner.run("access.create_role", { name: "Trail crew", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  return theo;
}

test("what was seen in one browser is seen in the other", async ({
  owner,
  member,
  browser,
  contextOptions,
}) => {
  const title = `Repair the bridge ${Date.now().toString(36)}`;
  const { board, card } = await withCard(owner, title);
  const theo = await worker(owner, member);
  const page = await owner.open("/for-you");
  await expect(heading(page)).toHaveText("For you");
  const second = new Person(await browser.newContext(contextOptions));
  await second.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
  const other = await second.open("/for-you");

  // It comes while the page is open.
  await theo.run("board.add_comment", { card, body: "@Mira?", mentions: [owner.user] });
  for (const one of [page, other]) {
    await expect(entry(one, "New", title)).toHaveCount(1);
    await expect(entry(one, "New", title)).toContainText("Theo Park mentioned you on a card");
  }
  await expect(rail(page).getByRole("link", { name: /^For you, \d+ for you$/ })).toBeVisible();

  const seen = entry(page, "New", title).getByRole("button", { name: "Mark as seen" });
  await seen.focus();
  await page.keyboard.press("Enter");
  for (const one of [page, other]) {
    await expect(entry(one, "Earlier", title)).toHaveCount(1);
    await expect(entry(one, "New", title)).toHaveCount(0);
  }
  // The keyboard went along with the entry, and leads to the card.
  const link = entry(page, "Earlier", title).getByRole("link");
  await expect(link).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/board/${board}/card/${card}$`));
  await second.context.close();
  await owner.run("board.delete", { board });
});

test("a mention waits until its channel was read", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const channel = await newChannel("waiting");
  await theo.run("access.join_channel", { channel });
  const page = await owner.open("/for-you");
  await expect(heading(page)).toHaveText("For you");
  const words = "please bring the long rope";
  const mentions = { users: [owner.user] };
  await theo.say(channel, `@${OWNER.name} ${words}`, { mentions });
  await expect(entry(page, "New", words)).toContainText("Theo Park in #waiting");
  await entry(page, "New", words).getByRole("link").click();
  await expect(heading(page)).toHaveText(/^waiting/);
  await expect(row(page, words)).toBeVisible();
  // It counts as read after half a second on the screen, and not for whoever leaves before that.
  const counts = () => owner.ask("chat.unread", { channels: [channel] });
  await expect.poll(async () => (await counts())[0].mentions).toBe(0);
  await rail(page).getByRole("link", { name: /^For you/ }).click();
  await expect(heading(page)).toHaveText("For you");
  await expect(view(page).getByText(words)).toHaveCount(0);
});

test("a reply is announced to whoever wants everything of its channel", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const channel = await newChannel("everything");
  await theo.run("access.join_channel", { channel });
  // Whoever makes a channel is in it, and here it is about somebody who isn't.
  await owner.run("access.leave_channel", { channel });
  const page = await owner.open(`/chat/${channel}`);
  await menu(page, "Notifications");
  const dialog = page.getByRole("dialog");
  const level = dialog.getByLabel("Notify me about");
  await expect(level).toHaveAccessibleDescription(/^All messages: You join this channel with it\. /);
  await level.selectOption({ label: "All messages" });
  await expect(dialog.getByText(/Not saved yet/)).toHaveCount(0);
  // They are in it now, so there is nothing more to say.
  await expect(level).toHaveAccessibleDescription(
    "What is meant for you: Mentions, conversations and calls.",
  );
  await dialog.getByRole("button", { name: "Close" }).click();
  const root = await theo.say(channel, "Who has the key?");
  await expect(row(page, "Who has the key?")).toBeVisible();
  await rail(page).getByRole("link", { name: /^For you/ }).click();
  await expect(heading(page)).toHaveText("For you");
  await theo.say(channel, "I found it myself", { thread: root.id });
  const cards = page.getByRole("list", { name: "Notifications" }).getByRole("listitem");
  await expect(cards.filter({ hasText: "I found it myself" })).toHaveCount(1);
});
