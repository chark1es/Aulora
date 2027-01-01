// Notes: the library, and two people who write at the same time.
import { randomUUID } from "node:crypto";
import { expect, heading, phone, stage, test, view } from "./people.mjs";

const press = (within, name) => within.getByRole("button", { name, exact: true }).click();
const words = (page) => view(page).getByRole("textbox", { name: "Text, with Markdown" });
const list = (page, name) => view(page).getByRole("list", { name, exact: true });
const places = (page) => view(page).getByRole("navigation", { name: "Folders and tags" });
const place = (page, name) => places(page).getByRole("button", { name: new RegExp(`^${name}\\b`) });
const text = async (person, note) => (await person.ask("notes.note", { note })).body;

const withNotes = test.extend({
  /** Makes a note with a title of its own. */
  write: async ({ owner }, use) => {
    await owner.run("access.set_addon", { addon: "notes", enabled: true });
    const made = [];
    await use(async (title, body = "", more = {}) => {
      const name = `${title} ${randomUUID().slice(0, 8)}`;
      const id = await owner.run("notes.create", { title: name, body, ...more });
      made.push(id);
      return { id, title: name };
    });
    for (const note of made) await owner.run("notes.delete", { note }).catch(() => null);
  },
  /** Puts something back once the test is over, also after one that failed. */
  onEnd: async ({ owner }, use) => {
    const all = [];
    await use((does) => all.push(does));
    expect(owner.user).toBeTruthy();
    for (const does of all) await does();
  },
});

/** Theo may see, make and change notes. */
async function writer(owner, member) {
  const theo = await member("Theo Park");
  const permissions = String((1n << 34n) | (1n << 35n) | (1n << 36n));
  const role = await owner.run("access.create_role", { name: "Scribes", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });
  return theo;
}

withNotes("a note is made, written and filed", async ({ owner, member, write }) => {
  const theo = await writer(owner, member);
  await write("Already here");
  const page = await owner.open("/notes");
  await expect(heading(page)).toHaveText("Notes");
  const folder = `Trips ${randomUUID().slice(0, 8)}`;
  await press(view(page), "New folder");
  await page.getByRole("dialog").getByRole("textbox", { name: "Name" }).fill(folder);
  await press(page.getByRole("dialog"), "Create");
  await place(page, folder).click();
  await press(view(page), "New note");
  await page.getByRole("dialog").getByRole("textbox", { name: "Title" }).fill("Autumn");
  await press(page.getByRole("dialog"), "Create");
  await expect(heading(page)).toHaveText("Autumn");
  const id = page.url().split("/").at(-1);

  await press(view(page), "Edit");
  await expect(words(page)).toBeFocused();
  await words(page).fill("Bring maps");
  // It saves itself.
  await expect(view(page).getByText("Saved", { exact: true })).toBeVisible();
  expect(await text(owner, id)).toBe("Bring maps");
  // The buttons mark what is chosen, and the browser's undo takes it back.
  await words(page).evaluate((area) => area.setSelectionRange(6, 10));
  await press(view(page), "Bold");
  await expect(words(page)).toHaveValue("Bring **maps**");
  await words(page).press("ControlOrMeta+z");
  await expect(words(page)).toHaveValue("Bring maps");
  await press(view(page), "Redo");
  await expect(words(page)).toHaveValue("Bring **maps**");
  await press(view(page), "Undo");
  await expect(words(page)).toHaveValue("Bring maps");
  // Keys as in 1.x, and what they choose is ready to be written over.
  await words(page).press("ControlOrMeta+Shift+Digit7");
  await expect(words(page)).toHaveValue("1. Bring maps");
  await press(view(page), "Numbered list");
  await expect(words(page)).toHaveValue("Bring maps");
  await words(page).evaluate((area) => area.setSelectionRange(6, 10));
  await words(page).press("ControlOrMeta+k");
  await page.keyboard.type("https://a.example/map");
  await expect(words(page)).toHaveValue("Bring [maps](https://a.example/map)");
  await press(view(page), "Preview");
  const preview = view(page).getByRole("region", { name: "Preview" });
  await expect(preview).toHaveText("Bring maps (https://a.example/map)");
  await expect(preview.getByRole("link")).toHaveAttribute("href", "https://a.example/map");
  await press(view(page), "Preview");
  await words(page).fill("## Things\n\n- [ ] maps\n- [ ] **rope**");
  await press(view(page), "Done");
  await expect(view(page).getByRole("heading", { name: "Things" })).toBeVisible();

  // Someone else ticks two boxes, one right after the other.
  const theirs = await theo.open(`/notes/${id}`);
  const box = (page, name) => view(page).getByRole("checkbox", { name });
  await box(theirs, "maps").click();
  await box(theirs, "rope").click();
  await expect(box(page, "rope")).toBeChecked();
  await expect(box(page, "maps")).toBeChecked();
  expect(await text(owner, id)).toBe("## Things\n\n- [x] maps\n- [x] **rope**");

  await theirs.goto("/notes");
  await place(theirs, folder).click();
  await expect(list(theirs, folder).getByRole("link")).toHaveText(["Autumn"]);
  await press(view(theirs), "Actions for Autumn");
  await theirs.getByRole("dialog").getByLabel("Folder").selectOption({ label: "No folder" });
  await press(theirs.getByRole("dialog"), "Archive");
  await press(theirs.getByRole("dialog"), "Close");
  await expect(view(theirs).getByText("There is no note here.")).toBeVisible();
  await place(theirs, "Archived").click();
  await expect(list(theirs, "Archived").getByRole("link", { name: "Autumn" })).toBeVisible();
  await owner.run("notes.delete", { note: id });
  await expect(heading(page)).toHaveText("Not available");
});

withNotes("a list goes by what someone chose, also after the page was closed", async ({
  owner,
  write,
}) => {
  const name = `Sorted ${randomUUID().slice(0, 8)}`;
  const folder = await owner.run("notes.create_folder", { name });
  const rope = await write("Rope", "", { folder });
  const accounts = await write("accounts", "", { folder });
  // Now the first one is the one that changed last.
  await owner.run("notes.update", { note: rope.id, revision: 0, body: "two" });
  const page = await owner.open("/notes");
  await place(page, name).click();
  const links = list(page, name).getByRole("link");
  const sort = view(page).getByLabel("Sort by");
  const [first, second] = [rope.title, accounts.title];
  await expect(links).toHaveText([first, second]);
  await sort.selectOption({ label: "Title (A–Z)" });
  await expect(links).toHaveText([second, first]);
  await page.reload();
  await place(page, name).click();
  await expect(sort).toHaveValue("title");
  await expect(links).toHaveText([second, first]);
  await sort.selectOption({ label: "Recently updated" });
  await expect(links).toHaveText([first, second]);
  await sort.selectOption({ label: "Recently created" });
  await expect(links).toHaveText([second, first]);
  await expect(list(page, name).getByText(/ · Created /)).toHaveCount(2);
  await sort.selectOption({ label: "Recently updated" });
  for (const { id } of [rope, accounts]) await owner.run("notes.delete", { note: id });
  await owner.run("notes.delete_folder", { folder });
});

withNotes("writing goes on while the library changes, and after each save", async ({
  owner,
  write,
}) => {
  const { id, title } = await write("Unbroken");
  const heard = [];
  owner.context.on("page", (page) =>
    page.on("websocket", (socket) =>
      socket.on("framereceived", ({ payload }) => heard.push(String(payload))),
    ),
  );
  const page = await owner.open(`/notes/${id}`);
  await expect(heading(page)).toHaveText(title);
  // This line is from the list, which can come after the note.
  await expect(view(page).getByText(/^Without a folder/)).toBeVisible();
  await press(view(page), "Edit");
  await expect(words(page)).toBeFocused();
  const field = await words(page).elementHandle();
  const elsewhere = await write("Elsewhere");
  await expect.poll(() => heard.some((one) => one.includes(elsewhere.title))).toBe(true);
  await page.keyboard.type("Bring maps");
  await expect(words(page)).toHaveValue("Bring maps");
  await expect.poll(() => text(owner, id)).toBe("Bring maps");
  // One's own save is a change in the library too.
  await page.keyboard.type(" and rope");
  await expect(words(page)).toHaveValue("Bring maps and rope");
  await expect.poll(() => text(owner, id)).toBe("Bring maps and rope");
  // It is still the same field, so the browser's undo and a phone's keyboard stay too.
  expect(await field.evaluate((one) => one === document.activeElement)).toBe(true);
});

withNotes("two people write in one note, and nothing is lost", async ({ owner, member, write }) => {
  const theo = await writer(owner, member);
  const { id, title } = await write("Plan", "one\ntwo\nthree");
  const [mine, theirs] = [await owner.open(`/notes/${id}`), await theo.open(`/notes/${id}`)];
  for (const page of [mine, theirs]) {
    await expect(heading(page)).toHaveText(title);
    await press(view(page), "Edit");
  }
  // Different parts: both are kept, and the other's shows up while writing.
  await view(mine).getByRole("textbox", { name: "Title" }).fill(`${title} B`);
  await words(theirs).fill("one\ntwo\nthree\nfour");
  await expect(words(mine)).toHaveValue("one\ntwo\nthree\nfour");
  await expect(view(theirs).getByRole("textbox", { name: "Title" })).toHaveValue(`${title} B`);
  // The same part, while one of them is offline.
  await stage(owner.context, "mute", { on: true });
  await words(theirs).fill("one\n2\nthree\nfour");
  await theirs.waitForTimeout(2_000);
  await stage(owner.context, "mute", { on: false });
  const { summary } = await owner.ask("notes.note", { note: id });
  await owner.run("notes.update", { note: id, revision: summary.revision, body: "one\nTWO" });
  await expect(view(theirs).getByText(/^Someone else has changed this meanwhile/)).toBeVisible();
  const changes = view(theirs).getByRole("list", { name: "Changes" });
  await expect(changes).toContainText("TWO");
  await expect(words(theirs)).toHaveValue("one\n2\nthree\nfour");
  // It is still there after the page was closed.
  await theirs.reload();
  await expect(words(theirs)).toHaveValue("one\n2\nthree\nfour");
  await press(view(theirs), "Keep mine");
  await expect.poll(() => text(owner, id)).toBe("one\n2\nthree\nfour");
  await press(view(theirs), "Done");
  await expect(words(theirs)).toHaveCount(0);
});

withNotes("whoever takes their change back sees what the other one wrote", async ({ owner, member, write }) => {
  const theo = await writer(owner, member);
  const { id } = await write("Undone", "one");
  const page = await theo.open(`/notes/${id}`);
  await press(view(page), "Edit");
  const { summary } = await owner.ask("notes.note", { note: id });
  // The other one is faster than a save that is on its way.
  await stage(owner.context, "slow", { ms: 4_000 });
  await words(page).fill("mine");
  await page.waitForTimeout(2_000);
  await owner.run("notes.update", { note: id, revision: summary.revision, body: "theirs" });
  const asks = view(page).getByText(/^Someone else has changed this meanwhile/);
  await expect(asks).toBeVisible();
  await stage(owner.context, "slow");
  // That save has no answer yet, and it is about words that nobody wants any more.
  await words(page).fill("one");
  await expect(words(page)).toHaveValue("theirs");
  await expect(asks).toHaveCount(0);
  await words(page).fill("theirs and mine");
  await expect.poll(() => text(owner, id)).toBe("theirs and mine");
});

withNotes("the same note in two tabs of one person loses nothing of either", async ({ owner, write }) => {
  const { id, title } = await write("Two tabs", "one\ntwo\nthree");
  const [first, second] = [await owner.open(`/notes/${id}`), await owner.open(`/notes/${id}`)];
  for (const page of [first, second]) {
    await expect(heading(page)).toHaveText(title);
    await press(view(page), "Edit");
  }
  // Without waiting for each other. The whole text is one part, so whichever is saved second
  // is asked, and nothing goes without an answer.
  const written = new Map([
    [first, "ONE\ntwo\nthree"],
    [second, "one\ntwo\nTHREE"],
  ]);
  for (const [page, body] of written) await words(page).fill(body);
  const asks = (page) => view(page).getByText(/^Someone else has changed this meanwhile/);
  await expect.poll(async () => (await asks(first).count()) + (await asks(second).count())).toBe(1);
  const asked = (await asks(first).count()) === 1 ? first : second;
  const other = asked === first ? second : first;
  await expect(words(asked)).toHaveValue(written.get(asked));
  expect(await text(owner, id)).toBe(written.get(other));
  // It shows what the other one wrote, so both can be put together.
  const theirs = asked === first ? "THREE" : "ONE";
  await expect(view(asked).getByRole("list", { name: "Changes" })).toContainText(theirs);
  await words(asked).fill("ONE\ntwo\nTHREE");
  await press(view(asked), "Keep mine");
  await expect.poll(() => text(owner, id)).toBe("ONE\ntwo\nTHREE");
  for (const page of [first, second]) {
    await expect(words(page)).toHaveValue("ONE\ntwo\nTHREE");
    await expect(asks(page)).toHaveCount(0);
  }
});

withNotes("a change that is undone during its save is undone for everybody", async ({
  owner,
  write,
}) => {
  const { id, title } = await write("Undone", "one");
  const page = await owner.open(`/notes/${id}`);
  await expect(heading(page)).toHaveText(title);
  await press(view(page), "Edit");
  await stage(owner.context, "slow", { ms: 3_000 });
  await words(page).fill("one two");
  // It saves itself after 1.5 seconds, and the server hears of that 3 seconds later.
  await page.waitForTimeout(2_500);
  await words(page).fill("one");
  await press(view(page), "Done");
  await expect(words(page)).toBeVisible();
  await expect.poll(() => text(owner, id), { timeout: 15_000 }).toBe("one two");
  await expect.poll(() => text(owner, id), { timeout: 15_000 }).toBe("one");
  await expect(words(page)).toHaveCount(0, { timeout: 15_000 });
  await stage(owner.context, "slow");
  await page.reload();
  await expect(view(page).getByText("one", { exact: true })).toBeVisible();
  await press(view(page), "Edit");
  await expect(words(page)).toHaveValue("one");
});

withNotes("half a word of a Japanese keyboard stays in this browser", async ({ owner, write }) => {
  const { id, title } = await write("Kana", "one");
  const page = await owner.open(`/notes/${id}`);
  await expect(heading(page)).toHaveText(title);
  await press(view(page), "Edit");
  // As a keyboard does it that composes. No browser lets a test use a real one.
  const compose = (kind, value) =>
    words(page).evaluate(
      (area, [kind, value]) => {
        const event = (name) => new CompositionEvent(name, { bubbles: true, data: "" });
        if (kind === "compositionstart") area.dispatchEvent(event(kind));
        if (area.value !== value) {
          area.value = value;
          area.dispatchEvent(new InputEvent("input", { bubbles: true, isComposing: true }));
        }
        if (kind === "compositionend") area.dispatchEvent(event(kind));
      },
      [kind, value],
    );
  await compose("compositionstart", "one か");
  await page.waitForTimeout(3_000);
  expect(await text(owner, id)).toBe("one");
  // The word is done as it was, without another letter.
  await compose("compositionend", "one か");
  await expect.poll(() => text(owner, id)).toBe("one か");
});

withNotes("what is open in the history stays open when something changes", async ({ owner, write }) => {
  const { id, title } = await write("Ledger", "ten\ntwenty");
  await owner.run("notes.update", { note: id, revision: 0, body: "ten\nthirty" });
  const page = await owner.open(`/notes/${id}/history`);
  await expect(heading(page)).toHaveText(`History of ${title}`);
  const entries = list(page, "Changes of this note").locator("> li");
  await expect(entries).toHaveCount(2);
  const button = await entries.first().getByRole("button").first().elementHandle();
  await button.click();
  const changes = view(page).getByRole("list", { name: "Changes", exact: true });
  await expect(changes).toContainText("Removed: twenty");
  // The list of notes changes first, and the note itself after that.
  await write("Another");
  const { summary } = await owner.ask("notes.note", { note: id });
  await owner.run("notes.update", { note: id, revision: summary.revision, body: "ten\nforty" });
  await expect(entries).toHaveCount(3);
  await expect(changes).toHaveCount(1);
  await expect(changes).toContainText("Removed: twenty");
  expect(await button.evaluate((one) => one.isConnected && one.getAttribute("aria-expanded"))).toBe("true");
});

withNotes("an older answer takes nothing out of the history again", async ({ owner, write }) => {
  const { id } = await write("Diary", "one");
  await owner.run("notes.update", { note: id, revision: 0, body: "two" });
  const [asked, gate] = [Promise.withResolvers(), Promise.withResolvers()];
  let isFirst = true;
  await owner.context.route("**/v2/query/notes.history", async (route) => {
    if (!isFirst) return route.continue();
    isFirst = false;
    const response = await route.fetch();
    asked.resolve();
    await gate.promise;
    await route.fulfill({ response });
  });
  const page = await owner.open(`/notes/${id}/history`);
  await asked.promise;
  const { summary } = await owner.ask("notes.note", { note: id });
  await owner.run("notes.update", { note: id, revision: summary.revision, body: "three" });
  const entries = list(page, "Changes of this note").locator("> li");
  await expect(entries).toHaveCount(3);
  const answered = page.waitForResponse("**/v2/query/notes.history");
  gate.resolve();
  await answered;
  await page.waitForTimeout(500);
  await expect(entries).toHaveCount(3);
});

withNotes.describe("while the new text of a note is still coming", () => {
  // The browser may keep what goes through a service worker from the test.
  withNotes.use({ serviceWorkers: "block" });

  withNotes("nobody deletes a text that they haven't seen", async ({ owner, write }) => {
    const { id } = await write("Cabin", "The old way in");
    const path = "**/v2/query/notes.note";
    const gate = Promise.withResolvers();
    let isLate = false;
    await owner.context.route(path, async (route) => {
      if (isLate) await gate.promise;
      await route.continue();
    });
    const page = await owner.open(`/notes/${id}`);
    await expect(view(page).getByText("The old way in", { exact: true })).toBeVisible();
    // The list hears of the change at once, and then the page asks for the text.
    isLate = true;
    const asked = page.waitForRequest(path);
    await owner.run("notes.update", { note: id, revision: 0, body: "The new way in" });
    await asked;
    const dialog = page.getByRole("dialog");
    const remove = async () => {
      await press(view(page), "Folder, tags and more");
      await press(dialog, "Delete");
      await press(dialog, "Delete the note");
    };
    await remove();
    await expect(page.getByText(/^Someone else has changed this meanwhile/).first()).toBeVisible();
    expect(await text(owner, id)).toBe("The new way in");
    // On a phone it stands over the page's own buttons until somebody has read it.
    await press(page, "Dismiss");
    gate.resolve();
    await expect(view(page).getByText("The new way in", { exact: true })).toBeVisible();
    await remove();
    await expect(page).toHaveURL(/\/notes$/);
  });
});

withNotes.describe("while the first text of a note is still coming", () => {
  // The browser may keep what goes through a service worker from the test.
  withNotes.use({ serviceWorkers: "block" });

  withNotes("its page deletes nothing, also beside a draft from before", async ({ owner, write }) => {
    const { id } = await write("Loft", "The old way in");
    const page = await owner.open(`/notes/${id}`);
    await press(view(page), "Edit");
    // Without a title nothing of it is saved, so this stays in the browser.
    await view(page).getByRole("textbox", { name: "Title" }).fill("");
    await words(page).fill("My own way in");
    await page.waitForTimeout(1_000);
    const path = "**/v2/query/notes.note";
    const gate = Promise.withResolvers();
    let fails = true;
    await owner.context.route(path, async (route) => {
      const json = { code: "unavailable", message: "Not now." };
      if (fails) return route.fulfill({ status: 503, json });
      await gate.promise;
      // The page that asked can be gone by then.
      await route.continue().catch(() => null);
    });
    await owner.run("notes.update", { note: id, revision: 0, body: "The new way in" });
    const dialog = page.getByRole("dialog");
    const remove = dialog.getByRole("button", { name: "Delete", exact: true });
    const sure = dialog.getByRole("button", { name: "Delete the note", exact: true });
    const isShut = async () => {
      await expect(words(page)).toHaveValue("My own way in");
      await press(view(page), "Folder, tags and more");
      await expect(remove).toHaveAttribute("aria-disabled", "true");
      await expect(dialog).toContainText("You can delete this note once its text is here.");
      await remove.dispatchEvent("click");
      await page.waitForTimeout(500);
      await expect(sure).toHaveCount(0);
    };
    // The list knows the new revision, and the text can't be read.
    await page.reload();
    await expect(view(page).getByText("Not now.")).toBeVisible();
    await isShut();
    // Or it takes its time.
    fails = false;
    const asked = page.waitForRequest(path);
    await page.reload();
    await asked;
    await isShut();
    expect(await text(owner, id)).toBe("The new way in");
    gate.resolve();
    await expect(remove).toHaveAttribute("aria-disabled", "false");
    await press(dialog, "Delete");
    await sure.click();
    await expect(page).toHaveURL(/\/notes$/);
    await expect(text(owner, id)).rejects.toThrow();
  });
});

withNotes("whoever makes something new makes it once, and loses nothing that they write meanwhile", async ({
  owner,
}) => {
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const named = (name) => `${name} ${randomUUID().slice(0, 8)}`;
  const made = async (title) => {
    const { notes } = await owner.ask("notes.list", {});
    return notes.filter((note) => note.title === title).map((note) => note.id);
  };
  // Each answer takes its time here.
  test.setTimeout(180_000);
  const late = { timeout: 30_000 };
  const page = await owner.open("/notes");
  const dialog = page.getByRole("dialog");
  const title = dialog.getByRole("textbox", { name: "Title" });
  await expect(heading(page)).toHaveText("Notes");
  await stage(owner.context, "slow", { ms: 3_000, files: false });

  // Two quick presses.
  const twice = named("Twice");
  await press(view(page), "New note");
  await title.fill(twice);
  await title.press("Enter");
  await title.press("Enter");
  await expect(dialog).toContainText(`Creating “${twice}”…`);
  await expect(heading(page)).toHaveText(twice, late);
  await page.waitForTimeout(3_500);
  expect(await made(twice)).toHaveLength(1);

  // A name that is corrected while the first one is on its way.
  const [wrong, right] = [named("Autmn"), named("Autumn")];
  await view(page).getByRole("link", { name: "All notes" }).click();
  await press(view(page), "New note");
  await title.fill(wrong);
  await title.press("Enter");
  await title.fill(right);
  await expect(dialog).toContainText(`“${wrong}” is there now. What you have written since then isn't.`, late);
  await expect(title).toHaveValue(right);
  await expect(page).toHaveURL(/\/notes$/);
  await title.press("Enter");
  await expect(heading(page)).toHaveText(right, late);

  // Somebody closes the form, and begins with the next note.
  const [first, second] = [named("First"), named("Second")];
  await view(page).getByRole("link", { name: "All notes" }).click();
  await press(view(page), "New note");
  await title.fill(first);
  await title.press("Enter");
  await press(dialog, "Close");
  await press(view(page), "New note");
  await title.fill(second);
  await expect(dialog).toContainText(`“${first}” is there now.`, late);
  await expect(title).toHaveValue(second);
  await expect(page).toHaveURL(/\/notes$/);
  await press(dialog, "Close");
  for (const name of [twice, wrong, right, first]) {
    const ids = await made(name);
    expect(ids).toHaveLength(1);
    await owner.run("notes.delete", { note: ids[0] });
  }
  expect(await made(second)).toHaveLength(0);

  // The same for folders and tags.
  const field = dialog.getByRole("textbox", { name: "Name" });
  const folder = named("Huts");
  await press(view(page), "New folder");
  await field.fill(folder);
  await field.press("Enter");
  await field.press("Enter");
  await expect(dialog).toHaveCount(0, late);
  await page.waitForTimeout(3_500);
  await expect(place(page, folder)).toHaveCount(1);
  const [soon, later] = [named("Soon"), named("Later")];
  await press(view(page), "New tag");
  await field.fill(soon);
  await field.press("Enter");
  await field.fill(later);
  await expect(dialog).toContainText(`“${soon}” is there now.`, late);
  await expect(field).toHaveValue(later);
  await press(dialog, "Close");
  await expect(place(page, soon)).toHaveCount(1);
  await expect(place(page, later)).toHaveCount(0);
  await stage(owner.context, "slow");
});

withNotes("whoever may only delete reaches folders and tags too", async ({ owner, member, onEnd, write }) => {
  const { title } = await write("Ladder");
  const word = randomUUID().slice(0, 8);
  const folder = `Old huts ${word}`;
  const tag = `Worn ${word}`;
  await owner.run("notes.create_folder", { name: folder });
  await owner.run("notes.create_tag", { name: tag, color: "#c2410c" });
  const theo = await member("Theo Park");
  // Every member may make and change notes in a new workspace.
  const everyone = (permissions) =>
    owner.run("access.set_role_permissions", { role: "everyone", permissions });
  const before = (await theo.ask("access.explain", { scope: { type: "workspace" } })).permissions;
  await everyone(String(BigInt(before) & ~((1n << 35n) | (1n << 36n))));
  onEnd(() => everyone(before));
  const page = await theo.open("/notes");
  const actions = view(page).getByRole("button", { name: /^Actions for/ });
  // So far Theo only reads, and there is nothing to choose from.
  await expect(list(page, "All notes").getByRole("link", { name: title })).toBeVisible();
  await expect(place(page, folder)).toBeVisible();
  await expect(actions).toHaveCount(0);
  const permissions = String((1n << 34n) | (1n << 37n));
  const role = await owner.run("access.create_role", { name: "Cleaners", permissions });
  await owner.run("access.assign_role", { user: theo.user, role });

  const dialog = page.getByRole("dialog");
  for (const [name, does] of [
    [`Actions for the folder ${folder}`, "Delete the folder"],
    [`Actions for the tag ${tag}`, "Delete the tag"],
  ]) {
    await press(places(page), name);
    await expect(dialog.getByRole("textbox")).toHaveCount(0);
    await press(dialog, does);
    await expect(dialog).toHaveCount(0);
    await expect(places(page).getByRole("button", { name })).toHaveCount(0);
  }
  await expect(place(page, folder)).toHaveCount(0);
  await expect(place(page, tag)).toHaveCount(0);
  await press(view(page), `Actions for ${title}`);
  await expect(dialog.getByRole("button", { name: "Delete", exact: true })).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Archive" })).toHaveCount(0);
});

withNotes("a box is ticked where it was seen, or not at all", async ({ owner, write }) => {
  const { id, title } = await write("Packing", "- [ ] maps\n- [ ] rope");
  const page = await owner.open(`/notes/${id}`);
  await expect(heading(page)).toHaveText(title);
  const box = (name) => view(page).getByRole("checkbox", { name, exact: true });
  await expect(box("maps")).toBeVisible();
  const elsewhere = async (body) => {
    const { summary } = await owner.ask("notes.note", { note: id });
    await owner.run("notes.update", { note: id, revision: summary.revision, body });
  };
  // The click is on its way while another task comes to stand in the same place.
  await stage(owner.context, "slow", { ms: 3_000, files: false });
  await box("maps").click();
  await elsewhere("- [ ] boat\n- [ ] maps\n- [ ] rope");
  await expect.poll(() => text(owner, id), { timeout: 20_000 }).toBe("- [ ] boat\n- [x] maps\n- [ ] rope");
  // This time it is another task by then.
  await expect(box("rope")).toBeVisible();
  await expect(box("maps")).toBeChecked();
  await box("rope").click();
  await elsewhere("- [ ] boat\n- [x] maps\n- [ ] knot");
  await expect(page.getByText(/^Someone else has just changed this text/)).toBeVisible({ timeout: 20_000 });
  expect(await text(owner, id)).toBe("- [ ] boat\n- [x] maps\n- [ ] knot");
  await stage(owner.context, "slow");
});

withNotes("an earlier version doesn't replace what nobody has seen", async ({ owner, write }) => {
  const { id } = await write("Recipe", "flour\nwater");
  await owner.run("notes.update", { note: id, revision: 0, body: "flour\nmilk" });
  const page = await owner.open(`/notes/${id}/history`);
  const entries = list(page, "Changes of this note").locator("> li");
  await expect(entries).toHaveCount(2);
  const first = entries.last();
  await first.getByRole("button").first().click();
  await press(first, "Bring this version back");
  // Somebody writes while the question stands there.
  const { summary } = await owner.ask("notes.note", { note: id });
  await owner.run("notes.update", { note: id, revision: summary.revision, body: "flour\nmilk\nsalt" });
  await expect(entries).toHaveCount(3);
  await press(page.getByRole("dialog"), "Bring it back");
  await expect(page.getByText(/^Someone else has just changed this text/)).toBeVisible();
  expect(await text(owner, id)).toBe("flour\nmilk\nsalt");
  await press(entries.last(), "Bring this version back");
  await press(page.getByRole("dialog"), "Bring it back");
  await expect.poll(() => text(owner, id)).toBe("flour\nwater");
});

withNotes("an earlier version is compared and brought back", async ({ owner, write }) => {
  const { id, title } = await write("Recipe", "flour\nwater\nsalt");
  await owner.run("notes.update", { note: id, revision: 0, body: "flour\nmilk\nsalt" });
  const page = await owner.open(`/notes/${id}`);
  await view(page).getByRole("link", { name: "History" }).click();
  await expect(heading(page)).toHaveText(`History of ${title}`);
  const entries = list(page, "Changes of this note").locator("> li");
  await expect(entries).toHaveCount(2);
  await entries.first().getByRole("button").first().click();
  const changes = entries.first().getByRole("list", { name: "Changes" });
  await expect(changes).toContainText("Removed: water");
  await expect(changes).toContainText("Added: milk");
  await entries.last().getByRole("button").first().click();
  await press(entries.last(), "Bring this version back");
  await press(page.getByRole("dialog"), "Bring it back");
  await expect(heading(page)).toHaveText(title);
  await expect(view(page).getByText("water")).toBeVisible();
  expect(await text(owner, id)).toBe("flour\nwater\nsalt");
});

withNotes("notes are found by their words, and dragged into a folder", async ({ owner, write }) => {
  const word = `marmot${randomUUID().slice(0, 6)}`;
  const { id, title } = await write("Sightings", `We saw a ${word} today`);
  const folder = await owner.run("notes.create_folder", { name: `Animals ${word}` });
  const page = await owner.open("/notes");
  await press(view(page), "Search");
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Words in a note" }).fill(word.slice(0, 9));
  await press(dialog, "Search");
  await expect(dialog.getByText(/^One note was found/)).toBeVisible();
  await dialog.getByRole("link", { name: title }).click();
  await expect(heading(page)).toHaveText(title);
  await view(page).getByRole("link", { name: "All notes" }).click();
  if (!phone()) {
    await list(page, "All notes")
      .getByRole("link", { name: title })
      .dragTo(place(page, `Animals ${word}`));
    await expect
      .poll(async () => (await owner.ask("notes.note", { note: id })).summary.folder)
      .toBe(folder);
    await expect(place(page, `Animals ${word}`)).toContainText("1");
  }
  // What was found goes too, also while the search is open.
  await press(view(page), "Search");
  await dialog.getByRole("textbox", { name: "Words in a note" }).fill(word.slice(0, 9));
  await press(dialog, "Search");
  await expect(dialog.getByRole("link", { name: title })).toBeVisible();
  await owner.run("access.set_addon", { addon: "notes", enabled: false });
  await expect(view(page).getByText("You can't see any notes.")).toBeVisible();
  await expect(page.getByText(title)).toHaveCount(0);
  await expect(page.getByText(word)).toHaveCount(0);
  await expect(dialog).toHaveCount(0);
  // The same page has them again once they are back, and the search begins anew.
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  await expect(list(page, "All notes").getByRole("link", { name: title })).toBeVisible();
  await expect(view(page).getByText("You can't see any notes.")).toHaveCount(0);
  await press(view(page), "Search");
  await expect(dialog.getByRole("textbox", { name: "Words in a note" })).toBeVisible();
  await expect(dialog.getByRole("link")).toHaveCount(0);
});

withNotes("a text that is too long to be stored with its words isn't lost with the notes", async ({
  owner,
  member,
  write,
}) => {
  const theo = await writer(owner, member);
  const { id } = await write("Rain", "Written by Mira");
  const page = await theo.open(`/notes/${id}`);
  await press(view(page), "Edit");
  // The draft would have it twice, which is more than the store takes. The server doesn't take
  // it either, so nothing of it is saved meanwhile.
  await words(page).fill(`Written by Mira\n${"🌧".repeat(140_000)}`);
  await owner.run("access.set_addon", { addon: "notes", enabled: false });
  await expect(heading(page)).toHaveText("Not available");
  const left = view(page).getByRole("group", { name: "What you wrote" });
  await expect.poll(async () => (await left.textContent()).trim().length).toBe(280_000);
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
});

withNotes("whoever loses the notes can copy what they hadn't saved", async ({ owner, member, write }) => {
  const theo = await writer(owner, member);
  const { id, title } = await write("Hut", "Written by Mira");
  const page = await theo.open(`/notes/${id}`);
  await expect(heading(page)).toHaveText(title);
  await press(view(page), "Edit");
  await words(page).fill("Written by Mira\nThe stove smokes");
  // Before it saves itself, which takes a second and a half.
  await owner.run("access.set_addon", { addon: "notes", enabled: false });
  await expect(heading(page)).toHaveText("Not available");
  // Only their own line. The others belong to a note that they may not see any more.
  await expect(page.getByRole("group", { name: "What you wrote" })).toHaveText(["The stove smokes"]);
  await expect(page.getByText(`“${title}” in the notes`, { exact: true })).toBeVisible();
  await expect(page.getByText("Written by Mira")).toHaveCount(0);

  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  await expect(heading(page)).toHaveText(title);
  // Longer than the pause after which a text saves itself: nothing leaves on its own any more.
  await page.waitForTimeout(3_000);
  expect(await text(owner, id)).toBe("Written by Mira");
  await press(view(page), "Edit");
  await expect(words(page)).toHaveValue("Written by Mira");
});

withNotes("a folder that someone else renamed is not renamed unseen", async ({ owner, write }) => {
  await write("Anything");
  const word = randomUUID().slice(0, 8);
  const folder = await owner.run("notes.create_folder", { name: `Trips ${word}` });
  const page = await owner.open("/notes");
  await press(places(page), `Actions for the folder Trips ${word}`);
  const dialog = page.getByRole("dialog");
  const name = dialog.getByRole("textbox", { name: "Name" });
  await name.fill(`Journeys ${word}`);
  await owner.run("notes.rename_folder", { folder, revision: 0, name: `Walks ${word}` });
  await expect(dialog.getByText(`Walks ${word}`)).toBeVisible();
  await expect(name).toHaveValue(`Journeys ${word}`);
  // The key does no more than the button, which isn't there now.
  await name.press("Enter");
  await expect(dialog.getByText(`Walks ${word}`)).toBeVisible();
  await press(dialog, "Replace it with mine");
  await expect(dialog).toHaveCount(0);
  await expect(place(page, `Journeys ${word}`)).toBeVisible();
  // One that hasn't seen that changes nothing.
  const late = { folder, revision: 1, parent: null };
  await expect(owner.run("notes.move_folder", late)).rejects.toThrow();
  await owner.run("notes.delete_folder", { folder });
});

withNotes("a tag that someone else changed keeps what only they changed", async ({ owner, write }) => {
  await write("Anything");
  const word = randomUUID().slice(0, 8);
  const tag = await owner.run("notes.create_tag", { name: `Soon ${word}`, color: "#c2410c" });
  const page = await owner.open("/notes");
  await press(places(page), `Actions for the tag Soon ${word}`);
  const dialog = page.getByRole("dialog");
  const name = dialog.getByRole("textbox", { name: "Name" });
  await name.fill(`Later ${word}`);
  const theirs = { tag, revision: 0, name: `Never ${word}`, color: "#1d4ed8" };
  await owner.run("notes.update_tag", theirs);
  await expect(dialog.getByText(`Never ${word}`)).toBeVisible();
  await expect(name).toHaveValue(`Later ${word}`);
  await press(dialog, "Replace it with mine");
  await expect(dialog).toHaveCount(0);
  await press(places(page), `Actions for the tag Later ${word}`);
  await expect(dialog.getByLabel("Color")).toHaveValue("#1d4ed8");
  await press(dialog, "Close");
  await expect(owner.run("notes.update_tag", theirs)).rejects.toThrow();
  await owner.run("notes.delete_tag", { tag });
});
