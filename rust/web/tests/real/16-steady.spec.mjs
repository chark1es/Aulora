// A page stays the same page while something changes on it. If its buttons and fields are
// replaced by new ones, a press does nothing and whoever writes loses the focus. The same
// for a note is in 7-notes.spec.mjs.
import { randomUUID } from "node:crypto";
import { composer, expect, heading, row, test, view } from "./people.mjs";

const short = () => randomUUID().slice(0, 8);

/** Makes a change, waits until the page shows it, and says which controls were replaced. */
async function replaced(page, change, shown) {
  const held = await page.evaluate(() => {
    const kinds = ":is(button, input, textarea, select)";
    window.held = [...document.querySelectorAll(`[data-view]:not([inert]) ${kinds}`)];
    return window.held.length;
  });
  expect(held).toBeGreaterThan(0);
  await change();
  await expect(shown).toBeVisible();
  return page.evaluate(() =>
    window.held
      .filter((one) => !one.isConnected)
      .map((one) => one.getAttribute("aria-label") || one.textContent || one.id),
  );
}

test("a board and an open card stay while others work on them", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: `Steady ${short()}` });
  const add = (title) => owner.run("board.create_card", { board, column: "todo", title });
  const card = await add("Mend the gate");
  const page = await owner.open(`/board/${board}`);
  const link = (name) => view(page).getByRole("link", { name, exact: true });
  await expect(link("Mend the gate")).toBeVisible();
  expect(await replaced(page, () => add("Count the posts"), link("Count the posts"))).toEqual([]);

  await page.goto(`/board/${board}/card/${card}`);
  await expect(view(page).getByRole("textbox", { name: "Comment on this card" })).toBeVisible();
  const say = () => owner.run("board.add_comment", { card, body: "The hinge is here", mentions: [] });
  expect(await replaced(page, say, view(page).getByText("The hinge is here"))).toEqual([]);
  await owner.run("board.delete", { board });
});

test("a file stays while it is renamed elsewhere", async ({ owner }) => {
  const page = await owner.open("/drive");
  const [name, next] = [`Before ${short()}.txt`, `After ${short()}.txt`];
  const file = { name, mimeType: "text/plain", buffer: Buffer.from("Bring tar") };
  await view(page).getByLabel("Add files", { exact: true }).setInputFiles([file]);
  await view(page).getByRole("link", { name, exact: true }).click();
  await expect(heading(page)).toHaveText(name);
  await expect(view(page).getByRole("group", { name: "Text of the file" })).toHaveText("Bring tar");
  const id = page.url().split("/").at(-1);
  const rename = () => owner.run("files.rename", { file: id, name: next });
  const shown = view(page).getByRole("heading", { level: 1, name: next });
  expect(await replaced(page, rename, shown)).toEqual([]);
});

test("a channel and the list of roles stay while something is added", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("steady");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  const say = () => owner.say(id, "The snow is melting");
  expect(await replaced(page, say, row(page, "The snow is melting"))).toEqual([]);

  await page.goto("/admin/roles");
  await expect(view(page).getByRole("textbox", { name: "New role" })).toBeVisible();
  const name = `Wardens ${short()}`;
  const make = () => owner.run("access.create_role", { name, permissions: "0" });
  const change = view(page).getByRole("button", { name: `Change ${name}` });
  expect(await replaced(page, make, change)).toEqual([]);
});
