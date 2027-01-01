// Boards, with two people who work on them at the same time.
import { expect, heading, only, phone, stage, test, view } from "./people.mjs";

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
  /** Takes the right with this bit from every member until the test ends. */
  forbid: async ({ owner }, use) => {
    const change = (permissions) =>
      owner.run("access.set_role_permissions", { role: "everyone", permissions });
    let before;
    await use(async (bit, member) => {
      // Someone without a role of their own has what everyone has.
      const scope = { type: "workspace" };
      before = (await member.ask("access.explain", { scope })).permissions;
      await change(String(BigInt(before) & ~(1n << bit)));
    });
    if (before) await change(before);
  },
});

/** Someone who may see boards and change cards. */
async function worker(owner, member, name = "Theo Park") {
  const theo = await member(name);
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

withBoard("a new card stays in sight until the server has it", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  const own = column(page, "Backlog");
  const field = own.getByRole("textbox", { name: "Title of the new card" });
  const coming = own.getByRole("list", { name: "Cards on their way" });
  await own.getByRole("button", { name: "Add a card" }).click();
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  for (const title of ["Sweep the hut", "Oil the hinges"]) {
    await field.fill(title);
    await field.press("Enter");
    // It leaves the field at once, so the next one can't be glued to it.
    await expect(field).toHaveValue("");
    await expect(coming).toContainText(title);
  }
  await expect(coming.getByText("Adding…")).toHaveCount(2);
  await stage(owner.context, "outage", { on: false });
  await expect.poll(() => titles(page, "Backlog")).toEqual(["Sweep the hut", "Oil the hinges"]);
  await expect(coming).toHaveCount(0);
  // One that is refused comes back with the reason.
  const long = "x".repeat(201);
  await field.fill(long);
  await field.press("Enter");
  await expect(own.getByRole("alert")).toContainText("title");
  await expect(field).toHaveValue(long);
  expect(await titles(page, "Backlog")).toEqual(["Sweep the hut", "Oil the hinges"]);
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

withBoard("quick keys lose nothing", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  // The focus goes along with the card, so the second key moves it on.
  await move(page, "Buy tar").focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => titles(page, "Done")).toEqual(["Buy tar"]);
  await expect(move(page, "Buy tar")).toBeFocused();
  // A dialog takes the keys right after the click that opens it.
  await page.goto("/board");
  await view(page).getByRole("button", { name: "New board" }).click();
  await page.keyboard.type("Spring");
  await page.keyboard.press("Enter");
  await expect(heading(page)).toHaveText("Spring");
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

withBoard("the list of boards follows what somebody may see", async ({
  owner,
  member,
  trail,
  forbid,
}) => {
  expect(trail.id).toBeTruthy();
  const theo = await member("Theo Park");
  // Bit 30 is `ViewKanban`.
  await forbid(30n, theo);
  const page = await theo.open("/board");
  const none = view(page).getByText("You can't see any boards.");
  const board = view(page).getByRole("link", { name: "Trail work" });
  await expect(none).toBeVisible();
  const permissions = String(1n << 30n);
  const role = await owner.run("access.create_role", { name: "Trail guests", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  await expect(board).toBeVisible();
  await expect(none).toHaveCount(0);
  await owner.run("access.delete_role", { role });
  await expect(none).toBeVisible();
  await expect(board).toHaveCount(0);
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

const sheet = (page, title) => view(page).getByRole("region", { name: title, exact: true });
const press = (within, name) => within.getByRole("button", { name, exact: true }).click();
const ask = async (person, card) => person.ask("board.card", { card });

withBoard("a card is filled in, and everyone sees it at once", async ({ owner, member, trail }) => {
  const theo = await worker(owner, member);
  const [mine, theirs] = [
    await owner.open(`/board/${trail.id}`),
    await theo.open(`/board/${trail.id}/card/${trail.cards["Repair the roof"]}`),
  ];
  await card(mine, "Repair the roof").getByRole("link").click();
  const [own, other] = [mine, theirs].map((page) => sheet(page, "Repair the roof"));
  await expect(own.getByRole("heading", { level: 2 })).toBeFocused();

  await press(own, "Edit the description");
  const words = own.getByRole("textbox", { name: "Description, with Markdown" });
  await expect(words).toBeFocused();
  await words.fill("# Before\n\nBring **tar** and:\n\n- [ ] gloves\n- [x] a ladder");
  await press(own, "Save");
  await expect(other.getByRole("heading", { name: "Before", level: 4 })).toBeVisible();
  await expect(other.locator("strong", { hasText: "tar" })).toBeVisible();
  // A box in the text is ticked without editing it.
  await other.getByRole("checkbox", { name: "gloves" }).click();
  await expect(own.getByRole("checkbox", { name: "gloves" })).toBeChecked();
  expect((await ask(owner, trail.cards["Repair the roof"])).notes).toContain("- [x] gloves");

  const item = own.getByRole("textbox", { name: "Add to the checklist" });
  for (const text of ["Clear the gutter", "Measure"]) {
    await item.fill(text);
    await item.press("Enter");
  }
  await expect(other.getByRole("checkbox", { name: "Measure" })).toBeVisible();
  // Two at once: neither takes the other's back.
  await Promise.all([
    own.getByRole("checkbox", { name: "Clear the gutter" }).click(),
    other.getByRole("checkbox", { name: "Measure" }).click(),
  ]);
  for (const one of [own, other]) await expect(one.getByText("2 of 2 done")).toBeVisible();
  await own.getByRole("button", { name: "Actions for Measure" }).click();
  await press(mine.getByRole("dialog"), "Up");
  await press(mine.getByRole("dialog"), "Close");
  await expect
    .poll(async () => (await ask(owner, trail.cards["Repair the roof"])).checklist.map((i) => i.text))
    .toEqual(["Measure", "Clear the gutter"]);

  await own.getByLabel("Priority").selectOption("high");
  // The same day for everyone, wherever they are.
  await own.getByLabel("Due").fill("2030-03-31");
  await own.getByLabel("Estimate in minutes").fill("90");
  await own.getByLabel("Estimate in minutes").press("Tab");
  await press(other, "Take this card");
  await expect(own.getByRole("link", { name: "Theo Park" })).toBeVisible();
  await expect
    .poll(async () => {
      const { summary } = await ask(owner, trail.cards["Repair the roof"]);
      return [summary.priority, summary.dueAt, summary.estimateMinutes, summary.assignees];
    })
    .toEqual(["high", Date.parse("2030-03-31T23:59:59Z"), 90, [theo.user]]);

  await press(own, "Rename");
  await own.getByRole("textbox", { name: "Title" }).fill("Mend the roof");
  await press(own, "Save");
  await expect(sheet(theirs, "Mend the roof")).toBeVisible();
  await sheet(mine, "Mend the roof").getByRole("button", { name: "Close card" }).click();
  await expect(mine).toHaveURL(new RegExp(`/board/${trail.id}$`));
  await expect(card(mine, "Mend the roof").getByRole("link")).toBeFocused();
  await expect(card(mine, "Mend the roof")).toContainText("Theo Park");
});

withBoard("two people write the same description, and nothing is lost", async ({
  owner,
  member,
  trail,
}) => {
  const theo = await worker(owner, member);
  const id = trail.cards["Buy tar"];
  const [mine, theirs] = [
    await owner.open(`/board/${trail.id}/card/${id}`),
    await theo.open(`/board/${trail.id}/card/${id}`),
  ];
  const [own, other] = [mine, theirs].map((page) => sheet(page, "Buy tar"));
  const words = (one) => one.getByRole("textbox", { name: "Description, with Markdown" });
  for (const one of [own, other]) await press(one, "Edit the description");
  await words(own).fill("Two buckets");
  await words(other).fill("Three buckets");
  await press(own, "Save");
  await expect(other.getByText("This is theirs:", { exact: false })).toBeVisible();
  await expect(other.getByText("Two buckets")).toBeVisible();
  await expect(words(other)).toHaveValue("Three buckets");
  // It is still there after the page was closed.
  await theirs.reload();
  await expect(words(other)).toHaveValue("Three buckets");
  await expect(other.getByText("Two buckets")).toBeVisible();
  expect((await ask(owner, id)).notes).toBe("Two buckets");
  await press(other, "Replace it with mine");
  await expect(own.getByText("Three buckets")).toBeVisible();
  await expect(words(other)).toHaveCount(0);
  expect((await ask(owner, id)).notes).toBe("Three buckets");
  await theirs.reload();
  await expect(other.getByText("Three buckets")).toBeVisible();
  await expect(words(other)).toHaveCount(0);
});

withBoard("comments call people, and are changed and deleted", async ({ owner, member, trail }) => {
  const ines = await worker(owner, member, "Ines Falk");
  // Two accounts with one name, and nothing public tells them apart.
  for (let i = 0; i < 2; i++) await member("Kim Ray");
  const id = trail.cards["Paint the signs"];
  const [mine, theirs] = [
    await owner.open(`/board/${trail.id}/card/${id}`),
    await ines.open(`/board/${trail.id}/card/${id}`),
  ];
  const [own, other] = [mine, theirs].map((page) => sheet(page, "Paint the signs"));
  const field = own.getByRole("textbox", { name: "Comment on this card" });
  const offered = own.getByRole("listbox", { name: "Suggestions" }).getByRole("option");
  await field.pressSequentially("@Kim");
  await expect(offered).toHaveText("Kim Ray 2 people with this name");
  await field.fill("");
  await field.pressSequentially("Which color, @Ines");
  await expect(offered).toHaveText("Ines Falk person");
  await field.press("Enter");
  await expect(field).toHaveValue("Which color, @Ines Falk ");
  await field.press("Enter");
  await expect(other.getByRole("list", { name: "Comments" })).toContainText("Which color, @Ines Falk");
  await expect(field).toHaveValue("");
  // Only one's own can be changed.
  await expect(other.getByRole("button", { name: /^Edit the comment/ })).toHaveCount(0);
  await own.getByRole("button", { name: /^Edit the comment/ }).click();
  const dialog = mine.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Comment" }).fill("Which green?");
  await press(dialog, "Save");
  await expect(other.getByText("Which green?")).toBeVisible();
  await expect(other.getByText("edited", { exact: true })).toBeVisible();
  // Another device changes the same comment while this one is being written.
  await own.getByRole("button", { name: /^Edit the comment/ }).click();
  const again = dialog.getByRole("textbox", { name: "Comment" });
  await again.fill("Which red?");
  const [{ id: comment, revision }] = (await owner.ask("board.comments", { card: id })).comments;
  const elsewhere = { comment, revision, body: "Which blue?" };
  await owner.run("board.edit_comment", elsewhere);
  await expect(dialog.getByText("Which blue?")).toBeVisible();
  await expect(again).toHaveValue("Which red?");
  await expect(owner.run("board.edit_comment", elsewhere)).rejects.toThrow();
  await press(dialog, "Replace it with mine");
  await expect(dialog).toHaveCount(0);
  await expect(other.getByText("Which red?")).toBeVisible();
  await own.getByRole("button", { name: /^Delete the comment/ }).click();
  await press(dialog, "Delete");
  await expect(other.getByText("Which red?")).toHaveCount(0);
  await expect(other.getByText("No comments yet.")).toBeVisible();

  // Whoever chooses one of them for the card sees which is which.
  await press(own, "Choose people");
  await dialog.getByRole("textbox", { name: "Find by name" }).fill("Kim");
  await expect(dialog.getByRole("checkbox", { name: /^Kim Ray \(here since / })).toHaveCount(2);
  await press(dialog, "Close");

  // A deleted card says so, and takes what was written about it along.
  await field.fill("half a thought");
  await other.getByRole("textbox", { name: "Comment on this card" }).fill("mine too");
  await press(own, "Delete");
  await press(dialog, "Delete the card");
  await expect(mine).toHaveURL(new RegExp(`/board/${trail.id}$`));
  await expect(view(theirs).getByText(/^This card was deleted/)).toBeVisible();
  await expect(card(theirs, "Paint the signs")).toHaveCount(0);
});

withBoard("whoever chooses people for a card sees what others change", async ({
  owner,
  member,
  trail,
}) => {
  const name = only("Theo Park");
  const theo = await worker(owner, member, name);
  const id = trail.cards["Buy tar"];
  const now = async () => (await ask(owner, id)).summary;
  const has = async (assignees) =>
    owner.run("board.update_card", { card: id, revision: (await now()).revision, assignees });
  await has([theo.user]);
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  await press(sheet(page, "Buy tar"), "Choose people");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Find by name" }).fill(name);
  const box = dialog.getByRole("checkbox", { name });
  await expect(box).toBeChecked();
  await has([]);
  await expect(box).not.toBeChecked();
  await has([theo.user]);
  await expect(box).toBeChecked();
  // What others have done isn't sent once more, and a click is.
  await box.click();
  await expect.poll(async () => (await now()).assignees).toEqual([]);
  await expect(box).not.toBeChecked();
});

withBoard("what is typed after a save stays when the answer comes", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  await owner.run("board.add_comment", { card: id, body: "Which color?", mentions: [] });
  const comment = async () => (await owner.ask("board.comments", { card: id })).comments[0].body;
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const dialog = page.getByRole("dialog");
  const field = dialog.getByRole("textbox", { name: "Comment" });
  const edit = own.getByRole("button", { name: /^Edit the comment/ });
  await edit.click();
  await field.fill("Which green?");
  await stage(owner.context, "slow", { ms: 2_000 });
  await press(dialog, "Save");
  await field.fill("Which green or blue?");
  await expect.poll(comment, { timeout: 15_000 }).toBe("Which green?");
  await expect(dialog.getByText(/^The comment is saved\./)).toBeVisible();
  await expect(field).toHaveValue("Which green or blue?");
  await press(dialog, "Save");
  await expect(dialog).toHaveCount(0, { timeout: 15_000 });
  expect(await comment()).toBe("Which green or blue?");
  // The dialog can be closed before the answer. Then the draft has the newer words.
  await edit.click();
  await field.fill("Which red?");
  await press(dialog, "Save");
  await field.fill("Which red or white?");
  await press(dialog, "Close");
  await expect.poll(comment, { timeout: 15_000 }).toBe("Which red?");
  await expect(own.getByText("Which red?", { exact: true })).toBeVisible();
  await edit.click();
  await expect(field).toHaveValue("Which red or white?");
  await press(dialog, "Discard my changes");
  await expect(field).toHaveValue("Which red?");
  await press(dialog, "Close");

  // The same with the title. The sheet has the name of the card, so it is found by its place.
  const open = view(page).locator("section.sheet");
  const title = open.getByRole("textbox", { name: "Title", exact: true });
  const named = async () => (await ask(owner, id)).summary.title;
  await press(open, "Rename");
  await title.fill("Buy black tar");
  await press(open, "Save");
  await title.fill("Buy much black tar");
  await expect.poll(named, { timeout: 15_000 }).toBe("Buy black tar");
  await expect(open.getByText(/^That is saved\./)).toBeVisible();
  await expect(title).toHaveValue("Buy much black tar");
  await press(open, "Save");
  await expect(title).toHaveCount(0, { timeout: 15_000 });
  expect(await named()).toBe("Buy much black tar");
  await stage(owner.context, "slow");
});

withBoard("a column keeps what is typed after its name was saved", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  await press(view(page), "Board settings");
  const dialog = page.getByRole("dialog");
  const own = dialog.getByRole("listitem").filter({ hasText: "To do" });
  await own.locator("summary").click();
  // The row has another name in a moment, and stays the same one.
  const place = dialog.locator("details[open]");
  const name = place.getByRole("textbox", { name: "Name of the column" });
  await name.fill("Soon");
  await stage(owner.context, "slow", { ms: 2_000 });
  await press(place, "Save column");
  await name.fill("Very soon");
  await expect(place.locator("summary")).toHaveText("Soon", { timeout: 15_000 });
  await expect(name).toHaveValue("Very soon");
  await stage(owner.context, "slow");
});

withBoard("a board gets its columns, labels and members", async ({ owner, member, trail }) => {
  const theo = await worker(owner, member);
  const [page, theirs] = [
    await owner.open(`/board/${trail.id}`),
    await theo.open(`/board/${trail.id}`),
  ];
  await expect(view(theirs).getByRole("button", { name: "Board settings" })).toHaveCount(0);
  await press(view(page), "Board settings");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name of the board" }).fill("Winter trails");
  await press(dialog, "Save");
  await expect(heading(theirs)).toHaveText("Winter trails");
  // One after the other, faster than the page can hear of each.
  const added = dialog.getByRole("textbox", { name: "New column" });
  await added.fill("Waiting");
  await added.press("Enter");
  await expect(added).toHaveValue("");
  const label = dialog.getByRole("textbox", { name: "New label", exact: true });
  await label.fill("wet");
  await label.press("Enter");
  await expect(label).toHaveValue("");
  await expect(column(theirs, "Waiting")).toBeVisible();
  const own = dialog.getByRole("listitem").filter({ hasText: "To do" });
  await own.locator("summary").click();
  await own.getByRole("spinbutton", { name: /^Cards at most/ }).fill("3");
  await press(own, "Save column");
  await expect(column(theirs, "To do")).toContainText("3 of at most 3");
  await dialog.getByRole("checkbox", { name: /^Private/ }).check();
  await press(dialog, "Save who can see it");
  await expect(heading(theirs)).toHaveText("Not available");
  await expect(theirs.getByText("Buy tar")).toHaveCount(0);
  await press(dialog, "Close");

  await card(page, "Buy tar").getByRole("link").click();
  await press(sheet(page, "Buy tar"), "Choose labels");
  await page.getByRole("dialog").getByRole("checkbox", { name: "wet" }).check();
  await press(page.getByRole("dialog"), "Close");
  await expect(sheet(page, "Buy tar").getByRole("list", { name: "Labels" })).toContainText("wet");
});

withBoard("two managers of a board don't undo each other", async ({ owner, member, trail }) => {
  const [removed, added] = [only("Theo Park"), only("Ivy Quill")];
  const [theo, nora, ivy] = [
    await member(removed),
    await member("Nora Finch"),
    await member(added),
  ];
  const board = trail.id;
  // A board comes only on its stream, so this hears what the page hears.
  let shown = { revision: 0 };
  /** What the other manager does, over the board as it is. */
  const elsewhere = (name, args) =>
    owner.run(`board.${name}`, { board, revision: shown.revision, ...args });
  const page = await owner.context.newPage();
  page.on("websocket", (socket) =>
    socket.on("framereceived", ({ payload }) => {
      const read = (one) => {
        if (one?.id === board && Array.isArray(one.members)) shown = one;
        else if (one && typeof one === "object") Object.values(one).forEach(read);
      };
      read(JSON.parse(String(payload)));
    }),
  );
  await page.goto(`/board/${board}`);
  await expect(heading(page)).toHaveText("Trail work");
  await elsewhere("share", { private: true, members: [theo.user, nora.user] });
  await expect.poll(() => shown.members?.length).toBe(2);
  await press(view(page), "Board settings");
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("checkbox", { name: /^Private.*whoever manages boards/ })).toBeChecked();
  const find = dialog.getByRole("textbox", { name: "Find by name" });
  await find.fill(removed);
  await expect(dialog.getByRole("checkbox", { name: removed })).toBeChecked();

  // One adds Ivy while the other takes Theo off.
  await find.fill(added);
  await dialog.getByRole("checkbox", { name: added }).check();
  await elsewhere("share", { private: true, members: [nora.user] });
  await expect(dialog.getByText(/^Somebody else has changed this meanwhile/)).toBeVisible();
  await press(dialog, "Save who can see it");
  await expect.poll(() => [...shown.members].sort()).toEqual([nora.user, ivy.user].sort());

  // One changes the name while the other writes what it is for.
  const [name, about] = ["Name of the board", "What it is for"].map((label) =>
    dialog.getByRole("textbox", { name: label }),
  );
  await name.fill("Winter trails");
  await elsewhere("update", { description: "All paths above the lake" });
  await expect(about).toHaveValue("All paths above the lake");
  await expect(name).toHaveValue("Winter trails");
  await press(dialog, "Save");
  await expect.poll(() => [shown.name, shown.description]).toEqual(["Winter trails", "All paths above the lake"]);

  // Both change the same.
  await about.fill("Paths and huts");
  await elsewhere("update", { description: "Only the huts" });
  await expect(dialog.getByText("Somebody else has changed this meanwhile.", { exact: true })).toBeVisible();
  await expect(about).toHaveValue("Paths and huts");
  await press(dialog, "Save");
  expect(shown.description).toBe("Only the huts");
  await press(dialog, "Keep mine");
  await press(dialog, "Save");
  await expect.poll(() => shown.description).toBe("Paths and huts");
});

withBoard("a line for the checklist that is refused comes back", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Add to the checklist" });
  const long = "x".repeat(501);
  await field.fill(long);
  await field.press("Enter");
  await expect(own.getByRole("alert").filter({ hasText: /./ })).toBeVisible();
  await expect(field).toHaveValue(long);

  // Whoever writes the next line already loses neither.
  await stage(owner.context, "slow", { ms: 1_500 });
  await field.press("Enter");
  await expect(field).toHaveValue("");
  await field.fill("Measure");
  const left = own.getByRole("list", { name: "Lines that weren't added" });
  await expect(left).toContainText(long, { timeout: 15_000 });
  await expect(field).toHaveValue("Measure");
  await stage(owner.context, "slow");
  await field.press("Enter");
  await expect(own.getByRole("checkbox", { name: "Measure" })).toBeVisible();
  await press(left, "Discard");
  await expect(left).toHaveCount(0);
});

withBoard("a line that somebody else has written anew isn't removed unseen", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const elsewhere = (revision, text) =>
    owner.run("board.update_card", { card: id, revision, checklist: [{ id: "room", text, done: false }] });
  await elsewhere(0, "Book the old room");
  await own.getByRole("button", { name: "Actions for Book the old room" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("textbox", { name: "Text" })).toHaveValue("Book the old room");
  await elsewhere(1, "Confirm the new room");
  await expect(own.getByText("Confirm the new room", { exact: true })).toHaveCount(1);
  await press(dialog, "Remove");
  await expect(dialog).toContainText("The line says “Confirm the new room” now.");
  const lines = async () => (await owner.ask("board.card", { card: id })).checklist.map((line) => line.text);
  expect(await lines()).toEqual(["Confirm the new room"]);
  await press(dialog, "Remove");
  await expect(dialog).toHaveCount(0);
  await expect.poll(lines).toEqual([]);
});

withBoard("a line for the checklist is still in its field when the card is opened again", async ({ owner, trail }) => {
  const place = `/board/${trail.id}/card/${trail.cards["Buy tar"]}`;
  const page = await owner.open(place);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Add to the checklist" });
  const problem = own.getByRole("alert").filter({ hasText: /./ });
  const reopen = async () => {
    // The browser stores it a moment after the last letter.
    await page.waitForTimeout(500);
    await press(own, "Close card");
    await expect(own).toHaveCount(0);
    await card(page, "Buy tar").getByRole("link", { name: "Buy tar", exact: true }).click();
    await expect(field).toBeVisible();
  };
  // Refused, with its reason.
  const long = "x".repeat(501);
  await field.fill(long);
  await field.press("Enter");
  await expect(problem).toBeVisible();
  await expect(field).toHaveValue(long);
  const why = await problem.textContent();
  await reopen();
  await expect(field).toHaveValue(long);
  await expect(problem).toHaveText(why);

  // Not sent yet, and nobody can write while the card is archived.
  await field.fill("Measure the roof");
  await reopen();
  await expect(field).toHaveValue("Measure the roof");
  const archive = (archived) => owner.run("board.archive_card", { card: trail.cards["Buy tar"], archived });
  await archive(true);
  await expect(field).toHaveCount(0);
  await archive(false);
  await expect(field).toHaveValue("Measure the roof");
  await field.press("Enter");
  await expect(own.getByRole("checkbox", { name: "Measure the roof" })).toHaveCount(1);
  await expect(field).toHaveValue("");
  await reopen();
  await expect(field).toHaveValue("");
});

withBoard("a line for the checklist outlives the page that sent it", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Add to the checklist" });
  await expect(field).toBeVisible();
  // The server never gets it.
  await stage(owner.context, "mute", { on: true });
  await field.fill("Measure the roof");
  await field.press("Enter");
  await expect(field).toHaveValue("");
  await page.waitForTimeout(1_000);
  await page.reload();
  await stage(owner.context, "mute", { on: false });
  // The page can have begun while nobody heard it.
  await page.reload();
  const left = own.getByRole("list", { name: "Lines that weren't added" });
  await expect(left).toContainText("Measure the roof");
  await expect(left).toContainText("The page was closed before the server had this.");
  await press(left, "Try again");
  await expect(own.getByRole("checkbox", { name: "Measure the roof" })).toHaveCount(1);
  await expect(left).toHaveCount(0);
  const lines = async () => {
    const { checklist } = await owner.ask("board.card", { card: trail.cards["Buy tar"] });
    return checklist.filter((item) => item.text === "Measure the roof").length;
  };
  await expect.poll(lines).toBe(1);
  await page.reload();
  await expect(own.getByRole("checkbox", { name: "Measure the roof" })).toHaveCount(1);
  await expect(left).toHaveCount(0);
});

withBoard("a line is added once, also if the browser couldn't store that it was sent", async ({ owner, trail }) => {
  await owner.context.addInitScript(() => {
    for (const does of ["put", "delete"]) {
      const real = IDBObjectStore.prototype[does];
      IDBObjectStore.prototype[does] = function (...args) {
        if (window.full) throw new DOMException("There is no room", "QuotaExceededError");
        return real.apply(this, args);
      };
    }
  });
  const page = await owner.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Add to the checklist" });
  await field.fill("Measure the roof");
  // The browser stores it a moment after the last letter.
  await page.waitForTimeout(1_000);
  await page.evaluate(() => (window.full = true));
  await field.press("Enter");
  const line = own.getByRole("checkbox", { name: "Measure the roof" });
  await expect(line).toHaveCount(1);
  const lines = async () => (await ask(owner, trail.cards["Buy tar"])).checklist.map((item) => item.text);
  await expect.poll(lines).toEqual(["Measure the roof"]);
  await page.reload();
  await expect(line).toHaveCount(1);
  // It has read what is stored by then.
  await page.waitForTimeout(1_000);
  await expect(field).toHaveValue("");
  expect(await lines()).toEqual(["Measure the roof"]);
});

withBoard("what was written in a line that somebody removes can still be copied", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  const lines = async (...texts) => {
    const { summary } = await ask(owner, id);
    const checklist = texts.map((text) => ({ id: text.toLowerCase(), text, done: false }));
    await owner.run("board.update_card", { card: id, revision: summary.revision, checklist });
  };
  await lines("Measure", "Sweep");
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const dialog = page.getByRole("dialog");
  const field = dialog.getByRole("textbox", { name: "Text", exact: true });
  const lost = own.getByRole("list", { name: "Changes to lines that are gone" });
  await press(own, "Actions for Measure");
  await field.fill("Measure the roof twice");
  await press(dialog, "Close");
  // Its form can still be opened.
  await expect(lost).toHaveCount(0);
  await lines("Sweep");
  await expect(own.getByRole("button", { name: "Actions for Measure", exact: true })).toHaveCount(0);
  await expect(lost.getByRole("listitem")).toHaveCount(1);
  await expect(lost).toContainText("Measure the roof twice");
  await expect(lost.getByRole("button", { name: "Copy: Measure the roof twice" })).toBeVisible();
  // The browser stores it a moment after the last letter.
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(lost).toContainText("Measure the roof twice");
  // Another card says nothing about it.
  await page.goto(`/board/${trail.id}/card/${trail.cards["Repair the roof"]}`);
  await expect(sheet(page, "Repair the roof")).toBeVisible();
  await expect(view(page).getByText("Measure the roof twice")).toHaveCount(0);
  await page.goto(`/board/${trail.id}/card/${id}`);
  await press(lost, "Discard: Measure the roof twice");
  await expect(lost).toHaveCount(0);
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(own.getByRole("button", { name: "Actions for Sweep", exact: true })).toBeVisible();
  await expect(lost).toHaveCount(0);

  // The line goes while its form is open. That says so, and the words stay once it is closed.
  await press(own, "Actions for Sweep");
  await field.fill("Sweep the yard");
  await lines();
  await expect(own.getByRole("button", { name: "Actions for Sweep", exact: true, includeHidden: true })).toHaveCount(0);
  await press(dialog, "Save");
  await expect(dialog).toContainText("Someone else removed this meanwhile.");
  await expect(field).toHaveValue("Sweep the yard");
  await press(dialog, "Close");
  await expect(lost).toContainText("Sweep the yard");
});

withBoard("a line whose answer got lost isn't added a second time", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  const held = [];
  let loses = false;
  await owner.context.routeWebSocket(/\/v2\/sync$/, (page) => {
    const server = page.connectToServer();
    const lost = new Set();
    page.onMessage((text) => {
      const { type, name, op } = JSON.parse(text);
      if (loses && type === "command" && name === "board.update_card") lost.add(op);
      server.send(text);
    });
    server.onMessage((text) => {
      const { type, op, stream } = JSON.parse(text);
      // The server has done it, and nobody here knows.
      if (type === "done" && lost.delete(op)) {
        const error = { code: "expired", message: "Nobody knows whether this worked." };
        return page.send(JSON.stringify({ type: "failed", op, error }));
      }
      if (loses && type === "event" && stream === `card:${id}`) return held.push(() => page.send(text));
      page.send(text);
    });
  });
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Add to the checklist" });
  const problem = own.getByRole("alert").filter({ hasText: /./ });
  const line = own.getByRole("checkbox", { name: "Measure the roof" });
  const lines = async () => (await ask(owner, id)).checklist.map((item) => item.text);
  await expect(field).toBeVisible();
  loses = true;
  await field.fill("Measure the roof");
  await field.press("Enter");
  await expect(problem).toHaveText("Nobody knows whether this worked.");
  await expect(field).toHaveValue("Measure the roof");
  expect(await lines()).toEqual(["Measure the roof"]);
  // Once more, before this page hears of it. The server has it under the same ID.
  loses = false;
  await field.press("Enter");
  await expect(line).toHaveCount(1);
  await expect(field).toHaveValue("");
  expect(await lines()).toEqual(["Measure the roof"]);

  // The news comes first, and takes it out of the field.
  for (const send of held.splice(0)) send();
  loses = true;
  await field.fill("Count the nails");
  await field.press("Enter");
  await expect(problem).toHaveText("Nobody knows whether this worked.");
  loses = false;
  for (const send of held.splice(0)) send();
  await expect(own.getByRole("checkbox", { name: "Count the nails" })).toHaveCount(1);
  await expect(field).toHaveValue("");
  await expect(problem).toHaveCount(0);

  // Other words are another line, and don't go with the one that the server has.
  loses = true;
  await field.fill("Buy rope");
  await field.press("Enter");
  await expect(problem).toHaveText("Nobody knows whether this worked.");
  loses = false;
  await field.fill("Buy thick rope");
  await field.press("Enter");
  await expect.poll(lines).toEqual(["Measure the roof", "Count the nails", "Buy rope", "Buy thick rope"]);
});

withBoard("a new card leaves only once the browser has stored that it was sent", async ({ owner, trail }) => {
  await owner.context.addInitScript(() => {
    for (const does of ["put", "delete"]) {
      const real = IDBObjectStore.prototype[does];
      IDBObjectStore.prototype[does] = function (...args) {
        if (window.full) throw new DOMException("There is no room", "QuotaExceededError");
        return real.apply(this, args);
      };
    }
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (window.full && key.startsWith("aulora-journal-")) {
        throw new DOMException("There is no room", "QuotaExceededError");
      }
      return setItem.call(this, key, value);
    };
  });
  const page = await owner.open(`/board/${trail.id}`);
  const own = column(page, "To do");
  const field = own.getByRole("textbox", { name: "Title of the new card" });
  await own.getByRole("button", { name: "Add a card" }).click();
  await field.fill("Oil the hinges");
  // The browser stores it a moment after the last letter.
  await page.waitForTimeout(1_000);
  await page.evaluate(() => (window.full = true));
  await field.press("Enter");
  await expect(own.getByRole("list", { name: "Cards on their way" })).toContainText("Oil the hinges");
  await expect(page.getByText(/^“Oil the hinges” isn't added yet\./)).toBeVisible({ timeout: 15_000 });
  // The page ends here, and its store has only the title that somebody was typing.
  await page.reload();
  await expect(field).toHaveValue("Oil the hinges");
  await expect(card(page, "Oil the hinges")).toHaveCount(0);
  const count = async () => (await titles(page, "To do")).filter((title) => title === "Oil the hinges").length;
  await field.press("Enter");
  await expect.poll(count).toBe(1);

  // A card that waits for the disk leaves by itself.
  await page.evaluate(() => (window.full = true));
  await field.fill("Count the ropes");
  await field.press("Enter");
  await expect(page.getByText(/^“Count the ropes” isn't added yet\./)).toBeVisible({ timeout: 15_000 });
  await expect(card(page, "Count the ropes")).toHaveCount(0);
  await page.evaluate(() => (window.full = false));
  await expect(card(page, "Count the ropes")).toBeVisible({ timeout: 60_000 });
  await page.reload();
  await expect(card(page, "Count the ropes")).toHaveCount(1);
  await expect.poll(count).toBe(1);
});

withBoard("a yes deletes only what was there at the question", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const sure = (name) => page.getByRole("dialog").getByRole("button", { name, exact: true }).click();
  const refused = page.getByText(/^Someone else has changed this meanwhile/);
  await press(own, "Delete");
  await owner.run("board.add_comment", { card: id, body: "The shop is closed" });
  await expect(own.getByText("The shop is closed", { exact: true })).toHaveCount(1);
  await sure("Delete the card");
  await expect(refused.first()).toBeVisible();
  expect((await ask(owner, id)).summary.changes).toBe(1);

  // The same for a card that somebody puts on the board.
  await page.goto(`/board/${trail.id}`);
  await press(view(page), "Board settings");
  await sure("Delete the board");
  await owner.run("board.create_card", { board: trail.id, column: "todo", title: "Sweep the yard" });
  const added = view(page).locator("[data-card]").filter({ hasText: "Sweep the yard" });
  await expect(added).toHaveCount(1);
  await sure("Delete everything");
  await expect(refused.first()).toBeVisible();
  await expect(added).toHaveCount(1);

  // Whoever has seen the comment can delete the card.
  await page.goto(`/board/${trail.id}/card/${id}`);
  await press(own, "Delete");
  await sure("Delete the card");
  await expect(page).toHaveURL(new RegExp(`/board/${trail.id}$`));
  await expect(card(page, "Buy tar")).toHaveCount(0);
});

/** Leaves a new board without the column "Backlog", as another manager does it. */
const withoutBacklog = (owner, trail) => {
  const columns = [
    { id: "todo", name: "To do" },
    { id: "done", name: "Done" },
  ];
  return owner.run("board.update", { board: trail.id, revision: 0, columns });
};

withBoard("a title whose column goes stays until somebody decides about it", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  const lost = view(page).getByRole("region", { name: "What didn't get in" });
  const field = (name) => column(page, name).getByRole("textbox", { name: "Title of the new card" });
  await column(page, "Backlog").getByRole("button", { name: "Add a card" }).click();
  await field("Backlog").fill("Wax the skis");
  await column(page, "Done").getByRole("button", { name: "Add a card" }).click();
  await field("Done").fill("Count the ropes");
  await withoutBacklog(owner, trail);
  await expect(column(page, "Backlog")).toHaveCount(0);
  await expect(lost.getByRole("listitem")).toHaveCount(1);
  await expect(lost).toContainText("Wax the skis");
  await expect(lost).toContainText("Its column isn't there any more.");
  // Half a title is there after a reload too, in its field or without one.
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(field("Done")).toHaveValue("Count the ropes");
  await expect(lost.getByRole("listitem")).toHaveCount(1);
  await press(lost, "Put into To do: Wax the skis");
  await expect(card(page, "Wax the skis")).toBeVisible();
  await expect(lost).toHaveCount(0);
  await expect.poll(() => titles(page, "To do")).toContain("Wax the skis");
});

withBoard("a card that is refused without its column can be thrown away", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}`);
  const own = column(page, "Backlog");
  await own.getByRole("button", { name: "Add a card" }).click();
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  const field = own.getByRole("textbox", { name: "Title of the new card" });
  await field.fill("Grease the lift");
  await field.press("Enter");
  await expect(own.getByRole("list", { name: "Cards on their way" })).toContainText("Grease the lift");
  await withoutBacklog(owner, trail);
  await stage(owner.context, "outage", { on: false });
  const lost = view(page).getByRole("region", { name: "What didn't get in" });
  const drop = lost.getByRole("button", { name: "Throw it away: Grease the lift" });
  await expect(drop).toBeVisible({ timeout: 45_000 });
  await drop.click();
  await expect(lost).toHaveCount(0);
  await page.waitForTimeout(1_000);
  await page.reload();
  await expect(column(page, "To do")).toBeVisible();
  await expect(lost).toHaveCount(0);
  await expect(card(page, "Grease the lift")).toHaveCount(0);
});

withBoard("an open board and its card come back with the right", async ({ owner, member, trail }) => {
  const theo = await worker(owner, member);
  const page = await theo.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  await expect(sheet(page, "Buy tar")).toBeVisible();
  const share = (revision, members) =>
    owner.run("board.share", { board: trail.id, revision, private: true, members });
  await share(0, [owner.user]);
  await expect(heading(page)).toHaveText("Not available");
  // Nothing tells the page of a private board that is there again. It asks by itself.
  await share(1, [owner.user, theo.user]);
  await expect(heading(page)).toHaveText("Trail work", { timeout: 40_000 });
  await expect(sheet(page, "Buy tar")).toBeVisible();
  // On a phone the card takes the place of the board.
  await press(sheet(page, "Buy tar"), "Close card");
  await expect.poll(() => titles(page, "To do")).toContain("Repair the roof");
});

withBoard("what arrives after its card was closed isn't written twice", async ({ owner, trail }) => {
  const page = await owner.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  const own = sheet(page, "Buy tar");
  const field = own.getByRole("textbox", { name: "Comment on this card" });
  const open = () => card(page, "Buy tar").getByRole("link", { name: "Buy tar", exact: true }).click();
  const outage = (on) => stage(owner.context, "outage", on ? { on, only: "sync" } : { on });
  const late = { timeout: 45_000 };
  // The card is open again before the comment arrives, and only after that.
  for (const [text, isEarly] of [["Two buckets", true], ["Three buckets", false]]) {
    await field.fill(text);
    await outage(true);
    await expect(page.getByText(/^Reconnecting/)).toBeVisible();
    await press(own, "Comment");
    await press(own, "Close card");
    if (isEarly) await open();
    await outage(false);
    if (!isEarly) {
      const all = async () => (await owner.ask("board.comments", { card: trail.cards["Buy tar"] })).comments;
      await expect.poll(async () => (await all()).map((one) => one.body), late).toContain(text);
      await open();
    }
    await expect(own.getByRole("listitem").filter({ hasText: text })).toHaveCount(1, late);
    await expect(field).toHaveValue("");
  }
});

withBoard("a title that is refused after its card was closed isn't lost silently", async ({
  owner,
  trail,
}) => {
  const page = await owner.open(`/board/${trail.id}/card/${trail.cards["Buy tar"]}`);
  const own = sheet(page, "Buy tar");
  await press(own, "Rename");
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await own.getByRole("textbox", { name: "Title" }).fill("Buy more tar");
  await press(own, "Save");
  // The card has its new title at once, before the server knows of it.
  await press(sheet(page, "Buy more tar"), "Close card");
  await owner.run("board.delete_card", { card: trail.cards["Buy tar"] });
  await stage(owner.context, "outage", { on: false });
  await expect(page.getByText(/^“Buy more tar” wasn't saved\./)).toBeVisible({ timeout: 45_000 });
});

withBoard("a refused change of a line stays until somebody gives it up", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  const { summary } = await owner.ask("board.card", { card: id });
  const checklist = [{ id: "one", text: "Measure", done: false }];
  await owner.run("board.update_card", { card: id, revision: summary.revision, checklist });
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const title = own.getByRole("textbox", { name: "Title", exact: true });
  const long = "Tar for the roof ".repeat(40).trim();
  await press(own, "Rename");
  await title.fill(long);
  await press(own, "Save");
  const form = own.locator("form").filter({ has: page.getByRole("textbox", { name: "Title", exact: true }) });
  const refused = form.getByRole("alert");
  await expect(refused).not.toBeEmpty();
  const why = await refused.textContent();
  // Nobody can write in an archived card.
  const archive = (archived) => owner.run("board.archive_card", { card: id, archived });
  await archive(true);
  await expect(title).toHaveCount(0);
  await archive(false);
  await expect(title).toHaveValue(long);
  await expect(refused).toHaveText(why);
  await press(own, "Cancel");
  await press(own, "Rename");
  await expect(title).toHaveValue("Buy tar");
  await press(own, "Cancel");

  // The same for a line of the checklist whose dialog was closed.
  const dialog = page.getByRole("dialog");
  const line = dialog.getByRole("textbox", { name: "Text", exact: true });
  const open = () => own.getByRole("button", { name: "Actions for Measure", exact: true }).click();
  await open();
  await line.fill(long);
  await press(dialog, "Save");
  await expect(dialog.getByRole("alert")).not.toBeEmpty();
  await press(dialog, "Close");
  await open();
  await expect(line).toHaveValue(long);
  await press(dialog, "Cancel");
  await open();
  await expect(line).toHaveValue("Measure");
  await line.fill("Measure twice");
  await press(dialog, "Save");
  await expect(own.getByRole("checkbox", { name: "Measure twice" })).toHaveCount(1);
});

withBoard("what is written in a line during its save stays when its form is closed before the answer", async ({
  owner,
  trail,
}) => {
  const id = trail.cards["Buy tar"];
  const { summary } = await owner.ask("board.card", { card: id });
  const checklist = [{ id: "one", text: "Measure", done: false }];
  await owner.run("board.update_card", { card: id, revision: summary.revision, checklist });
  const saved = async () => (await ask(owner, id)).checklist[0].text;
  const page = await owner.open(`/board/${trail.id}/card/${id}`);
  const own = sheet(page, "Buy tar");
  const dialog = page.getByRole("dialog");
  const line = dialog.getByRole("textbox", { name: "Text", exact: true });
  // Its name changes with the line.
  const open = () => own.getByRole("button", { name: /^Actions for/ }).click();
  await open();
  await stage(owner.context, "slow", { ms: 2_000 });
  await line.fill("Measure twice");
  await press(dialog, "Save");
  // They go back to the old words, and the server takes the others.
  await line.fill("Measure");
  await press(dialog, "Close");
  await expect.poll(saved, { timeout: 15_000 }).toBe("Measure twice");
  await open();
  await expect(line).toHaveValue("Measure");
  await expect(dialog.getByText("Saving…")).toHaveCount(0, { timeout: 15_000 });
  await press(dialog, "Save");
  await expect(dialog).toHaveCount(0, { timeout: 15_000 });
  expect(await saved()).toBe("Measure");

  // The card shows a line that is on its way as if it were saved. This one is refused.
  const long = "Tar for the roof ".repeat(40).trim();
  await open();
  await line.fill(long);
  await press(dialog, "Save");
  await press(dialog, "Close");
  await open();
  await expect(line).toHaveValue(long);
  await expect(dialog.getByText("Saving…")).toBeVisible();
  await expect(page.getByText(/” wasn't saved\. /)).toBeVisible({ timeout: 15_000 });
  await expect(line).toHaveValue(long);
  await press(dialog, "Close");
  await press(page, "Dismiss");
  await open();
  await expect(line).toHaveValue(long);
  await press(dialog, "Cancel");
  await expect(own.getByRole("checkbox", { name: "Measure", exact: true })).toHaveCount(1);
  expect(await saved()).toBe("Measure");
  await stage(owner.context, "slow");
});

withBoard("cards that were found go with their board", async ({ owner, member, trail }) => {
  const theo = await worker(owner, member);
  const share = (revision, members) =>
    owner.run("board.share", { board: trail.id, revision, private: true, members });
  await share(0, [theo.user]);
  const page = await theo.open("/board");
  await view(page).getByRole("textbox", { name: "In titles and descriptions" }).fill("Buy tar");
  await press(view(page), "Search all boards");
  const found = view(page).getByRole("list", { name: "Cards that were found" });
  await expect(found.getByRole("link", { name: "Buy tar" })).toBeVisible();
  await share(1, []);
  await expect(view(page).getByRole("link", { name: "Trail work" })).toHaveCount(0);
  await expect(found.getByRole("link")).toHaveCount(0);
});

withBoard("whoever loses a board or a card can copy what they hadn't sent", async ({
  owner,
  member,
  trail,
}) => {
  const theo = await worker(owner, member);
  const [tar, roof] = [trail.cards["Buy tar"], trail.cards["Repair the roof"]];
  await theo.run("board.add_comment", { card: tar, body: "Two buckets" });
  let page = await theo.open(`/board/${trail.id}/card/${tar}`);
  const own = () => sheet(page, "Buy tar");
  const comment = () => own().getByRole("textbox", { name: "Comment on this card" });
  const dialog = () => page.getByRole("dialog");
  await comment().fill("Who has a brush?");
  await press(own(), "Edit the description");
  const words = () => own().getByRole("textbox", { name: "Description, with Markdown" });
  await words().fill("From the harbor");
  await own().getByRole("button", { name: /^Edit the comment/ }).click();
  await dialog().getByRole("textbox", { name: "Comment" }).fill("Three buckets");
  await press(dialog(), "Close");
  // The change to the comment is still there after the page was closed, as the rest is.
  await page.reload();
  await expect(comment()).toHaveValue("Who has a brush?");
  await expect(words()).toHaveValue("From the harbor");
  await own().getByRole("button", { name: /^Edit the comment/ }).click();
  await expect(dialog().getByRole("textbox", { name: "Comment" })).toHaveValue("Three buckets");
  await press(dialog(), "Close");

  const written = () => page.getByRole("group", { name: "What you wrote" });
  let revision = 0;
  const share = async (all) => {
    const who = { private: !all, members: all ? [] : [owner.user] };
    revision = await owner.run("board.share", { board: trail.id, revision, ...who });
  };
  await share(false);
  await expect(heading(page)).toHaveText("Not available");
  await expect(written()).toHaveCount(3);
  const place = "“Buy tar” on the board “Trail work”";
  const texts = {
    "Who has a brush?": `Comment on ${place}`,
    "From the harbor": `Description of ${place}`,
    "Three buckets": `Change to a comment on ${place}`,
  };
  for (const [text, name] of Object.entries(texts)) {
    await expect(written().filter({ hasText: text })).toHaveText(text);
    await expect(page.getByText(name, { exact: true })).toBeVisible();
  }
  await press(page, "Dismiss");
  await expect(written()).toHaveCount(0);

  // Only one card goes, and the words on the other one stay.
  await share(true);
  await page.goto(`/board/${trail.id}/card/${tar}`);
  await expect(comment()).toHaveValue("");
  await comment().fill("Which shop?");
  await page.goto(`/board/${trail.id}/card/${roof}`);
  const other = sheet(page, "Repair the roof").getByRole("textbox", { name: "Comment on this card" });
  await other.fill("Is it dry?");
  await owner.run("board.delete_card", { card: roof });
  await expect(written()).toHaveText(["Is it dry?"]);
  await press(page, "Dismiss");

  // The board goes while nobody looks, and the list of boards finds out.
  await page.close();
  await share(false);
  page = await theo.open("/board");
  await expect(written()).toHaveText(["Which shop?"]);
  await expect(page.getByText(`Comment on ${place}`, { exact: true })).toBeVisible();
});

withBoard("cards are found on every board, also archived ones", async ({ owner, trail }) => {
  const id = trail.cards["Buy tar"];
  await owner.run("board.update_card", { card: id, revision: 0, notes: "From the harbor" });
  await owner.run("board.archive_card", { card: trail.cards["Paint the signs"], archived: true });
  const page = await owner.open("/board");
  const found = view(page).getByRole("list", { name: "Cards that were found" });
  const words = view(page).getByRole("textbox", { name: "In titles and descriptions" });
  await words.fill("HARBOR");
  await words.press("Enter");
  await expect(found.getByRole("link")).toHaveText(["Buy tar"]);
  await expect(found).toContainText("Trail work");
  await words.fill("signs");
  await words.press("Enter");
  await expect(view(page).getByText(/^No card was found|haven't been searched/)).toBeVisible();
  await expect(found.getByRole("link")).toHaveCount(0);
  await view(page).getByRole("checkbox", { name: "Archived ones" }).check();
  await press(view(page), "Search all boards");
  await found.getByRole("link", { name: "Paint the signs" }).click();
  const own = sheet(page, "Paint the signs");
  await expect(own.getByText("Archived", { exact: true })).toBeVisible();
  await expect(own.getByRole("button", { name: "Rename" })).toHaveCount(0);
  await press(own, "Restore");
  await expect(own.getByRole("button", { name: "Rename" })).toBeVisible();
  // On a phone the card takes the place of the board.
  await press(own, "Close card");
  await expect(card(page, "Paint the signs")).toBeVisible();
});

withBoard("links on a card have the titles that the reader may see", async ({
  owner,
  member,
  trail,
  forbid,
}) => {
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const note = await owner.run("notes.create", { title: "Tar and brushes", body: "" });
  const board = await owner.run("board.create", { name: "Roofs" });
  const cellar = await owner.run("board.create", { name: "Cellar", private: true });
  const make = (board, title) =>
    owner.run("board.create_card", { board, column: "todo", title });
  const id = trail.cards["Buy tar"];
  const links = [
    { kind: "note", id: note },
    { kind: "card", id: await make(board, "Order shingles") },
    { kind: "card", id: await make(cellar, "Prop up the beam") },
  ];
  await owner.run("board.update_card", { card: id, revision: 0, links });
  const theo = await member("Theo Park");
  // Every member may see notes in a new workspace. Bit 34 is `ViewNotes`.
  await forbid(34n, theo);
  const answers = [];
  theo.context.on("response", (one) => {
    if (/\/v2\/query\/(notes\.note|board\.card)$/.test(one.url())) answers.push(one);
  });
  const [page, theirs] = [
    await owner.open(`/board/${trail.id}/card/${id}`),
    await theo.open(`/board/${trail.id}/card/${id}`),
  ];
  const [own, theos] = [page, theirs].map((page) => sheet(page, "Buy tar"));
  for (const name of ["Tar and brushes", "Order shingles", "Prop up the beam"]) {
    await expect(own.getByRole("link", { name })).toBeVisible();
    await expect(own.getByRole("button", { name: `Remove the link to ${name}` })).toBeVisible();
  }
  // Theo may not see the note, nor the board of the third link.
  await expect(theos.getByRole("link", { name: "Order shingles" })).toBeVisible();
  await expect.poll(() => answers.filter((one) => !one.ok()).length).toBeGreaterThanOrEqual(2);
  await expect(theos.getByRole("link", { name: "A note" })).toBeVisible();
  await expect(theos.getByText("Another card", { exact: true })).toBeVisible();
  await expect(theos.getByRole("link", { name: "Another card" })).toHaveCount(0);
  // Their titles never reached this browser, and so nothing hides them there either.
  const got = await Promise.all(answers.map((one) => one.text()));
  for (const text of [...got, await theirs.content()]) {
    expect(text).not.toMatch(/Tar and brushes|Prop up the beam/);
  }
  await own.getByRole("link", { name: "Order shingles" }).click();
  await expect(sheet(page, "Order shingles")).toBeVisible();
  await expect(heading(page)).toHaveText("Roofs");
  for (const one of [board, cellar]) await owner.run("board.delete", { board: one });
  await owner.run("notes.delete", { note });
});
