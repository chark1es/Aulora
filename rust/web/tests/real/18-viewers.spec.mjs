// What is in a file: documents, slides, tables and the pages of a PDF. And finding files.
import { randomUUID } from "node:crypto";
import { expect, heading, row, stage, test, view, write } from "./people.mjs";
import { pdf } from "./pictures.mjs";

const press = (within, name) => within.getByRole("button", { name, exact: true }).click();
const fresh = (name, ending) => `${name} ${randomUUID().slice(0, 8)}.${ending}`;
const pick = (page, label, file) => view(page).getByLabel(label, { exact: true }).setInputFiles([file]);
const link = (page, name) => view(page).getByRole("link", { name, exact: true });
const grid = (page) => view(page).getByRole("grid");
const cells = (page) => grid(page).getByRole("gridcell");
/** What the grid says that its reader is at, if that is in view. */
const active = (page) =>
  grid(page).evaluate((grid) => {
    const cell = document.getElementById(grid.getAttribute("aria-activedescendant"));
    const [box, frame] = [cell?.getBoundingClientRect(), grid.getBoundingClientRect()];
    const inside = box && box.top >= frame.top && box.bottom <= frame.bottom + 1;
    return inside ? cell.textContent : null;
  });
const once = () => ({ save: randomUUID(), epoch: Date.now() });

/** Makes a file of the server's own, and changes it. Returns its ID and its version. */
async function made(person, name, format, steps = [], people = []) {
  const file = randomUUID().replaceAll("-", "");
  const place = { kind: "private" };
  let { head } = await person.post("/v2/files/new", {
    file, once: once(), name, format, place, people,
  });
  if (steps.length > 0) head = await changed(person, file, head, format, steps);
  return { file, head };
}
const KINDS = { docx: "word", xlsx: "workbook", pptx: "deck" };
async function changed(person, file, base, format, steps) {
  const edits = { kind: KINDS[format], steps };
  const answer = await person.post("/v2/files/edit", { file, once: once(), base, edits });
  expect(answer.is).toBe("saved");
  return answer.saved.head;
}

const typed = (paragraph, text) => ({
  change: "type", paragraph, seen: "", start: 0, end: 0, new: text,
});

test("a document reads as text with its tables, and goes when access does", async ({
  owner,
  member,
}) => {
  const theo = await member("Theo Park");
  const name = fresh("Route", "docx");
  const people = [{ user: theo.user, edit: false }];
  const steps = [
    typed(0, "Over the ridge"),
    { change: "split_paragraph", paragraph: 0, seen: "Over the ridge", at: 14 },
    typed(1, "Bring tar and rope"),
    { change: "format_text", paragraph: 1, seen: "Bring tar and rope", start: 6, end: 9, format: { bold: true } },
    { change: "insert_table", paragraph: 1, seen: "Bring tar and rope", rows: 2, columns: 3 },
  ];
  const { file, head } = await made(owner, name, "docx", steps, people);
  const [mine, theirs] = [await owner.open(`/drive/${file}`), await theo.open(`/drive/${file}`)];
  for (const page of [mine, theirs]) {
    const content = view(page).getByRole("document", { name: "Content of the file" });
    await expect(content.getByText("Over the ridge")).toBeVisible();
    await expect(content.getByText("tar", { exact: true })).toHaveCSS("font-weight", "700");
    await expect(content.getByRole("cell")).toHaveCount(6);
    await expect(view(page).getByText("It can look different in the program")).toBeVisible();
  }
  // Somebody changes it, and both see it.
  await changed(owner, file, head, "docx", [
    { change: "type", paragraph: 0, seen: "Over the ridge", start: 5, end: 5, new: "and under " },
  ]);
  for (const page of [mine, theirs]) {
    await expect(view(page).getByText("Over and under the ridge")).toBeVisible();
  }
  await owner.run("files.share", { file, seen: people, people: [] });
  await expect(heading(theirs)).toHaveText("Not available");
  await expect(theirs.getByText("Over and under the ridge")).toHaveCount(0);
});

test("slides say what is on them", async ({ owner }) => {
  const { file } = await made(owner, fresh("Talk", "pptx"), "pptx");
  const page = await owner.open(`/drive/${file}`);
  await expect(view(page).getByRole("region", { name: "Slide 1", exact: true })).toBeVisible();
});

test("a workbook shows results, and stays where its reader is", async ({ owner }) => {
  const { file, head } = await made(owner, fresh("Costs", "xlsx"), "xlsx");
  const seen = await owner.post("/v2/files/view", { file, revision: head, part: 0 });
  const sheet = seen.content.holds.sheets[0].name;
  const set = (cell, content, before = { type: "empty" }) => ({
    change: "set", sheet, cell, seen: before, content,
  });
  const next = await changed(owner, file, head, "xlsx", [
    set("A1", { type: "text", value: "Rope" }),
    set("B1", { type: "number", value: 4.5 }),
    set("C1", { type: "formula", value: "B1*2" }),
    { change: "add_sheet", name: "Later", at: 1 },
    { change: "set", sheet: "Later", cell: "A1", seen: { type: "empty" }, content: { type: "text", value: "Tar" } },
    { change: "set", sheet: "Later", cell: "A2", seen: { type: "empty" }, content: { type: "text", value: "Oars" } },
  ]);
  const page = await owner.open(`/drive/${file}`);
  await expect(cells(page).filter({ hasText: "Rope" })).toBeVisible();
  // The result, and the formula once someone is there.
  await cells(page).filter({ hasText: "9" }).click();
  await expect(view(page).getByText("C1: 9 · =B1*2")).toBeVisible();
  const sheets = view(page).getByRole("group", { name: "Sheets" });
  await press(sheets, "Later");
  await expect(cells(page).filter({ hasText: "Tar" })).toBeVisible();
  await expect(cells(page).filter({ hasText: "Rope" })).toHaveCount(0);
  await grid(page).focus();
  await page.keyboard.press("ArrowDown");
  await expect(view(page).getByText("A2: Oars")).toBeVisible();
  await changed(owner, file, next, "xlsx", [
    { change: "set", sheet: "Later", cell: "A2", seen: { type: "text", value: "Oars" }, content: { type: "text", value: "Sails" } },
  ]);
  // The same sheet and the same cell, with what is in it now.
  await expect(view(page).getByText("A2: Sails")).toBeVisible();
  await expect(sheets.getByRole("button", { name: "Later" })).toHaveAttribute("aria-pressed", "true");
  await expect(grid(page)).toBeFocused();
});

test("another sheet begins at its first cell, however far the one before was scrolled", async ({
  owner,
}) => {
  const { file, head } = await made(owner, fresh("Tides", "xlsx"), "xlsx");
  const seen = await owner.post("/v2/files/view", { file, revision: head, part: 0 });
  const first = seen.content.holds.sheets[0].name;
  const set = (sheet, cell, value) => ({
    change: "set", sheet, cell, seen: { type: "empty" }, content: { type: "text", value },
  });
  // Both have the same size, so nothing else tells the grid that it is another one.
  const next = await changed(owner, file, head, "xlsx", [
    { change: "add_sheet", name: "Later", at: 1 },
    set(first, "A1", "Spring"),
    set(first, "AD3000", "Neap"),
    set("Later", "A1", "Autumn"),
    set("Later", "AD3000", "Ebb"),
  ]);
  const page = await owner.open(`/drive/${file}`);
  await expect(cells(page).filter({ hasText: "Spring" })).toBeVisible();
  await grid(page).focus();
  await page.keyboard.press("Control+End");
  await expect.poll(() => active(page)).toBe("Neap");
  await press(view(page).getByRole("group", { name: "Sheets" }), "Later");
  // Before anybody presses another key it is drawn, chosen and named.
  await expect.poll(() => active(page)).toBe("Autumn");
  await expect(cells(page).filter({ hasText: "Autumn" })).toHaveAttribute("aria-selected", "true");
  await expect(view(page).getByText("A1: Autumn")).toBeVisible();

  // Somebody saves the file. Whoever has scrolled away from their cell isn't taken back to it.
  await grid(page).focus();
  await page.keyboard.press("Control+End");
  await expect.poll(() => active(page)).toBe("Ebb");
  await grid(page).evaluate((grid) => grid.scrollTo(0, 0));
  await expect(cells(page).filter({ hasText: "Autumn" })).toBeVisible();
  await changed(owner, file, next, "xlsx", [set("Later", "A2", "Flood")]);
  await expect(cells(page).filter({ hasText: "Flood" })).toBeVisible();
  expect(await grid(page).evaluate((grid) => grid.scrollTop)).toBe(0);
});

test("a large table is read with the keyboard, and only a part of it is in the page", async ({
  owner,
}) => {
  const rows = 5_000;
  const line = (row) => Array.from({ length: 30 }, (_, at) => `r${row}c${at + 1}`).join(",");
  const body = Array.from({ length: rows }, (_, row) => line(row + 1)).join("\n");
  const name = fresh("Large", "csv");
  const page = await owner.open("/drive");
  await pick(page, "Add files", { name, mimeType: "text/csv", buffer: Buffer.from(body) });
  await link(page, name).click();
  await expect(grid(page)).toHaveAttribute("aria-rowcount", String(rows + 1));
  await expect(grid(page)).toHaveAttribute("aria-colcount", "31");
  await expect(cells(page).filter({ hasText: /^r1c1$/ })).toBeVisible();
  const few = async () => expect(await cells(page).count()).toBeLessThan(900);
  await few();
  await grid(page).focus();
  const steps = [
    ["ArrowDown", "r2c1"],
    ["ArrowRight", "r2c2"],
    ["End", "r2c30"],
    ["Control+End", `r${rows}c30`],
    ["ArrowDown", `r${rows}c30`],
    ["Home", `r${rows}c1`],
    ["ArrowUp", `r${rows - 1}c1`],
    ["Control+Home", "r1c1"],
  ];
  for (const [key, cell] of steps) {
    await page.keyboard.press(key);
    await expect.poll(() => active(page), { message: key }).toBe(cell);
  }
  await page.keyboard.press("PageDown");
  await expect.poll(() => active(page)).not.toBe("r1c1");
  await expect(grid(page)).toBeFocused();
  // By scrolling, too.
  await grid(page).evaluate((grid) => grid.scrollTo(0, grid.scrollHeight / 2));
  await expect(cells(page).filter({ hasText: /^r2500c1$/ })).toBeVisible();
  await few();
});

const pages = (within) => within.getByRole("group", { name: "Pages of the file" });
const drawn = (within, page) =>
  pages(within)
    .getByRole("listitem", { name: `Page ${page}`, exact: true })
    .locator("img")
    .evaluate((image) => image.complete && image.naturalWidth);

test("a PDF shows its pages, turns them, and can be read as text", async ({ owner }) => {
  const name = fresh("Handbook", "pdf");
  const page = await owner.open("/drive");
  const texts = ["Page one says ridge", "Page two says rope", "Page three says tar", "The last one"];
  await pick(page, "Add files", { name, mimeType: "application/pdf", buffer: pdf(...texts) });
  await link(page, name).click();
  const here = view(page);
  await expect(here.getByText("Page 1 of 4")).toBeVisible();
  await expect.poll(() => drawn(here, 1)).toBeGreaterThan(300);
  await press(here, "Text of this page");
  const said = here.getByRole("group", { name: "Text of this page" });
  await expect(said).toHaveText("Page one says ridge");
  await press(here, "Next page");
  await expect(here.getByText("Page 2 of 4")).toBeVisible();
  await expect(said).toHaveText("Page two says rope");
  await expect.poll(() => drawn(here, 2)).toBeGreaterThan(300);
  // The last page can't come to the top, and is still the one that someone went to.
  await pages(here).focus();
  for (const at of [3, 4]) {
    await page.keyboard.press("ArrowRight");
    await expect(here.getByText(`Page ${at} of 4`)).toBeVisible();
  }
  await expect(said).toHaveText("The last one");
  const width = () =>
    pages(here).getByRole("listitem").last().evaluate((sheet) => sheet.getBoundingClientRect().width);
  const before = await width();
  await press(here, "Larger");
  await expect.poll(width).toBeGreaterThan(before * 1.4);
});

test.describe("what didn't come, without a service worker", () => {
  // The browser may keep what goes through the worker from the test.
  test.use({ serviceWorkers: "block" });

  test("a page of a PDF that didn't come can be asked for again", async ({ owner }) => {
    const name = fresh("Single", "pdf");
    const page = await owner.open("/drive");
    await pick(page, "Add files", { name, mimeType: "application/pdf", buffer: pdf("Page one says ridge") });
    await expect(link(page, name)).toBeVisible();
    let [rests, asked] = [true, 0];
    const busy = { status: 503, json: { code: "unavailable", message: "The server is resting." } };
    await owner.context.route(/\/v2\/files\/content\//, (route) => (rests ? route.abort() : route.continue()));
    // Which pages there are is known, and a new address of the pictures isn't.
    await owner.context.route("**/v2/files/pages", (route) =>
      rests && ++asked > 1 ? route.fulfill(busy) : route.continue(),
    );
    await owner.context.route("**/v2/files/page-text", (route) =>
      rests ? route.fulfill(busy) : route.continue(),
    );
    await link(page, name).click();
    const here = view(page);
    const sheet = pages(here).getByRole("listitem", { name: "Page 1", exact: true });
    await expect(sheet.getByText("This page can't be shown now.")).toBeVisible();
    await press(here, "Text of this page");
    const said = here.getByRole("group", { name: "Text of this page" });
    await expect(said).toHaveText("The text of this page can't be loaded now.");
    const again = here.getByRole("button", { name: "Try again" });
    await expect(again).toHaveCount(2);
    rests = false;
    // It also tries by itself now and then, and can be quicker.
    await expect(async () => {
      if (await again.first().isVisible()) await again.first().click({ timeout: 1_000 });
      await expect(said).toHaveText("Page one says ridge", { timeout: 2_000 });
      expect(await drawn(here, 1)).toBeGreaterThan(200);
    }).toPass();
    await expect(again).toHaveCount(0);
  });

  test("a text that didn't come can be asked for again", async ({ owner }) => {
    const name = fresh("Words", "txt");
    const page = await owner.open("/drive");
    await pick(page, "Add files", { name, mimeType: "text/plain", buffer: Buffer.from("North gate") });
    await expect(link(page, name)).toBeVisible();
    let rests = true;
    await owner.context.route(/\/v2\/files\/content\//, (route) => (rests ? route.abort() : route.continue()));
    await link(page, name).click();
    await expect(view(page).getByText("This text can't be loaded now.")).toBeVisible();
    rests = false;
    const again = view(page).getByRole("button", { name: "Try again" });
    await expect(async () => {
      if (await again.isVisible()) await again.click({ timeout: 1_000 });
      await expect(view(page).getByText("North gate")).toBeVisible({ timeout: 2_000 });
    }).toPass();
  });
});

test("a PDF on a message opens in place", async ({ owner, newChannel }) => {
  const id = await newChannel("handbooks");
  const page = await owner.open(`/chat/${id}`);
  const file = { name: "plan.pdf", mimeType: "application/pdf", buffer: pdf("Meet at noon") };
  await view(page).getByLabel("Attach files").setInputFiles([file]);
  await expect(view(page).getByText("Ready")).toBeVisible();
  await write(page, "The plan");
  await press(row(page, "The plan"), "Open plan.pdf");
  const dialog = page.getByRole("dialog", { name: "plan.pdf" });
  await expect(dialog.getByText("Page 1 of 1")).toBeVisible();
  await expect.poll(() => drawn(dialog, 1)).toBeGreaterThan(200);
});

test("files are found by their names", async ({ owner }) => {
  const word = `w${randomUUID().slice(0, 8)}`;
  const names = [`Autumn ${word}.txt`, `Winter ${word}.txt`];
  for (const name of names) await made(owner, name, "text");
  const page = await owner.open("/drive");
  const field = view(page).getByRole("searchbox", { name: "Find files by name" });
  await field.fill(word);
  const found = view(page).getByRole("list", { name: "Files that were found" });
  await expect(found.getByRole("listitem")).toHaveCount(2);
  await expect(view(page).getByText("2 files", { exact: true })).toBeVisible();
  // All of the words have to be in it.
  await field.fill(`${word} winter`);
  await expect(found.getByRole("listitem")).toHaveCount(1);
  await expect(link(page, names[1])).toBeVisible();
  await field.fill(`${word} summer`);
  await expect(view(page).getByText("No file has this in its name.")).toBeVisible();
  await field.fill("");
  await expect(view(page).getByRole("navigation", { name: "Lists of files" })).toBeVisible();
  await expect(found).toHaveCount(0);
});

test.describe("without a service worker", () => {
  // It would send the requests, and the tests couldn't hold them.
  test.use({ serviceWorkers: "block" });

  /** Holds what comes to an address for as long as `holds` says so. */
  async function held(owner, path, holds) {
    const asked = [];
    let open;
    const gate = new Promise((done) => (open = done));
    await owner.context.route(path, async (route) => {
      const text = route.request().postDataJSON()?.text;
      asked.push(text);
      if (holds(text)) await gate;
      await route.continue();
    });
    return { asked, open };
  }

  test("what was typed before the search was loaded is found", async ({ owner }) => {
    const word = `e${randomUUID().slice(0, 8)}`;
    for (const name of ["Autumn", "Winter"]) await made(owner, `${name} ${word}.txt`, "text");
    const part = await held(owner, /\/assets\/part-hits\./, () => true);
    const search = await held(owner, "**/v2/query/files.search", () => false);
    const page = await owner.open("/drive");
    const field = view(page).getByRole("searchbox", { name: "Find files by name" });
    await field.fill(`${word} autumn`);
    await expect.poll(() => part.asked.length).toBeGreaterThan(0);
    await field.fill(`${word} winter`);
    part.open();
    const found = view(page).getByRole("list", { name: "Files that were found" });
    await expect(found.getByRole("listitem")).toHaveCount(1);
    await expect(found).toContainText("Winter");
    // Nobody waits for the first words any more.
    expect(search.asked).toEqual([`${word} winter`]);
    // It goes on following the field.
    await field.fill(word);
    await expect(found.getByRole("listitem")).toHaveCount(2);
  });

  test("a late answer about other words isn't shown", async ({ owner }) => {
    const word = `l${randomUUID().slice(0, 8)}`;
    for (const name of ["Autumn", "Winter"]) await made(owner, `${name} ${word}.txt`, "text");
    const search = await held(owner, "**/v2/query/files.search", (text) => text.endsWith("autumn"));
    const page = await owner.open("/drive");
    const field = view(page).getByRole("searchbox", { name: "Find files by name" });
    const found = view(page).getByRole("list", { name: "Files that were found" });
    await field.fill(word);
    await expect(found.getByRole("listitem")).toHaveCount(2);
    // What doesn't fit goes at once, and not only with the answer.
    const late = page.waitForResponse((answer) =>
      answer.request().postData()?.includes(`${word} autumn`),
    );
    await field.fill(`${word} autumn`);
    await expect.poll(() => search.asked).toContain(`${word} autumn`);
    await expect(found.getByRole("listitem")).toHaveCount(1);
    await expect(found).toContainText("Autumn");
    await field.fill(`${word} winter`);
    await expect(found).toContainText("Winter");
    search.open();
    await late;
    await expect(found.getByRole("listitem")).toHaveCount(1);
    await expect(found).toContainText("Winter");
  });

  test("a viewer that can't be loaded says so, and can be tried again", async ({ owner }) => {
    const steps = [typed(0, "Still here")];
    const { file } = await made(owner, fresh("Late", "docx"), "docx", steps);
    await stage(owner.context, "lose", { file: "part-paper" });
    const page = await owner.open(`/drive/${file}`);
    await expect(view(page).getByText(/^This part of Aulora couldn't be loaded/)).toBeVisible();
    // What is said about the file is there all the same.
    await expect(view(page).getByRole("button", { name: "Save to disk" })).toBeVisible();
    await stage(owner.context, "lose");
    await press(view(page), "Try again");
    await expect(view(page).getByText("Still here")).toBeVisible();
  });
});
