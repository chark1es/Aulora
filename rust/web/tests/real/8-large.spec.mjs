// A full board and a large library, as the server allows them.
import { expect, heading, measure, test, view } from "./people.mjs";

const CARDS = 500;
const NOTES = 2000;

/**
 * One of thousands of commands. Nobody does so much at once, so the server may say that it
 * is too often, and for how long. Then this waits, and tries it as a new operation. Every
 * other refusal fails the test.
 */
async function patiently(person, name, args) {
  for (;;) {
    try {
      return await person.run(name, args);
    } catch (error) {
      if (error.failure?.code !== "rate_limited") throw error;
      await new Promise((done) => setTimeout(done, error.failure.retryAfterMs ?? 1_000));
    }
  }
}
/** Runs all of these, a few at a time. */
async function all(jobs) {
  const left = jobs.entries();
  const work = async () => {
    for (const [, job] of left) await job();
  };
  await Promise.all(Array.from({ length: 16 }, work));
}
/** How long until this is on screen. */
async function took(name, act, seen) {
  const begun = Date.now();
  await act();
  await expect(seen).toBeVisible({ timeout: 30_000 });
  const time = Date.now() - begun;
  measure(name, time);
  return time;
}

test("a board with 500 cards opens and moves", async ({ owner }) => {
  test.setTimeout(180_000);
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: "Everything" });
  const columns = ["backlog", "todo", "progress", "done"];
  await all(
    Array.from({ length: CARDS }, (_, n) => () => {
      const column = columns[n % columns.length];
      return patiently(owner, "board.create_card", { board, column, title: `Card number ${n}` });
    }),
  );
  const page = await owner.open("/board");
  const cards = view(page).locator("[data-card]");
  const opened = await took(
    "board-500-open-ms",
    () => view(page).getByRole("link", { name: "Everything" }).click(),
    cards.first(),
  );
  await expect(cards).toHaveCount(CARDS);
  expect(opened).toBeLessThan(5_000);
  const card = cards.first();
  const title = (await card.getByRole("link").textContent()).trim();
  await card.getByRole("button", { name: `Move ${title}` }).focus();
  await took(
    "board-500-move-ms",
    () => page.keyboard.press("ArrowRight"),
    page.getByText(new RegExp(`^${title}: `)).first(),
  );
  const find = view(page).getByRole("textbox", { name: "Find a card by its title" });
  await find.fill("number 499");
  await expect(cards).toHaveCount(1);
  await owner.run("board.delete", { board });
  await expect(heading(page)).toHaveText("Not available");
});

test("a library with 2,000 notes opens and is filed", async ({ owner, member }) => {
  test.setTimeout(240_000);
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const folder = await owner.run("notes.create_folder", { name: "Everything" });
  // Other tests can have left a few.
  const { notes, next } = await owner.ask("notes.list", {});
  expect(next).toBeNull();
  // Four people write them, because one alone would have to wait for the server's limit.
  const people = [];
  for (const name of ["Theo", "Ada", "Juno", "Ravi"]) people.push(await member(`${name} Park`));
  const made = [];
  await all(
    Array.from({ length: NOTES - notes.length }, (_, n) => async () => {
      made.push(
        await patiently(people[n % people.length], "notes.create", {
          title: `Note number ${n}`,
          body: `Line ${n}`,
          folder,
        }),
      );
    }),
  );
  const page = await owner.open("/chat");
  await expect(heading(page)).toHaveText("Chat");
  const place = view(page).getByRole("button", { name: /^All notes/ });
  const opened = await took(
    "notes-2000-open-ms",
    () => page.getByRole("navigation", { name: "Aulora" }).getByRole("link", { name: "Notes" }).click(),
    place,
  );
  expect(opened).toBeLessThan(5_000);
  await expect(place).toContainText(String(NOTES), { timeout: 30_000 });
  const filed = await took(
    "notes-2000-folder-ms",
    () => view(page).getByRole("button", { name: /^Everything/ }).click(),
    view(page).getByRole("heading", { name: "Everything", level: 2 }),
  );
  expect(filed).toBeLessThan(3_000);
  await expect(view(page).getByRole("button", { name: /^Everything/ })).toContainText(
    String(made.length),
  );
  // The rows come as somebody goes on, and in the end each note is there. The page itself is
  // scrolled: Playwright's WebKit doesn't go to a link in a row that the browser skips.
  const rows = view(page).getByRole("list", { name: "Everything" }).getByRole("link");
  await expect(rows).toHaveCount(100);
  const toEnd = () => view(page).evaluate((shown) => shown.scrollTo(0, shown.scrollHeight));
  await expect
    .poll(
      async () => {
        await toEnd();
        return rows.count();
      },
      { timeout: 60_000, intervals: [50] },
    )
    .toBe(made.length);
  await expect(view(page).getByText("More notes follow.")).toHaveCount(0);
  await expect(async () => {
    await toEnd();
    await expect(rows.last()).toBeInViewport({ timeout: 1_000 });
  }).toPass({ timeout: 15_000 });
  await all(made.map((note) => () => patiently(owner, "notes.delete", { note })));
  await patiently(owner, "notes.delete_folder", { folder });
});
