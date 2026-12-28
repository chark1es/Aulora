// Files on messages and cards: sending, seeing and saving them.
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { asSaved, composer, expect, row, stage, test, view, write } from "./people.mjs";
import { png } from "./pictures.mjs";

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
  // Escape takes it back, and so does a second press on Send. Nothing is lost.
  await page.keyboard.press("Escape");
  await expect(waits).toHaveCount(0);
  await expect(composer(page)).toHaveValue("Straight from the camera");
  await composer(page).press("Enter");
  await expect(question("one.tif")).toBeFocused();
  await view(page).getByRole("button", { name: "Send", exact: true }).click();
  await expect(waits).toHaveCount(0);
  await composer(page).press("Enter");
  await expect(question("one.tif")).toBeFocused();
  // Whoever changes the text has to send it again: no half sentence leaves.
  await composer(page).fill("Straight from the");
  await expect(waits).toHaveCount(0);
  await expect(page.getByText("The message isn't sent. It is still in the field.")).toHaveCount(1);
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
