// Files with a history: their lists, one file, its versions and who sees it.
import { randomUUID } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { asSaved, expect, heading, holdUploads, measure, stage, test, view } from "./people.mjs";
import { png, quiet } from "./pictures.mjs";

const press = (within, name) => within.getByRole("button", { name, exact: true }).click();
const pick = (page, label, files) => view(page).getByLabel(label, { exact: true }).setInputFiles(files);
const text = (name, body) => ({ name, mimeType: "text/plain", buffer: Buffer.from(body) });
const link = (page, name) => view(page).getByRole("link", { name, exact: true });
const shelf = (page, name) =>
  view(page)
    .getByRole("navigation", { name: "Lists of files" })
    .getByRole("button", { name, exact: true });
/** A name that no other test uses. */
const fresh = (name, ending = "txt") => `${name} ${randomUUID().slice(0, 8)}.${ending}`;
const content = (page) => view(page).getByRole("group", { name: "Text of the file" });

/** Clicks and reads what the browser saves. */
async function saved(page, button) {
  const [download] = await Promise.all([page.waitForEvent("download"), button.click()]);
  return { name: download.suggestedFilename(), body: readFileSync(await download.path(), "utf8") };
}

/** Puts a file into the list that is open, and opens it. Returns its ID. */
async function added(page, file) {
  await pick(page, "Add files", [file]);
  await link(page, file.name).click();
  await expect(heading(page)).toHaveText(file.name);
  return page.url().split("/").at(-1);
}

test("a file gets versions, and an old one is made current again", async ({ owner }) => {
  const page = await owner.open("/drive");
  await expect(heading(page)).toHaveText("Files");
  const name = fresh("Packing list");
  await added(page, text(name, "Bring tar"));
  await expect(content(page)).toHaveText("Bring tar");
  await pick(page, "Upload a new version", [text("elsewhere.txt", "Bring tar and rope")]);
  await expect(content(page)).toHaveText("Bring tar and rope");
  await expect(heading(page)).toHaveText(name);
  const file = await saved(page, view(page).getByRole("button", { name: "Save to disk" }).first());
  expect(file).toEqual({ name: asSaved(name), body: "Bring tar and rope" });

  await press(view(page), "Versions");
  const versions = view(page).getByRole("list", { name: "Versions of this file" });
  await expect(versions.getByRole("listitem")).toHaveCount(2);
  await expect(versions.getByRole("listitem").first()).toContainText("Current");
  const old = versions.getByRole("button", { name: /^Save version / }).last();
  expect((await saved(page, old)).body).toBe("Bring tar");
  await versions.getByRole("button", { name: /^Make version .* the current one$/ }).click();
  await expect(content(page)).toHaveText("Bring tar");
  await expect(versions.getByRole("listitem")).toHaveCount(3);
});

test("a file is shared, renamed, deleted and brought back", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/drive");
  const name = fresh("Route");
  const id = await added(page, text(name, "Over the ridge"));
  const theirs = await theo.open(`/drive/${id}`);
  // Nobody hears that it exists.
  await expect(heading(theirs)).toHaveText("Not available");

  await owner.run("files.share", { file: id, seen: [], people: [{ user: theo.user, edit: false }] });
  await theirs.goto("/drive");
  await link(theirs, name).click();
  await expect(content(theirs)).toHaveText("Over the ridge");
  // Only to read, and it says so.
  await expect(view(theirs).getByText("You can read this file, but not change it.")).toBeVisible();
  await expect(view(theirs).getByLabel("Upload a new version")).toHaveCount(0);
  await expect(view(theirs).getByRole("button", { name: "Name, place and people" })).toHaveCount(0);

  const dialog = page.getByRole("dialog");
  await press(view(page), "Name, place and people");
  await expect(dialog.getByRole("checkbox", { name: "Theo Park can change it" })).not.toBeChecked();
  await dialog.getByRole("checkbox", { name: "Theo Park can change it" }).click();
  await expect(view(theirs).getByLabel("Upload a new version")).toBeAttached();
  const renamed = fresh("Long route");
  await dialog.getByRole("textbox", { name: "Name", exact: true }).fill(renamed);
  await press(dialog, "Rename");
  for (const one of [page, theirs]) await expect(heading(one)).toHaveText(renamed);

  await press(view(page), "Name, place and people");
  await press(dialog, "Delete");
  await press(page.getByRole("dialog", { name: "Delete this file?" }), "Delete");
  // What was on screen goes away at once.
  for (const one of [page, theirs]) await expect(heading(one)).toHaveText("Not available");
  await expect(theirs.getByText("Over the ridge")).toHaveCount(0);
  await page.goto("/drive");
  await shelf(page, "Deleted").click();
  await press(view(page), `Actions for ${renamed}`);
  await press(dialog, "Bring it back");
  await shelf(page, "My files").click();
  await expect(link(page, renamed)).toBeVisible();
});

test("an open file comes back with the right", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/drive");
  const name = fresh("Tide table");
  const file = await added(page, text(name, "High at six"));
  const people = [{ user: theo.user, edit: false }];
  await owner.run("files.share", { file, seen: [], people });
  const theirs = await theo.open(`/drive/${file}`);
  await expect(content(theirs)).toHaveText("High at six");
  await owner.run("files.share", { file, seen: people, people: [] });
  await expect(heading(theirs)).toHaveText("Not available");
  await expect(theirs.getByText("High at six")).toHaveCount(0);
  // Nothing tells the page of a file that is there again. It asks by itself.
  await owner.run("files.share", { file, seen: [], people });
  await expect(heading(theirs)).toHaveText(name, { timeout: 40_000 });
  await expect(content(theirs)).toHaveText("High at six");
});

test("a channel's files are for whoever sees the channel", async ({ owner, member, newChannel }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Lind")];
  const maps = `maps-${randomUUID().slice(0, 8)}`;
  await newChannel(maps, [theo]);
  const channel = (page) =>
    view(page)
      .getByRole("navigation", { name: "Lists of files" })
      .getByRole("button", { name: new RegExp(`^${maps}`) });
  const page = await owner.open("/drive");
  await channel(page).click();
  const name = fresh("Map", "md");
  // The list changes while the file is on its way. It goes where it was meant to.
  await stage(owner.context, "outage", { on: true });
  await pick(page, "Add files", [text(name, "# Over the ridge")]);
  await shelf(page, "Recent").click();
  await stage(owner.context, "outage", { on: false });
  await expect(link(page, name)).toBeVisible({ timeout: 60_000 });
  const theirs = await theo.open("/drive");
  await channel(theirs).click();
  await link(theirs, name).click();
  await expect(view(theirs).getByRole("heading", { name: "Over the ridge" })).toBeVisible();
  const file = theirs.url().split("/").at(-1);
  const hers = await nora.open(`/drive/${file}`);
  await expect(heading(hers)).toHaveText("Not available");
});

test("a file goes to a channel that its owner sees and hasn't joined", async ({
  member,
  newChannel,
}) => {
  const nora = await member("Nora Lind");
  const channel = await newChannel("lookout");
  const page = await nora.open("/drive");
  const id = await added(page, text(fresh("Weather"), "Wind from the north"));
  await press(view(page), "Name, place and people");
  const where = page.getByRole("dialog").getByRole("combobox", { name: "Channel" });
  await where.selectOption(channel);
  const place = async () => (await nora.ask("files.open", { file: id })).file.place;
  await expect.poll(place).toEqual({ kind: "channel", id: channel });
  await expect(where).toHaveValue(channel);
});

test("two versions of the same moment are both kept", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/drive");
  const name = fresh("Plan");
  const id = await added(page, text(name, "First"));
  await owner.run("files.share", { file: id, seen: [], people: [{ user: theo.user, edit: true }] });
  const theirs = await theo.open(`/drive/${id}`);
  await expect(content(theirs)).toHaveText("First");
  // Both leave before either has arrived.
  await stage(owner.context, "hold", { path: "/v2/files/save" });
  await pick(theirs, "Upload a new version", [text(name, "From Theo")]);
  await expect(view(theirs).getByText("Saving…")).toBeVisible();
  await pick(page, "Upload a new version", [text(name, "From Mira")]);
  await expect(view(page).getByText("Saving…")).toBeVisible();
  await stage(owner.context, "hold");
  const decision = view(page).getByRole("region", { name: "A decision is needed" });
  await expect(decision).toContainText("Both versions are kept");
  const buttons = decision.getByRole("button", { name: /^Save version / });
  await expect(buttons).toHaveCount(2);
  const both = [await saved(page, buttons.first()), await saved(page, buttons.last())];
  expect(both.map((one) => one.body).sort()).toEqual(["From Mira", "From Theo"]);
});

test.describe("with an address that has ended", () => {
  // It could ask for the address by itself, and the test couldn't answer.
  test.use({ serviceWorkers: "block" });

  test("a sound plays in its file all the same", async ({ owner, browserName }) => {
    const page = await owner.open("/drive");
    const waves = { name: fresh("Waves", "wav"), mimeType: "audio/wav", buffer: quiet(2) };
    // As the server answers for an address that is some minutes old.
    let refused = 0;
    const old = (route) => {
      refused += 1;
      return route.fulfill({ status: 403 });
    };
    await owner.context.route(/\/v2\/files\/content\//, old, { times: 1 });
    await added(page, waves);
    const player = view(page).getByLabel(waves.name, { exact: true });
    await expect.poll(() => player.evaluate((sound) => Math.round(sound.duration))).toBe(2);
    await expect(view(page).getByText(/can't be played here/)).toHaveCount(0);
    // Not every browser lets a test see what its player asks for.
    if (browserName === "chromium") expect(refused).toBe(1);
  });
});

test("a file of any other kind has its name, its size and Save", async ({ owner }) => {
  const page = await owner.open("/drive");
  const body = Buffer.from([0, 255, 1, 254, 2, 253, 3, 252]);
  const tiles = { name: fresh("Tiles", "blend"), mimeType: "", buffer: body };
  await added(page, tiles);
  await expect(view(page).getByText("Files of this kind have no preview.")).toBeVisible();
  const button = view(page).getByRole("button", { name: "Save to disk" }).first();
  const [download] = await Promise.all([page.waitForEvent("download"), button.click()]);
  expect(download.suggestedFilename()).toBe(asSaved(tiles.name));
  expect(readFileSync(await download.path()).equals(body)).toBe(true);
});

test("whoever saves while someone chooses a file isn't overwritten", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const page = await owner.open("/drive");
  const name = fresh("Plan");
  const id = await added(page, text(name, "First"));
  await owner.run("files.share", { file: id, seen: [], people: [{ user: theo.user, edit: true }] });
  const theirs = await theo.open(`/drive/${id}`);
  // The dialog of the browser is open, and behind it the page goes on.
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    view(page).getByLabel("Upload a new version", { exact: true }).click(),
  ]);
  await pick(theirs, "Upload a new version", [text(name, "From Theo")]);
  await expect(content(page)).toHaveText("From Theo");
  await chooser.setFiles([text(name, "From Mira")]);
  const decision = view(page).getByRole("region", { name: "A decision is needed" });
  await expect(decision).toContainText("Both versions are kept");
  await expect(content(page)).toHaveText("From Theo");
});

test.describe("without a service worker", () => {
  // It would send the parts, and the test couldn't stop them.
  test.use({ serviceWorkers: "block" });

  // Three parts.
  const LARGE = 9 * 1024 * 1024;
  const CHANGED = /^This file changed or went away while it was being sent/;
  const parts = /\/v2\/attachments\/[^/]+\/original\//;
  const list = (page) => view(page).getByRole("list", { name: "Files to send" });

  /** Puts a large file on the disk and picks it. `forget` takes it away again. */
  async function picked(page) {
    const folder = mkdtempSync(join(tmpdir(), "aulora-"));
    const name = fresh("Log", "txt");
    const path = join(folder, name);
    writeFileSync(path, "a".repeat(LARGE));
    const pick = (path) => view(page).getByLabel("Add files", { exact: true }).setInputFiles(path);
    return { name, path, pick, forget: () => rmSync(folder, { recursive: true }) };
  }
  /**
   * No part of a file gets through until `open` is called. The first ones wait for that, and then
   * they fail. The route stays, because Playwright's WebKit may never say that it is taken away.
   * In the browser and not in front of the server, unlike `holdUploads`: the browser reads a part
   * from the disk only when it sends it, and the file has to change before that.
   */
  async function blocked(page) {
    let release;
    let isOpen = false;
    const gate = new Promise((done) => (release = done));
    const way = {
      stopped: 0,
      open: () => {
        isOpen = true;
        release();
      },
    };
    await page.route(parts, async (route) => {
      if (isOpen) return route.continue();
      way.stopped += 1;
      await gate;
      return route.abort();
    });
    return way;
  }
  /** The page has said so, or what it sent is one of the two files and no mixture. */
  async function noticed(page, name, what) {
    const said = view(page).getByText(CHANGED);
    await expect(said.or(link(page, name))).toBeVisible({ timeout: 60_000 });
    const is = await said.isVisible();
    measure(what, is ? "noticed" : "sent");
    if (is) return true;
    await link(page, name).click();
    const button = view(page).getByRole("button", { name: "Save to disk" }).first();
    const { body } = await saved(page, button);
    expect([body.length, new Set(body).size]).toEqual([LARGE, 1]);
    return false;
  }

  test("a file that changes on its way is never sent half old and half new", async ({
    owner,
    browserName,
  }) => {
    const page = await owner.open("/drive");
    const { name, path, pick, forget } = await picked(page);
    try {
      const way = await blocked(page);
      await pick(path);
      await expect.poll(() => way.stopped).toBeGreaterThan(0);
      writeFileSync(path, "b".repeat(LARGE));
      way.open();
      const said = await noticed(page, name, "a file that changed on its way");
      // The others can also have kept the old one. A mixture is wrong in all of them.
      if (browserName === "chromium") expect(said).toBe(true);
    } finally {
      forget();
    }
  });

  const worst = [
    ["changed", (path) => writeFileSync(path, "b".repeat(LARGE))],
    ["was deleted", (path) => rmSync(path)],
  ];
  for (const [what, act] of worst) {
    test(`nothing stays of a file that ${what} before its last part`, async ({ owner }) => {
      const page = await owner.open("/drive");
      const { name, path, pick, forget } = await picked(page);
      try {
        let id;
        let open;
        const gate = new Promise((done) => (open = done));
        await page.route(/\/original\/2$/, async (route) => {
          id = route.request().url().split("/").at(-3);
          await gate;
          await route.continue();
        });
        await pick(path);
        await expect.poll(() => id).toBeTruthy();
        act(path);
        open();
        if (!(await noticed(page, name, `a file that ${what} before its last part`))) return;
        await expect(link(page, name)).toHaveCount(0);
        const there = () =>
          owner.ask("attachments.progress", { id }).then(
            () => "there",
            (error) => (String(error).includes(" 404 ") ? "gone" : String(error)),
          );
        await expect.poll(there).toBe("gone");
        // The same row takes the new one.
        writeFileSync(path, "New words");
        await list(page).getByLabel(`Choose ${name} again`, { exact: true }).setInputFiles(path);
        await link(page, name).click();
        await expect(content(page)).toHaveText("New words");
      } finally {
        forget();
      }
    });
  }

  test("a folder says which of its files changed, and doesn't send that one", async ({
    owner,
    browserName,
  }) => {
    test.skip(
      browserName === "webkit",
      "Playwright's WebKit sometimes never says that a folder was chosen while its large file is held up.",
    );
    const page = await owner.open("/drive");
    const mark = randomUUID().slice(0, 8);
    const way = await blocked(page);
    const file = `Log ${mark}.txt`;
    const { line, at, forget } = await pickFolder(page, `Logs ${mark}`, {
      [file]: "a".repeat(LARGE),
    });
    try {
      await expect.poll(() => way.stopped).toBeGreaterThan(0);
      writeFileSync(at(file), "b".repeat(LARGE));
      way.open();
      const over = line.getByText("0 of 1 files were added");
      await expect(over.or(link(page, file))).toBeVisible({ timeout: 60_000 });
      if (browserName === "chromium") await expect(over).toBeVisible();
      if (!(await over.isVisible())) return;
      await line.getByText("1 couldn't be added").click();
      await expect(line.getByRole("listitem")).toContainText("It changed or went away");
      // Another try from here would send what the browser knows of the old one.
      await press(line, "Try again");
      await expect(over).toBeVisible();
      await expect(link(page, file)).toHaveCount(0);
    } finally {
      forget();
    }
  });

  test("nothing comes of a file whose folder is stopped while it is sent", async ({ owner }) => {
    const page = await owner.open("/drive");
    const mark = randomUUID().slice(0, 8);
    const letThrough = await holdUploads(owner);
    const file = `Only ${mark}.txt`;
    const { line, forget } = await pickFolder(page, `Half ${mark}`, { [file]: "Not yet" });
    try {
      let sent = [];
      await expect.poll(async () => (sent = await stage(owner.context, "uploads")).length).toBe(1);
      const id = sent[0].split("/").at(-3);
      await line.getByRole("button", { name: `Stop adding Half ${mark}` }).click();
      await expect(page.getByText(`Nothing of Half ${mark} was added.`)).toBeVisible();
      await letThrough();
      const there = () =>
        owner.ask("attachments.progress", { id }).then(
          () => "there",
          (error) => (String(error).includes(" 404 ") ? "gone" : String(error)),
        );
      await expect.poll(there).toBe("gone");
      await expect(link(page, file)).toHaveCount(0);
    } finally {
      forget();
    }
  });

  test("a file that grows while it waits is recorded", async ({ owner }) => {
    const page = await owner.open("/drive");
    const { name, path, pick, forget } = await picked(page);
    try {
      writeFileSync(path, "a".repeat(1000));
      await stage(owner.context, "full", { user: owner.user, ms: 4_000 });
      await pick(path);
      await expect(list(page).getByText("This waits")).toBeVisible();
      writeFileSync(path, "b".repeat(2000));
      const said = view(page).getByText(CHANGED);
      await expect(said.or(link(page, name))).toBeVisible({ timeout: 30_000 });
      let result = "noticed";
      if (!(await said.isVisible())) {
        await link(page, name).click();
        const text = await content(page).textContent();
        result = `${text.length} of ${text[0] === "a" ? "the old 1000" : "the new 2000"} letters`;
      }
      // No page can prevent it if the browser says nothing: see "Files" in the README.
      measure("a file that grew while it waited", result);
    } finally {
      forget();
    }
  });
});

const SAYS = "GPSLatitude 61.2181N";
const photo = (name) => ({
  name,
  mimeType: "image/png",
  buffer: png(320, 200, ["tEXt", Buffer.from(`Comment\0${SAYS}`)]),
});
/** What the server has, by the button of the open file. */
const says = async (page) => {
  const button = view(page).getByRole("button", { name: "Save to disk" }).first();
  return (await saved(page, button)).body.includes(SAYS);
};

test("a photo keeps its place where only its owner sees it, and asks before others do", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const huts = `huts-${randomUUID().slice(0, 8)}`;
  await newChannel(huts, [theo]);
  const page = await owner.open("/drive");
  const question = view(page).getByRole("group", { name: "Question about the files" });
  const own = photo(fresh("Own", "png"));
  await added(page, own);
  expect(await says(page)).toBe(true);

  await page.goto("/drive");
  const channel = view(page)
    .getByRole("navigation", { name: "Lists of files" })
    .getByRole("button", { name: new RegExp(`^${huts}`) });
  await channel.click();
  const [one, two] = [photo(fresh("Hut", "png")), photo(fresh("Roof", "png"))];
  const plain = text(fresh("Notes"), "No place here");
  await pick(page, "Add files", [one, two, plain]);
  // One question for all of them. What says nothing doesn't wait for it.
  await expect(question).toContainText("2 of these files say where they were taken or made.");
  await expect(link(page, plain.name)).toBeVisible();
  await expect(link(page, one.name)).toHaveCount(0);
  await press(question, "Add without the place");
  await expect(question).toHaveCount(0);
  await expect(link(page, two.name)).toBeVisible();
  await link(page, one.name).click();
  await expect(heading(page)).toHaveText(one.name);
  expect(await says(page)).toBe(false);

  // A new version asks too, because others can open the file.
  await pick(page, "Upload a new version", [one]);
  await expect(question).toContainText("This picture says where it was taken.");
  await press(question, "Add as it is");
  await expect(view(page).getByText("Saving…")).toHaveCount(0);
  await expect.poll(() => says(page)).toBe(true);
});

test("a picture that is here asks before others can open it", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const channel = await newChannel(`lakes-${randomUUID().slice(0, 8)}`, [theo]);
  const page = await owner.open("/drive");
  const own = photo(fresh("Lake", "png"));
  const id = await added(page, own);
  const place = async () => (await owner.ask("files.open", { file: id })).file.place.kind;
  const there = async () =>
    (await owner.ask("files.list", { place: { kind: "channel", id: channel } })).files;
  const dialog = page.getByRole("dialog", { name: own.name });
  const question = page.getByRole("dialog", { name: "Before others can open it" });
  const where = dialog.getByRole("combobox", { name: "Channel" });
  await press(view(page), "Name, place and people");
  await where.selectOption(channel);
  await expect(question).toContainText("This picture says where it was taken.");
  await expect(question).toContainText("its older versions");
  // Whoever closes it has said no, and the page shows what is true.
  await press(question, "Close");
  await expect(where).toHaveValue("");
  expect([await place(), await there()]).toEqual(["private", []]);

  await where.selectOption(channel);
  await press(question, "Share a copy without the place");
  await expect(page.getByText(/^There are two files now/)).toBeVisible();
  await expect(where).toHaveValue("");
  expect(await place()).toBe("private");
  const [copy, ...more] = await there();
  expect([copy.name, more]).toEqual([own.name, []]);
  const theirs = await theo.open(`/drive/${copy.id}`);
  await expect(heading(theirs)).toHaveText(own.name);
  expect(await says(theirs)).toBe(false);

  await where.selectOption(channel);
  await press(question, "Share as it is");
  await expect.poll(place).toBe("channel");
  await expect(question).toHaveCount(0);
  expect(await there()).toHaveLength(2);
  // It is there already, so nobody new can open it, and nobody is asked.
  await where.selectOption("");
  await expect.poll(place).toBe("private");
});

/** Writes these files into a new folder, and picks all of it. Returns the line that it gets. */
async function pickFolder(page, name, files) {
  const above = mkdtempSync(join(tmpdir(), "aulora-"));
  for (const [path, body] of Object.entries(files)) {
    const whole = join(above, name, path);
    mkdirSync(dirname(whole), { recursive: true });
    writeFileSync(whole, body);
  }
  await view(page).getByLabel("Add a folder", { exact: true }).setInputFiles(join(above, name));
  const line = view(page).getByRole("group", { name: `Folder ${name}`, exact: true });
  const at = (path) => join(above, name, path);
  return { line, at, forget: () => rmSync(above, { recursive: true }) };
}

test("a whole folder is added at once", async ({ owner }) => {
  const page = await owner.open("/drive");
  // Phones have the button only where the browser can do it. The browsers of these tests can.
  await expect(view(page).getByLabel("Add a folder", { exact: true })).toBeEnabled();
  const mark = randomUUID().slice(0, 8);
  const trip = `Trip ${mark}`;
  const { line, forget } = await pickFolder(page, trip, {
    [`Plan ${mark}.txt`]: "Over the ridge",
    [`Days/Plan ${mark}.txt`]: "Day by day",
    [`Days/Food ${mark}.md`]: "# Tar",
    [`Days/Film ${mark}.mp4`]: "Kept as it is, whatever is in it",
    "Days/Thumbs.db": "The system left this",
    ".git/config.txt": "Nobody sees it",
  });
  try {
    await expect(link(page, `Food ${mark}.md`)).toBeVisible();
    // Two are called the same, and the one that lies further down says where.
    await expect(link(page, `Plan ${mark}.txt`)).toBeVisible();
    await expect(line).toHaveCount(0);
    // The list hears of the last one a moment after the server has it.
    await expect(view(page).getByRole("link").filter({ hasText: mark })).toHaveCount(4);
    const names = await view(page).getByRole("link").allTextContents();
    expect(names.filter((name) => /^(Thumbs|config)/.test(name))).toEqual([]);
    await link(page, `Plan ${mark} (Days).txt`).click();
    await expect(content(page)).toHaveText("Day by day");
    await page.goBack();
  } finally {
    forget();
  }

  const empty = await pickFolder(page, `Albums ${mark}`, { "Thumbs.db": "Nothing else" });
  empty.forget();
  await expect(view(page).getByText("There is no file in it that can be added.")).toBeVisible();
});

test("a folder for a channel asks once, and its photos lose their place", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const peaks = `peaks-${randomUUID().slice(0, 8)}`;
  const channel = await newChannel(peaks, [theo]);
  const page = await owner.open("/drive");
  await view(page)
    .getByRole("navigation", { name: "Lists of files" })
    .getByRole("button", { name: new RegExp(`^${peaks}`) })
    .click();
  const [one, two] = [photo(fresh("Hut", "png")), photo(fresh("Roof", "png"))];
  const notes = fresh("Notes");
  const { line, forget } = await pickFolder(page, "Peaks", {
    [one.name]: one.buffer,
    [`Inside/${two.name}`]: two.buffer,
    [notes]: "No place here",
  });
  try {
    const question = view(page).getByRole("group", { name: "Question about the files" });
    await expect(question).toContainText("2 of these files say where they were taken or made.");
    await expect(line).toContainText("Waits for your answer");
    const there = async () =>
      (await owner.ask("files.list", { place: { kind: "channel", id: channel } })).files;
    // Nothing leaves before.
    expect(await there()).toEqual([]);
    await question.getByRole("button", { name: "Add without the place" }).press("Enter");
    await expect.poll(async () => (await there()).length).toBe(3);
    await expect(line).toHaveCount(0);
    await link(page, two.name).click();
    await expect(heading(page)).toHaveText(two.name);
    expect(await says(page)).toBe(false);
  } finally {
    forget();
  }
});

test.describe("with a server that refuses one", () => {
  // It would send the files, and the test couldn't answer for one of them.
  test.use({ serviceWorkers: "block" });

  test("a folder goes on by itself, and says what couldn't be added", async ({ owner }) => {
    const page = await owner.open("/drive");
    const mark = randomUUID().slice(0, 8);
    const name = (at) => `Day ${mark} ${String(at).padStart(2, "0")}.txt`;
    const files = Object.fromEntries(Array.from({ length: 5 }, (_, at) => [name(at), `Day ${at}`]));
    // The server takes every kind, so the test refuses one in its place.
    const broken = `Broken ${mark}.txt`;
    files[broken] = "Not this one";
    await owner.context.route("**/v2/files/create", (route) => {
      if (route.request().postDataJSON().name !== broken) return route.fallback();
      const json = { code: "invalid", message: "Not this one.", retryAfterMs: null };
      return route.fulfill({ status: 400, json });
    });
    // The server takes no more from this person for a while.
    await stage(owner.context, "full", { user: owner.user, ms: 8_000 });
    const { line, forget } = await pickFolder(page, `Diary ${mark}`, files);
    try {
      await expect(line).toContainText("0 of 6 files, ");
      await expect(line).toContainText("only so many files at a time. This waits, and goes on");
      await stage(owner.context, "outage", { on: true });
      await expect(line).toContainText("The server doesn't answer. This waits, and goes on");
      await stage(owner.context, "outage", { on: false });
      await expect(line).toContainText("5 of 6 files were added", { timeout: 60_000 });
      await expect(line).not.toContainText("This waits");
      await line.getByText("1 couldn't be added").click();
      await expect(line.getByRole("listitem")).toContainText(`${broken}: Not this one.`);
      // Trying again is only about that one.
      await press(line, "Try again");
      await expect(line).toContainText("5 of 6 files were added");
      await line.getByRole("button", { name: `Remove Diary ${mark}` }).click();
      await expect(line).toHaveCount(0);
    } finally {
      forget();
    }
  });
});

test("single files wait too while the server takes no more", async ({ owner }) => {
  const page = await owner.open("/drive");
  await expect(shelf(page, "My files")).toBeVisible();
  const files = [text(fresh("One"), "1"), text(fresh("Two"), "2"), text(fresh("Gone"), "3")];
  await stage(owner.context, "full", { user: owner.user, ms: 6_000 });
  await pick(page, "Add files", files);
  const waits = view(page).getByRole("list", { name: "Files to send" });
  await expect(waits.getByText("The server takes only so many files at a time. This waits")).toHaveCount(3);
  await waits.getByRole("button", { name: `Remove ${files[2].name}` }).click();
  for (const file of files.slice(0, 2)) await expect(link(page, file.name)).toBeVisible();
  // Nobody wants the third one any more, so it doesn't come after all.
  await expect(waits).toHaveCount(0);
  await expect(link(page, files[2].name)).toHaveCount(0);
});

test("a folder can be stopped, and what the server is making comes all the same", async ({
  owner,
}) => {
  const page = await owner.open("/drive");
  const mark = randomUUID().slice(0, 8);
  const name = (word) => `${word} ${mark}.txt`;
  const files = { [name("First")]: "1", [name("Second")]: "2", [name("Third")]: "3" };
  const make = "/v2/files/create";
  let making = 0;
  page.on("request", (request) => (making += Number(request.url().endsWith(make))));
  await stage(owner.context, "hold", { path: make });
  const { line, forget } = await pickFolder(page, `Letters ${mark}`, files);
  try {
    // Both have arrived as a whole, and the server makes files of them.
    await expect.poll(() => making).toBe(2);
    await line.getByRole("button", { name: `Stop adding Letters ${mark}` }).click();
    await expect(line).toHaveCount(0);
    await expect(page.getByText(`Letters ${mark}: 2 of 3 files were added`)).toBeVisible();
  } finally {
    await stage(owner.context, "hold");
    forget();
  }
  for (const word of ["First", "Second"]) await expect(link(page, name(word))).toBeVisible();
  // The third one never began.
  await expect(link(page, name("Third"))).toHaveCount(0);
  expect(making).toBe(2);
});

test("a folder that somebody drops leads to the button for it", async ({ owner }) => {
  const page = await owner.open("/drive");
  await expect(shelf(page, "My files")).toBeVisible();
  const name = fresh("Beside");
  // No script can drop a real folder, so the page is told that one of them is.
  await page.evaluate((name) => {
    const data = new DataTransfer();
    data.items.add(new File(["Bring rope"], name, { type: "text/plain" }));
    data.items.add(new File([""], "Trip"));
    const entry = DataTransferItem.prototype.webkitGetAsEntry;
    DataTransferItem.prototype.webkitGetAsEntry = function () {
      return { isDirectory: this.getAsFile()?.name === "Trip" };
    };
    const event = new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: data });
    document.querySelector("[data-view]:not([inert]) .library").dispatchEvent(event);
    DataTransferItem.prototype.webkitGetAsEntry = entry;
  }, name);
  await expect(view(page).getByText(/Press “Add a folder” and choose it there\.$/)).toBeVisible();
  // What lay beside it is added all the same.
  await expect(link(page, name)).toBeVisible();
  await expect(view(page).getByText("This can't be read.")).toHaveCount(0);
});
