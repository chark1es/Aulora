// Files on messages and cards: sending, seeing and saving them.
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import {
  asSaved,
  composer,
  expect,
  heading,
  holdUploads,
  replace,
  row,
  stage,
  test,
  view,
  write,
} from "./people.mjs";
import { png, quiet } from "./pictures.mjs";

const picture = (name = "lake.png") => ({ name, mimeType: "image/png", buffer: png(1200, 800) });
const text = (name, body) => ({ name, mimeType: "text/plain", buffer: Buffer.from(body) });
const pick = (within, files) => within.getByLabel("Attach files").setInputFiles(files);
const tray = (page) => view(page).getByRole("list", { name: "Files to send" });

/** Clicks and reads what the browser saves. */
async function saved(page, button) {
  const [download] = await Promise.all([page.waitForEvent("download"), button.click()]);
  return { name: download.suggestedFilename(), body: readFileSync(await download.path()) };
}

test("a picture and a text are sent, seen, opened and saved", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("pictures");
  const [mine, theirs] = [await owner.open(`/chat/${id}`), await theo.open(`/chat/${id}`)];
  await pick(view(mine), [picture(), text("notes & more.txt", "Bring tar")]);
  await expect(tray(mine).getByRole("listitem")).toHaveCount(2);
  await expect(tray(mine).getByText("Ready")).toHaveCount(2);
  await write(mine, "From the lake");
  await expect(tray(mine)).toHaveCount(0);
  for (const page of [mine, theirs]) {
    const files = row(page, "From the lake").getByRole("list", { name: "Files" });
    const image = files.getByRole("button", { name: "Open lake.png" }).locator("img");
    // The browser has really drawn it, from the small one.
    await expect.poll(() => image.evaluate((one) => one.naturalWidth)).toBe(640);
    await expect(files).toContainText("notes & more.txt");
  }
  const files = row(theirs, "From the lake").getByRole("list", { name: "Files" });
  const file = await saved(theirs, files.getByRole("button", { name: "Save notes & more.txt" }));
  expect([file.name, file.body.toString()]).toEqual([asSaved("notes & more.txt"), "Bring tar"]);
  await files.getByRole("button", { name: "Open lake.png" }).click();
  const large = theirs.getByRole("dialog").getByRole("img", { name: "lake.png" });
  await expect.poll(() => large.evaluate((one) => one.naturalWidth)).toBe(1200);
  await theirs.getByRole("dialog").getByRole("button", { name: "Close" }).click();
});

test("the next account asks for the files of a message itself", async ({ member, newChannel }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const id = await newChannel("handed-over");
  const page = await theo.open(`/chat/${id}`);
  await pick(view(page), [text("tar.txt", "Two buckets")]);
  await expect(tray(page).getByText("Ready")).toHaveCount(1);
  await write(page, "What we need");
  const files = row(page, "What we need").getByRole("list", { name: "Files" });
  await expect(files).toContainText("tar.txt");

  await replace(theo, nora);
  const said = page.getByRole("heading", { level: 1 });
  await expect(said).toHaveText("Someone else is signed in now", { timeout: 30_000 });
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(heading(page)).toHaveText("Chat");
  // Not with the address that the server gave to the last one.
  const asked = page.waitForRequest((one) => one.url().endsWith("/v2/query/attachments.get"));
  await page.locator(`a[href="/chat/${id}"]:visible`).click();
  await asked;
  await expect(files).toContainText("tar.txt");
});

test("a message waits for its files, also over an interruption", async ({ owner, newChannel }) => {
  const id = await newChannel("large-files");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  // Three parts.
  const body = randomBytes(9 * 1024 * 1024);
  await stage(owner.context, "outage", { on: true });
  await pick(view(page), [{ name: "film.bin", mimeType: "application/octet-stream", buffer: body }]);
  await expect(tray(page).getByRole("listitem")).toHaveCount(1);
  // No words are needed.
  await view(page).getByRole("button", { name: "Send", exact: true }).click();
  await expect(view(page).getByText(/^It is sent as soon as the files have arrived/)).toBeVisible();
  // A reload would lose the file, so the browser asks before the page is left.
  const asked = page.waitForEvent("dialog");
  await page.close({ runBeforeUnload: true });
  const dialog = await asked;
  expect(dialog.type()).toBe("beforeunload");
  await dialog.dismiss();
  await expect(tray(page).getByRole("listitem")).toHaveCount(1);
  await stage(owner.context, "outage", { on: false });
  const files = view(page).getByRole("list", { name: "Files", exact: true });
  await expect(files).toContainText("film.bin", { timeout: 60_000 });
  await expect(tray(page)).toHaveCount(0);
  const file = await saved(page, files.getByRole("button", { name: "Save film.bin" }));
  expect(file.body.equals(body)).toBe(true);
});

/** The browser's own question, and what comes after it. */
async function reload(page) {
  const leave = (dialog) => dialog.accept();
  page.on("dialog", leave);
  await page.reload();
  page.off("dialog", leave);
}
const film = (name, size = 9) => ({
  name,
  mimeType: "application/octet-stream",
  buffer: randomBytes(size * 1024 * 1024),
});
const waiting = (page) => view(page).getByRole("list", { name: "Waiting for files" });

test("later messages go ahead of one that waits for its files", async ({ owner, newChannel }) => {
  const id = await newChannel("overtaking");
  const page = await owner.open(`/chat/${id}`);
  // Nothing of a file arrives until the test lets it through.
  const letThrough = await holdUploads(owner);
  await pick(view(page), [film("first.bin", 1)]);
  await write(page, "This one is large");
  await expect(waiting(page).getByRole("listitem").first()).toContainText("This one is large");
  // The field is free at once, also for another one with files.
  await expect(composer(page)).toHaveValue("");
  await write(page, "Meanwhile");
  await expect(row(page, "Meanwhile")).toBeVisible();
  await pick(view(page), [film("second.bin", 1)]);
  await write(page, "And another");
  await expect(waiting(page).getByText("It is sent as soon as the files have arrived.")).toHaveCount(2);
  await composer(page).fill("half a thought");
  // It can't go back into a field where somebody writes.
  const change = waiting(page).getByRole("button", { name: "Change it" });
  await expect(change).toHaveCount(0);
  await composer(page).fill("");
  await expect(change).toHaveCount(2);
  const second = waiting(page).locator("> li").filter({ hasText: "And another" });
  await second.getByRole("button", { name: "Discard" }).click();
  await expect(second).toHaveCount(0);
  await composer(page).fill("half a thought");
  await letThrough();
  await expect(row(page, "This one is large").getByRole("list", { name: "Files" })).toContainText("first.bin");
  await expect(waiting(page)).toHaveCount(0);
  await expect(composer(page)).toHaveValue("half a thought");
  const { messages: held } = await owner.ask("chat.history", { channel: id, from: { type: "newest" } });
  expect(held.map((message) => message.body)).toEqual(["Meanwhile", "This one is large"]);
});

test("a message that was taken back doesn't leave when its files arrive", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("taken-back");
  const page = await owner.open(`/chat/${id}`);
  const letThrough = await holdUploads(owner);
  await pick(view(page), [film("plan.bin", 1)]);
  await write(page, "The key is under the mat");
  await waiting(page).getByRole("button", { name: "Change it" }).click();
  await expect(waiting(page)).toHaveCount(0);
  await expect(composer(page)).toHaveValue("The key is under the mat");
  await composer(page).fill("Ask me for the key");
  await letThrough();
  await expect(tray(page).getByText("Ready")).toHaveCount(1);
  const said = async () => {
    const { messages: held } = await owner.ask("chat.history", { channel: id, from: { type: "newest" } });
    return held.map((message) => [message.body, message.attachments.length]);
  };
  // Another one is through, so the first would be here too.
  await owner.say(id, "Anybody there?");
  await expect(row(page, "Anybody there?")).toBeVisible();
  expect(await said()).toEqual([["Anybody there?", 0]]);
  await expect(composer(page)).toHaveValue("Ask me for the key");
  // What they send then takes the file along, and the first words never come.
  await composer(page).press("Enter");
  await expect(row(page, "Ask me for the key").getByRole("list", { name: "Files" })).toContainText("plan.bin");
  await write(page, "Good night");
  await expect(row(page, "Good night")).toBeVisible();
  const all = [["Anybody there?", 0], ["Ask me for the key", 1], ["Good night", 0]];
  expect(await said()).toEqual(all);
});

test("a reply waits for its files after its thread was closed", async ({ owner, newChannel }) => {
  const id = await newChannel("closed-thread");
  const root = await owner.say(id, "Where is the map?");
  const page = await owner.open(`/chat/${id}/thread/${root.id}`);
  const thread = view(page).getByRole("region", { name: "Thread" });
  await expect(thread.getByText("Where is the map?")).toBeVisible();
  await expect(thread.getByLabel("Attach files")).toBeAttached();
  await stage(owner.context, "outage", { on: true });
  await pick(thread, [film("map.bin", 1)]);
  const reply = thread.getByRole("textbox", { name: /^Reply in the thread/ });
  await reply.fill("Here it is");
  await thread.getByRole("checkbox", { name: "Also send to the channel" }).check();
  await reply.press("Enter");
  await expect(thread.getByRole("list", { name: "Waiting for files" })).toContainText("Here it is");
  await thread.getByRole("button", { name: "Close thread" }).click();
  await expect(thread).toHaveCount(0);
  await stage(owner.context, "outage", { on: false });
  // The copy follows its reply into the channel.
  await expect(row(page, "Here it is")).toBeVisible({ timeout: 60_000 });
  await row(page, "Where is the map?").getByRole("link", { name: /^1 reply/ }).click();
  const replies = thread.getByRole("list", { name: "Replies" });
  await expect(replies.getByRole("list", { name: "Files" })).toContainText("map.bin");
});

test("the words of a message that waited come back after a reload", async ({ owner, newChannel }) => {
  const id = await newChannel("reloaded");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  // The file never gets there.
  await holdUploads(owner);
  await pick(view(page), [film("lost.bin", 1)]);
  await write(page, "Words that stay");
  await expect(waiting(page)).toContainText("Words that stay");
  await composer(page).fill("And a draft");
  await reload(page);
  await expect(composer(page)).toHaveValue("And a draft\n\nWords that stay");
  await expect(page.getByText(/^The files of a message were lost/)).toBeVisible();
  // Only once.
  await composer(page).fill("");
  await page.reload();
  await expect(composer(page)).toHaveValue("");
});

test("files are dropped and pasted, and removed before they are sent", async ({
  owner,
  newChannel,
}) => {
  const id = await newChannel("dropped");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  const give = (selector, type, name) =>
    page.evaluate(
      ({ selector, type, name }) => {
        const data = new DataTransfer();
        data.items.add(new File(["Bring rope"], name, { type: "text/plain" }));
        const event =
          type === "drop"
            ? new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: data })
            : new ClipboardEvent(type, { bubbles: true, cancelable: true, clipboardData: data });
        // Firefox gives an event that a script makes an empty clipboard instead.
        if (type === "paste" && event.clipboardData !== data) {
          Object.defineProperty(event, "clipboardData", { value: data });
        }
        document.querySelector(selector).dispatchEvent(event);
        return event.defaultPrevented;
      },
      { selector, type, name },
    );
  expect(await give("[data-view]:not([inert]) .messages", "drop", "dropped.txt")).toBe(true);
  expect(await give("[data-view]:not([inert]) .composer textarea", "paste", "pasted.txt")).toBe(true);
  await expect(tray(page).getByText("Ready")).toHaveCount(2);
  await tray(page).getByRole("button", { name: "Remove dropped.txt" }).click();
  await expect(tray(page).getByRole("listitem")).toHaveCount(1);
  await write(page, "Only one");
  const files = row(page, "Only one").getByRole("list", { name: "Files" });
  await expect(files.getByRole("listitem")).toHaveCount(1);
  await expect(files).toContainText("pasted.txt");
  // Beside its place, a file doesn't open instead of the client.
  expect(await give("nav", "drop", "missed.txt")).toBe(true);
});

test("a picture from the clipboard is pasted with the keys", async ({
  owner,
  newChannel,
  browserName,
}) => {
  test.skip(browserName === "webkit", "Nobody has tried yet whether its clipboard takes pictures here.");
  const id = await newChannel("clipboard");
  if (browserName === "chromium") {
    await owner.context.grantPermissions(["clipboard-read", "clipboard-write"]);
  }
  const page = await owner.open(`/chat/${id}`);
  // A page may copy only after a click. What comes back is the browser's own event.
  await composer(page).evaluate((field, bytes) => {
    const copy = () => {
      const blob = new Blob([new Uint8Array(bytes)], { type: "image/png" });
      const done = navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
      window.copied = done.then(() => "copied", String);
    };
    field.addEventListener("click", copy, { once: true });
  }, [...png(40, 30)]);
  await composer(page).click();
  expect(await page.evaluate(() => window.copied)).toBe("copied");
  await page.evaluate(() => {
    const look = ({ clipboardData }) => (window.offered = [...clipboardData.items].map((one) => one.kind));
    window.addEventListener("paste", look, { once: true, capture: true });
  });
  await composer(page).press("ControlOrMeta+v");
  await expect.poll(() => page.evaluate(() => window.offered)).toBeDefined();
  const offered = await page.evaluate(() => window.offered);
  // What the client does with a picture is tested above in every browser.
  test.skip(
    browserName === "firefox" && !offered.includes("file"),
    "Without a window, this Firefox kept no picture on its clipboard.",
  );
  await expect(tray(page).getByText("Ready")).toHaveCount(1);
  await expect(composer(page)).toHaveValue("");
});

const PLACE = "61.2181N 149.9003W";

test("a picture doesn't say where it was taken", async ({ owner, newChannel }) => {
  const id = await newChannel("places");
  const page = await owner.open(`/chat/${id}`);
  const buffer = png(1200, 800, ["tEXt", Buffer.from(`Comment\0${PLACE}`)]);
  expect(buffer.includes(PLACE)).toBe(true);
  const sent = [];
  page.on("request", (one) => one.method() === "PUT" && sent.push(one));
  await pick(view(page), [{ name: "camp.png", mimeType: "image/png", buffer }]);
  await expect(tray(page).getByText("Ready")).toHaveCount(1);
  expect(sent.length).toBeGreaterThan(1);
  await write(page, "Our camp");
  const files = row(page, "Our camp").getByRole("list", { name: "Files" });
  const file = await saved(page, files.getByRole("button", { name: "Save camp.png" }));
  expect(file.body.includes(PLACE)).toBe(false);
  // Only that is gone.
  expect(file.body.subarray(0, 8)).toEqual(buffer.subarray(0, 8));
  expect(file.body.includes("IDAT")).toBe(true);
});

test.describe("a picture that takes its time", () => {
  // The browser may keep what goes through a service worker from the test.
  test.use({ serviceWorkers: "block" });

  test("nothing moves when it arrives", async ({ owner, newChannel }) => {
    const id = await newChannel("slow-pictures");
    const page = await owner.open(`/chat/${id}`);
    let letThrough;
    const gate = new Promise((open) => (letThrough = open));
    await owner.context.route(/\/v2\/attachments\/content\//, async (route) => {
      await gate;
      await route.continue();
    });
    const picked = Object.entries({ wide: [1200, 800], tall: [600, 1800], small: [40, 30] });
    await pick(
      view(page),
      picked.map(([name, size]) => ({
        name: `${name}.png`,
        mimeType: "image/png",
        buffer: png(...size),
      })),
    );
    await expect(tray(page).getByText("Ready")).toHaveCount(3);
    await write(page, "Three views");
    const files = row(page, "Three views").getByRole("list", { name: "Files" });
    await expect(files.getByRole("button", { name: /^Save / })).toHaveCount(3);
    /** Where each picture and each button begins and ends, from the top of the list. */
    const places = () =>
      files.evaluate((list) =>
        [...list.querySelectorAll("img, .link")].flatMap((one) => {
          const box = one.getBoundingClientRect();
          return [box.top, box.bottom].map((edge) => edge - list.getBoundingClientRect().top);
        }),
      );
    const before = await places();
    letThrough();
    const drawn = () => files.locator("img").evaluateAll((all) => all.filter((one) => one.naturalWidth).length);
    await files.locator("img").last().scrollIntoViewIfNeeded();
    await expect.poll(drawn).toBe(3);
    const after = await places();
    // A small picture for the preview can be a fraction of a pixel off.
    for (const [at, edge] of after.entries()) expect(Math.abs(edge - before[at])).toBeLessThan(2);
  });
});

test("a file that can't be cleaned waits for an answer", async ({ owner, newChannel }) => {
  const id = await newChannel("raw-files");
  const page = await owner.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  const raw = (name) => ({
    name,
    mimeType: "image/tiff",
    buffer: Buffer.concat([Buffer.from("II*\0"), randomBytes(400)]),
  });
  await pick(view(page), [raw("one.tif"), raw("two.tif")]);
  const question = (name) => tray(page).getByRole("group", { name: `Question about ${name}` });
  await expect(question("one.tif")).toContainText("Whoever gets it may see where it was taken.");
  await expect(question("two.tif")).toBeVisible();
  await write(page, "Straight from the camera");
  await expect(question("one.tif")).toBeFocused();
  const waits = view(page).getByText(/^It is sent once you have answered/);
  await expect(waits).toBeVisible();
  // Escape takes it back into the field, with its files. Nothing is lost.
  await expect(composer(page)).toHaveValue("");
  await page.keyboard.press("Escape");
  await expect(waits).toHaveCount(0);
  await expect(composer(page)).toHaveValue("Straight from the camera");
  await expect(composer(page)).toBeFocused();
  await expect(page.getByText("The message isn't sent. It is in the field again.")).toHaveCount(1);
  await expect(question("two.tif")).toBeVisible();
  await composer(page).fill("Straight from the lake");
  await composer(page).press("Enter");
  await expect(question("one.tif")).toBeFocused();
  await question("one.tif").getByRole("button", { name: "Remove" }).click();
  await expect(question("two.tif")).toBeFocused();
  await expect(row(page, "Straight from")).toHaveCount(0);
  await question("two.tif").getByRole("button", { name: "Send anyway" }).click();
  const files = row(page, "Straight from the lake").getByRole("list", { name: "Files" });
  await expect(files.getByRole("listitem")).toHaveCount(1);
  await expect(files).toContainText("two.tif");
});

test("a card takes files and gives them back", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: "Paperwork" });
  const card = await owner.run("board.create_card", { board, column: "todo", title: "Permits" });
  const page = await owner.open(`/board/${board}/card/${card}`);
  const sheet = view(page).getByRole("region", { name: "Permits" });
  await pick(sheet, [text("permit.txt", "Granted")]);
  const files = sheet.getByRole("list", { name: "Files", exact: true });
  await expect(files).toContainText("permit.txt");
  await expect(tray(page)).toHaveCount(0);
  const file = await saved(page, files.getByRole("button", { name: "Save permit.txt" }));
  expect(file.body.toString()).toBe("Granted");
  await files.getByRole("button", { name: "Remove permit.txt" }).click();
  await expect(files).toHaveCount(0);
  expect((await owner.ask("board.card", { card })).files).toEqual([]);
  await owner.run("board.delete", { board });
});

test("a card with files says at once which of the next are too many", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "kanban", enabled: true });
  const board = await owner.run("board.create", { name: "Paperwork" });
  const card = await owner.run("board.create_card", { board, column: "todo", title: "Permits" });
  const page = await owner.open(`/board/${board}/card/${card}`);
  const sheet = view(page).getByRole("region", { name: "Permits" });
  await pick(sheet, [text("permit.txt", "Granted")]);
  const files = sheet.getByRole("list", { name: "Files", exact: true });
  await expect(files).toContainText("permit.txt");
  const more = Array.from({ length: 20 }, (_, at) => text(`page-${at}.txt`, `Page ${at}`));
  await pick(sheet, more);
  await expect(sheet.getByText("At most 20 files can be here.")).toBeVisible();
  // The others still arrive, and the server refuses none of them.
  const there = async () => (await owner.ask("board.card", { card })).files.length;
  await expect.poll(there, { timeout: 60_000 }).toBe(20);
  await expect(tray(page)).toHaveCount(0);
  await owner.run("board.delete", { board });
});

test("a sound goes on where it was once its address has ended", async ({ owner, newChannel }) => {
  const id = await newChannel("sounds");
  const page = await owner.open(`/chat/${id}`);
  await pick(view(page), [{ name: "waves.wav", mimeType: "audio/wav", buffer: quiet(60) }]);
  await expect(tray(page).getByText("Ready")).toHaveCount(1);
  await write(page, "Listen to this");
  const player = row(page, "Listen to this").getByLabel("waves.wav", { exact: true });
  await expect.poll(() => player.evaluate((one) => Math.round(one.duration))).toBe(60);
  /** What a browser says when the server doesn't take the address any more. */
  const ends = () => player.evaluate((one) => one.dispatchEvent(new Event("error")));
  const now = () =>
    player.evaluate((one) => ({ src: one.src, at: one.currentTime, stands: one.paused }));
  await player.evaluate(async (one) => {
    // Every browser lets a page play what nobody hears.
    one.muted = true;
    one.currentTime = 20;
    await one.play();
  });
  const first = await now();
  await ends();
  await expect.poll(async () => (await now()).src).not.toBe(first.src);
  await expect.poll(async () => (await now()).at).toBeGreaterThanOrEqual(20);
  await expect.poll(async () => (await now()).stands).toBe(false);

  // Whoever has stopped it doesn't hear it begin by itself.
  await player.evaluate((one) => {
    one.pause();
    one.currentTime = 40;
  });
  const second = await now();
  await ends();
  await expect.poll(async () => (await now()).src).not.toBe(second.src);
  await expect.poll(async () => (await now()).at).toBe(40);
  expect((await now()).stands).toBe(true);
});
