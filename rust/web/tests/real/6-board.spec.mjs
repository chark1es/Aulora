// Boards, with two people who work on them at the same time.
import { expect, heading, phone, stage, test, view } from "./people.mjs";

const column = (page, name) => view(page).getByRole("region", { name: new RegExp(`^${name}`) });
const titles = (page, name) =>
  column(page, name)
    .locator("[data-card] > a")
    .allTextContents()
    .then((all) => all.map((text) => text.trim()));
const card = (page, title) =>
  view(page)
    .locator("[data-card]")
    .filter({ has: page.getByRole("link", { name: title, exact: true }) });
const move = (page, title) =>
  view(page).getByRole("button", { name: `Move ${title}`, exact: true });

/** A board with three cards in its first column, "To do". */
const withBoard = test.extend({
  trail: async ({ owner }, use) => {
    await owner.run("access.set_addon", { addon: "kanban", enabled: true });
    const id = await owner.run("board.create", { name: "Trail work" });
    const cards = {};
    for (const title of ["Buy tar", "Repair the roof", "Paint the signs"]) {
      cards[title] = await owner.run("board.create_card", { board: id, column: "todo", title });
    }
    await use({ id, cards });
    await owner.run("board.delete", { board: id });
  },
});

/** Theo may see boards and move cards. */
async function worker(owner, member) {
  const theo = await member("Theo Park");
  const permissions = String((1n << 30n) | (1n << 31n) | (1n << 32n));
  const role = await owner.run("access.create_role", { name: "Trail crew", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  return theo;
}

withBoard("a board is made, found and filled", async ({ owner, trail }) => {
  expect(trail.id).toBeTruthy();
  const page = await owner.open("/board");
  await expect(heading(page)).toHaveText("Boards");
  await expect(view(page).getByRole("link", { name: "Trail work" })).toBeVisible();
  await view(page).getByRole("button", { name: "New board" }).click();
  await page.getByRole("dialog").getByRole("textbox", { name: "Name" }).fill("Winter");
  await page.getByRole("dialog").getByRole("button", { name: "Create" }).click();
  await expect(heading(page)).toHaveText("Winter");
  await column(page, "Backlog").getByRole("button", { name: "Add a card" }).click();
  await page.keyboard.type("Order salt");
  await page.keyboard.press("Enter");
  await expect(card(page, "Order salt")).toBeVisible();
  // The field is ready for the next one.
  await page.keyboard.type("Check the plough");
  await page.keyboard.press("Enter");
  await expect.poll(() => titles(page, "Backlog")).toEqual(["Order salt", "Check the plough"]);
});

withBoard("two people move cards at the same time", async ({ owner, member, trail }) => {
  const theo = await worker(owner, member);
  const [mine, theirs] = [
    await owner.open(`/board/${trail.id}`),
    await theo.open(`/board/${trail.id}`),
  ];
  const all = ["Buy tar", "Repair the roof", "Paint the signs"];
  for (const page of [mine, theirs]) await expect.poll(() => titles(page, "To do")).toEqual(all);
  // With keys, and the focus stays on the card.
  await move(mine, "Buy tar").focus();
  await mine.keyboard.press("ArrowRight");
  await expect(move(mine, "Buy tar")).toBeFocused();
  await expect(mine.getByText("Buy tar: In progress, 1 of 1")).toHaveCount(1);
  await expect.poll(() => titles(theirs, "In progress")).toEqual(["Buy tar"]);
  // With the menu.
  await move(theirs, "Paint the signs").click();
  const dialog = theirs.getByRole("dialog");
  await dialog.getByRole("button", { name: "Up", exact: true }).click();
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(move(theirs, "Paint the signs")).toBeFocused();
  for (const page of [mine, theirs]) {
    await expect.poll(() => titles(page, "To do")).toEqual(["Paint the signs", "Repair the roof"]);
  }
});

withBoard("a card is dragged, and a click opens it", async ({ owner, trail }) => {
  test.skip(phone(), "One column fills the page there.");
  const page = await owner.open(`/board/${trail.id}`);
  const from = await card(page, "Paint the signs").boundingBox();
  const to = await card(page, "Buy tar").boundingBox();
  const middle = ({ x, y, width, height }) => [x + width / 3, y + height / 2];
  await page.mouse.move(...middle(from));
  await page.mouse.down();
  await page.mouse.move(to.x + to.width / 3, to.y + 2, { steps: 8 });
  await expect(card(page, "Buy tar")).toHaveClass(/drop-before/);
  await page.mouse.up();
  const sorted = ["Paint the signs", "Buy tar", "Repair the roof"];
  await expect.poll(() => titles(page, "To do")).toEqual(sorted);
  // Escape gives it up.
  const again = await card(page, "Repair the roof").boundingBox();
  await page.mouse.move(...middle(again));
  await page.mouse.down();
  const done = await column(page, "Done").boundingBox();
  await page.mouse.move(done.x + 40, done.y + 80, { steps: 8 });
  await expect(column(page, "Done")).toHaveClass(/drop-end/);
  await page.keyboard.press("Escape");
  await page.mouse.up();
  expect(await titles(page, "Done")).toEqual([]);
  // Nothing of that was a click. This is one.
  await expect(page).toHaveURL(new RegExp(`/board/${trail.id}$`));
  await card(page, "Repair the roof").getByRole("link").click();
  await expect(page).toHaveURL(new RegExp(`/card/${trail.cards["Repair the roof"]}$`));
  await page.reload();
  await expect.poll(() => titles(page, "To do")).toEqual(sorted);
});

withBoard("a full column says so, and a lost right takes the moves away", async ({
  owner,
  member,
  trail,
}) => {
  const columns = [
    { id: "todo", name: "To do" },
    { id: "progress", name: "In progress", wipLimit: 1 },
    { id: "done", name: "Done" },
  ];
  await owner.run("board.update", { board: trail.id, revision: 0, columns });
  const theo = await worker(owner, member);
  const page = await theo.open(`/board/${trail.id}`);
  await expect(column(page, "In progress")).toContainText("0 of at most 1");
  await move(page, "Buy tar").click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "In progress" }).click();
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect.poll(() => titles(page, "In progress")).toEqual(["Buy tar"]);
  await move(page, "Repair the roof").click();
  await expect(dialog.getByRole("button", { name: "In progress (full)" })).toHaveAttribute(
    "aria-disabled",
    "true",
  );
  await dialog.getByRole("button", { name: "Close" }).click();
  await owner.run("access.set_addon", { addon: "kanban", enabled: false });
  await expect(heading(page)).toHaveText("Not available");
  await expect(page.getByText("Repair the roof")).toHaveCount(0);
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
});

withBoard("a refused move goes back", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  await expect(move(page, "Buy tar")).toBeVisible();
  // The page doesn't hear that the card is gone.
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await owner.run("board.archive_card", { card: trail.cards["Buy tar"], archived: true });
  await move(page, "Buy tar").focus();
  await page.keyboard.press("ArrowDown");
  await expect
    .poll(() => titles(page, "To do"))
    .toEqual(["Repair the roof", "Buy tar", "Paint the signs"]);
  await stage(owner.context, "outage", { on: false });
  await expect.poll(() => titles(page, "To do")).toEqual(["Repair the roof", "Paint the signs"]);
});
