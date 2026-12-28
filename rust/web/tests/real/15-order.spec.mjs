// The order of the channels and their categories, folding them, and the menus
// of a right click.
import { composer, expect, phone, row, test, view, write } from "./people.mjs";

let count = 0;

/** Two categories with channels, in names that no other test has. */
const withList = test.extend({
  trails: async ({ owner }, use) => {
    const own = ++count;
    const names = Object.fromEntries(
      ["Trails", "Huts", "north", "south", "lodge"].map((name) => [name, `${name}-${own}`]),
    );
    const ids = {};
    for (const name of ["Trails", "Huts"]) {
      ids[name] = await owner.run("access.create_category", { name: names[name] });
    }
    for (const [name, category] of [
      ["north", "Trails"],
      ["south", "Trails"],
      ["lodge", "Huts"],
    ]) {
      ids[name] = await owner.run("access.create_channel", {
        kind: "text",
        name: names[name],
        category: ids[category],
        private: false,
        members: [],
      });
    }
    await use({ names, ids });
    for (const name of ["north", "south", "lodge"]) {
      await owner.run("access.archive_channel", { channel: ids[name], archived: true });
    }
    for (const name of ["Trails", "Huts"]) {
      await owner.run("access.delete_category", { category: ids[name] });
    }
  },
});

/** Beside every view of a wide page, and in the chat's home on a phone. */
const list = (page) => page.getByRole("navigation", { name: "Channels" });
const fold = (page, name) => list(page).getByRole("button", { name, exact: true });
const link = (page, name) => list(page).getByRole("link", { name: new RegExp(`^${name}(,|$)`) });
const held = (page, name) =>
  list(page).getByRole("list", { name, exact: true }).locator(".title").allTextContents();
const categories = async (page, { Trails, Huts }) =>
  (await list(page).getByRole("heading").allTextContents()).filter((name) =>
    [Trails, Huts].includes(name.trim()),
  );
const choose = async (page, thing, name) => {
  await thing.click({ button: "right" });
  await page.getByRole("menu").getByRole("menuitem", { name, exact: true }).click();
  await expect(page.getByRole("menu")).toHaveCount(0);
};

withList("two people see the order that one of them makes", async ({ owner, member, trails }) => {
  const { names } = trails;
  const theo = await member("Theo Park");
  const [mine, theirs] = [await owner.open("/chat"), await theo.open("/chat")];
  const both = async (expected) => {
    for (const page of [mine, theirs]) {
      for (const [category, channels] of Object.entries(expected)) {
        await expect
          .poll(() => held(page, names[category]))
          .toEqual(channels.map((name) => names[name]));
      }
    }
  };
  await both({ Trails: ["north", "south"], Huts: ["lodge"] });

  // With keys, and the focus goes along.
  const north = link(mine, names.north);
  await north.focus();
  await mine.keyboard.press("Alt+ArrowDown");
  await expect(mine.getByText(`${names.north}: ${names.Trails}, 2 of 2`)).toHaveCount(1);
  await expect(north).toBeFocused();
  await both({ Trails: ["south", "north"] });
  // Quickly, and on into the next category.
  await mine.keyboard.press("Alt+ArrowDown");
  await mine.keyboard.press("Alt+ArrowDown");
  await both({ Trails: ["south"], Huts: ["lodge", "north"] });
  await expect(north).toBeFocused();

  // With the menu.
  await choose(mine, north, "Move up");
  await both({ Huts: ["north", "lodge"] });
  await expect(north).toBeFocused();
  await choose(mine, fold(mine, names.Huts), "Move up");
  for (const page of [mine, theirs]) {
    await expect.poll(() => categories(page, names)).toEqual([names.Huts, names.Trails]);
  }
  await expect(fold(mine, names.Huts)).toBeFocused();

  // Someone without the right has no such keys and entries.
  await link(theirs, names.north).focus();
  await theirs.keyboard.press("Alt+ArrowDown");
  await link(theirs, names.north).click({ button: "right" });
  const menu = theirs.getByRole("menu", { name: names.north });
  await expect(menu.getByRole("menuitem", { name: "Copy link" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Move up" })).toHaveCount(0);
  await expect(menu.getByRole("menuitem", { name: "Channel settings" })).toHaveCount(0);
  await theirs.keyboard.press("Escape");
  await both({ Huts: ["north", "lodge"] });
});

withList("the administration has buttons for the order", async ({ owner, trails }) => {
  const { names } = trails;
  const page = await owner.open("/admin/channels");
  const up = view(page).getByRole("button", { name: `Move ${names.Huts} up` });
  await up.click();
  await expect(up).toBeFocused();
  const rows = view(page).getByRole("listitem").filter({ hasText: /^(Trails|Huts)-/ });
  const order = async () => {
    const all = await rows.locator("span").allTextContents();
    return all.filter((name) => [names.Trails, names.Huts].includes(name));
  };
  await expect.poll(order).toEqual([names.Huts, names.Trails]);
  await view(page).getByRole("button", { name: `Change ${names.Huts}` }).click();
  const dialog = page.getByRole("dialog");
  const name = dialog.getByRole("textbox", { name: "Name" });
  await expect(name).toHaveValue(names.Huts);
  await name.fill(`${names.Huts} above`);
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    view(page).getByRole("button", { name: `Change ${names.Huts} above` }),
  ).toBeVisible();
});

withList("channels and categories are dragged", async ({ owner, trails }) => {
  test.skip(phone(), "A finger scrolls the list there.");
  const { names } = trails;
  const page = await owner.open("/chat");
  const point = async (thing, part) => {
    const { x, y, width, height } = await thing.boundingBox();
    return [x + width / 3, y + height * part];
  };
  const drag = async (from, to, part) => {
    // In the middle, because a list scrolls when something is held at its edge.
    await fold(page, names.Huts).evaluate((one) => one.scrollIntoView({ block: "center" }));
    await page.mouse.move(...(await point(from, 0.5)));
    await page.mouse.down();
    await page.mouse.move(...(await point(to, part)), { steps: 8 });
  };
  const before = page.url();
  await drag(link(page, names.north), link(page, names.lodge), 0.2);
  await expect(list(page).locator("li.drop-before")).toContainText(names.lodge);
  await page.mouse.up();
  await expect.poll(() => held(page, names.Huts)).toEqual([names.north, names.lodge]);
  // Letting go isn't a click.
  expect(page.url()).toBe(before);
  // Escape gives it up.
  await drag(link(page, names.south), link(page, names.lodge), 0.9);
  await expect(list(page).locator(".drop-end")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await page.mouse.up();
  expect(await held(page, names.Trails)).toEqual([names.south]);

  await drag(fold(page, names.Huts), fold(page, names.Trails), 0.1);
  await page.mouse.up();
  await expect.poll(() => categories(page, names)).toEqual([names.Huts, names.Trails]);
  await expect(fold(page, names.Huts)).toHaveAttribute("aria-expanded", "true");
  // After a while only the server's own order is left.
  await page.waitForTimeout(3_500);
  expect(await categories(page, names)).toEqual([names.Huts, names.Trails]);
  expect(await held(page, names.Huts)).toEqual([names.north, names.lodge]);
});

withList("a folded category stays folded and shows what waits", async ({
  owner,
  member,
  trails,
}) => {
  const { names, ids } = trails;
  const theo = await member("Theo Park");
  const page = await owner.open("/chat");
  await fold(page, names.Trails).click();
  await expect(link(page, names.north)).toHaveCount(0);
  await expect(link(page, names.lodge)).toBeVisible();
  await page.reload();
  await expect(fold(page, names.Trails)).toHaveAttribute("aria-expanded", "false");
  await expect(fold(page, names.Huts)).toHaveAttribute("aria-expanded", "true");
  await expect(link(page, names.north)).toHaveCount(0);
  await theo.say(ids.north, "The bridge is out");
  const waiting = list(page).getByRole("link", { name: `${names.north}, 1 unread message` });
  await expect(waiting).toBeVisible();
  // It doesn't have to be opened for this.
  await choose(page, waiting, "Mark as read");
  await expect(link(page, names.north)).toHaveCount(0);
});

withList("the menus do what the dialogs do", async ({ owner, trails }) => {
  const { names, ids } = trails;
  const page = await owner.open(`/chat/${ids.north}`);
  // Not on the quote above it: a link keeps the browser's own menu.
  const words = (text) => row(page, text).last().locator(".text");
  await write(page, "Bring a rope");
  await choose(page, words("Bring a rope"), "Reply");
  await expect(composer(page)).toBeFocused();
  await write(page, "And a lamp");
  await choose(page, words("And a lamp"), "Delete");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(view(page).getByText("Message deleted").last()).toBeVisible();
  if (phone()) await page.goto("/chat");
  await choose(page, link(page, names.south), "Channel settings");
  await expect(dialog.getByRole("textbox", { name: "Name" })).toHaveValue(names.south);
  await dialog.getByRole("button", { name: "Close" }).click();
  await choose(page, fold(page, names.Huts), "New channel here");
  await expect(dialog.getByRole("combobox", { name: "Category" })).toHaveValue(ids.Huts);
});

test("a card has a menu on its board", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: "Menus" });
  for (const title of ["Mend the gate", "Cut the hedge"]) {
    await owner.run("board.create_card", { board, column: "todo", title });
  }
  const page = await owner.open(`/board/${board}`);
  const card = (title) => view(page).getByRole("link", { name: title, exact: true });
  await choose(page, card("Mend the gate"), "Archive");
  await expect(card("Mend the gate")).toHaveCount(0);
  await choose(page, card("Cut the hedge"), "Move");
  await expect(page.getByRole("dialog", { name: "Move Cut the hedge" })).toBeVisible();
  await page.keyboard.press("Escape");
  await choose(page, card("Cut the hedge"), "Delete");
  await page.getByRole("dialog").getByRole("button", { name: "Delete the card" }).click();
  await expect(card("Cut the hedge")).toHaveCount(0);
  await owner.run("board.delete", { board });
});
