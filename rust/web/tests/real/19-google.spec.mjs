// Google Drive. The server is the real one, and only what it would have from Google is played.
import { randomUUID } from "node:crypto";
import { expect, heading, test, view } from "./people.mjs";

const NOW = Date.now();
const press = (within, name) => within.getByRole("button", { name, exact: true }).click();
const list = (page, name) => view(page).getByRole("list", { name, exact: true });
const paragraph = (index, text) => ({
  block: "paragraph", index, text, locked: [], runs: [], style: null, align: null, list: null,
});
const pick = (name, can, more = {}) => ({
  connection: "c1", driveFile: name, until: NOW + 86_400_000, linked: null,
  seen: { name, can, why: null }, ...more,
});
const connected = [
  {
    service: "googleDrive", state: "active", id: "c1", access: "write", lost: null,
    account: { id: "g1", name: "mira@example.test" }, connectedAt: NOW, restingUntil: null,
  },
];

// The service worker would ask by itself, and the test couldn't answer.
test.use({ serviceWorkers: "block" });

/** Answers these paths of the server. A function gets what was asked, and can say `refused`, with
 * its `code` if it isn't that the server can't now. */
async function played(owner, answers) {
  const asked = [];
  for (const [path, answer] of Object.entries(answers)) {
    await owner.context.route(`**${path}`, async (route) => {
      const body = route.request().postDataJSON();
      asked.push([path, body]);
      const json = typeof answer === "function" ? await answer(body, route) : answer;
      const failure = { code: json?.code ?? "unavailable", message: json?.refused };
      const status = json?.code ? 400 : 503;
      await route.fulfill(json?.refused ? { status, json: failure } : { json });
    });
  }
  return (path) => asked.filter(([own]) => own === path).map(([, body]) => body);
}

test("whoever hasn't connected Google sees nothing of it", async ({ owner }) => {
  const page = await owner.open("/drive");
  const lists = view(page).getByRole("navigation", { name: "Lists of files" });
  await expect(lists.getByRole("button", { name: "My files" })).toBeVisible();
  await expect(lists.getByRole("button", { name: "Google Drive" })).toHaveCount(0);
  const parts = await page.evaluate(() =>
    performance.getEntriesByType("resource").filter(({ name }) => name.includes("part-google")),
  );
  expect(parts).toEqual([]);
});

test("picked files, one's documents and notices are in one place", async ({ owner }) => {
  const documents = [
    {
      id: "d1", name: "Winter plan", kind: "document", modifiedAt: NOW, addedAt: NOW, connected: true,
    },
  ];
  const history = { versions: 7, pinned: 2, unpinned: 5, headroom: 178, earlyPurge: false };
  const answers = [{ refused: "Google is busy." }, history];
  const asked = await played(owner, {
    "/v2/files/drive/history": () => answers.shift(),
    "/v2/query/connections.list": connected,
    "/v2/files/drive/picked": [
      pick("Tides.docx", "link"),
      pick("Crew", "google"),
      pick("Song.mp3", "nothing", { seen: { name: "Song.mp3", can: "nothing", why: "It is too large." } }),
    ],
    "/v2/query/files.google": () => documents,
    "/v2/query/files.notices": [
      { id: "n1", kind: "conflict", file: "f1", lines: ["Two people changed Tides.docx."], at: NOW },
    ],
    "/v2/query/files.driveTerms": { id: "t7", text: ["Both are kept the same.", "Old versions stay pinned."] },
    "/v2/files/google/add": () => {
      const added = { ...documents[0], id: "d2", name: "Crew" };
      documents.push(added);
      return added;
    },
    "/v2/files/google/view": ({ part }) => ({
      modifiedAt: NOW,
      parts: 2,
      content: {
        kind: "word",
        holds: { styles: [], blocks: [paragraph(part, part ? "Bring skis" : "Over the ridge")] },
      },
    }),
    "/v2/files/drive/link": () => "0".repeat(32),
  });
  const page = await owner.open("/drive");
  const lists = view(page).getByRole("navigation", { name: "Lists of files" });
  await press(lists, "Google Drive");
  const picks = list(page, "Picked files");
  await expect(picks.getByRole("listitem")).toHaveCount(3);
  await expect(picks).toContainText("It is too large.");
  // It stands still beside the longer list of places, or nobody could press anything in it.
  const heights = () =>
    picks.evaluate(async (list) => {
      const seen = new Set();
      for (let n = 0; n < 20; n++) {
        await new Promise(requestAnimationFrame);
        seen.add(list.getBoundingClientRect().height);
      }
      return seen.size;
    });
  await expect.poll(heights).toBe(1);
  // Each has its real height before it is on screen, so none moves away under a finger.
  const guessed = await picks
    .getByRole("listitem")
    .evaluateAll((all) => all.filter((one) => getComputedStyle(one).contentVisibility === "auto").length);
  expect(guessed).toBe(0);
  await expect(list(page, "Notices")).toContainText("Two people changed Tides.docx.");

  await press(picks, "Put it on your list: Crew");
  const own = list(page, "Google Docs, Sheets and Slides");
  await expect(own.getByRole("listitem")).toHaveCount(2);
  expect(asked("/v2/files/google/add")).toEqual([{ connection: "c1", driveFile: "Crew" }]);

  // Reading one, and back again.
  await press(own, "Read Winter plan");
  const content = view(page).getByRole("document", { name: "Content of the file" });
  await expect(content).toContainText("Over the ridge");
  await expect(content).toContainText("Bring skis");
  await expect(view(page).getByRole("button", { name: "Back to the list" })).toBeFocused();
  await press(view(page), "Back to the list");
  await expect(own).toBeVisible();

  // Nothing is linked before the terms and Google's numbers were there to read.
  await press(picks, "Keep both the same: Tides.docx");
  const dialog = page.getByRole("dialog", { name: /^Keep this file the same/ });
  await expect(dialog).toContainText("Old versions stay pinned.");
  await expect(dialog.getByRole("alert")).toContainText("Google is busy.");
  const agree = dialog.getByRole("button", { name: "Link this file" });
  await expect(agree).toHaveAttribute("aria-disabled", "true");
  await agree.click({ force: true });
  await press(dialog, "Try again");
  await expect(dialog).toContainText("Google Drive has at least 7 versions of this file.");
  await expect(dialog.getByRole("alert")).toHaveCount(0);
  await expect(agree).toHaveAttribute("aria-disabled", "false");
  expect(asked("/v2/files/drive/link")).toEqual([]);
  const which = { connection: "c1", driveFile: "Tides.docx" };
  expect(asked("/v2/files/drive/history")).toEqual([which, which]);
  await agree.click();
  await expect(heading(page)).toHaveText("Not available");
  const [link] = asked("/v2/files/drive/link");
  expect(link).toMatchObject({ driveFile: "Tides.docx", agreed: "t7", place: { kind: "private" } });

  // The page behind it was kept, and nothing stands in front of it.
  await page.goBack();
  await expect(picks).toBeVisible();
  await expect(dialog).toHaveCount(0);
  await press(lists, "My files");
  await expect(picks).toHaveCount(0);
});

test("a linked file says how its link stands", async ({ owner, member }) => {
  const theo = await member("Theo Park");
  const file = randomUUID().replaceAll("-", "");
  const once = { save: randomUUID(), epoch: Date.now() };
  const place = { kind: "private" };
  const name = `Tides ${file.slice(0, 8)}.txt`;
  await owner.post("/v2/files/new", { file, once, name, format: "text", place });
  const link = {
    state: "stopped", reasons: ["the file's audience changed: review it"], notices: [],
    audience: "a1", revision: 1, copy: null,
    history: { versions: 9, pinned: 3, unpinned: 6, headroom: 100, earlyPurge: true },
    gaps: [{ id: 1, reason: "G8", detail: "Version 4 may be missing.", reviewed: false }],
  };
  await played(owner, {
    "/v2/query/files.open": async (_, route) => {
      const opened = await (await route.fetch()).json();
      return { ...opened, links: ["l1"] };
    },
    "/v2/files/drive/status": () => link,
  });
  const page = await owner.open(`/drive/${file}`);
  const stands = view(page).getByRole("region", { name: "Google Drive" });
  await expect(stands).toContainText("has stopped until somebody looks at it");
  await expect(stands).toContainText("Version 4 may be missing.");
  await expect(stands).toContainText("delete old ones earlier than after 30 days");
  await expect(stands).toContainText("You can settle this in the desktop app.");
  // The server names no audience to anybody but the person whose account it is.
  link.audience = null;
  link.holder = theo.user;
  link.waitingSince = NOW - 900_000;
  await page.reload();
  await expect(stands).toContainText("has to agree to them first. Ask Theo Park.");
  await expect(stands).not.toContainText("You can settle this");
  await expect(stands).toContainText("A version of this file has waited since");
  // The copy of a conflict isn't taken for the file.
  link.isCopy = true;
  await page.reload();
  await expect(stands).toContainText("Google Drive also has a copy with your version.");
  await expect(stands).not.toContainText("The link to Google Drive has stopped");
});

test("a link is ended with the keyboard, and goes from every open page", async ({ owner }) => {
  const file = randomUUID().replaceAll("-", "");
  const once = { save: randomUUID(), epoch: Date.now() };
  const name = `Moon ${file.slice(0, 8)}.txt`;
  const place = { kind: "private" };
  await owner.post("/v2/files/new", { file, once, name, format: "text", place });
  const nothing = { unsent: false, uncertain: false, missing: false, conflict: false, copy: false };
  const link = {
    state: "active", reasons: [], notices: [], audience: "a1", revision: 1, copy: null, gaps: [],
    history: { versions: 2, pinned: 0, unpinned: 2, headroom: 180, earlyPurge: false },
    ending: { ...nothing },
  };
  let links = ["l1"];
  const asked = await played(owner, {
    "/v2/query/files.open": async (_, route) => {
      const opened = await (await route.fetch()).json();
      return { ...opened, links };
    },
    "/v2/files/drive/status": () => link,
    "/v2/files/drive/decide": async ({ step }) => {
      // Somebody has saved it since the question was opened.
      if (!step.seen.unsent) {
        link.ending.unsent = true;
        return { refused: "More is open on this link by now. Look at it again.", code: "invalid" };
      }
      links = [];
      // The real server says so to everybody who has the file open.
      await owner.run("files.rename", { file, name: `New ${name}` });
      return null;
    },
  });
  const [page, other] = [await owner.open(`/drive/${file}`), await owner.open(`/drive/${file}`)];
  const stands = (page) => view(page).getByRole("region", { name: "Google Drive" });
  for (const one of [page, other]) await expect(stands(one)).toContainText("Both are kept the same.");
  const button = stands(page).getByRole("button", { name: "End the link…" });
  const dialog = page.getByRole("dialog", { name: "End the link to Google Drive?" });
  await button.press("Enter");
  await expect(dialog).toContainText("Both files stay as they are");
  await expect(dialog).toContainText("This can’t be undone.");
  // Escape keeps the link, and the button has the focus again.
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(button).toBeFocused();
  expect(asked("/v2/files/drive/decide")).toEqual([]);

  await page.keyboard.press("Enter");
  await dialog.getByRole("button", { name: "End the link", exact: true }).press("Enter");
  // The question stays open, and says what is new.
  await expect(dialog.getByRole("alert")).toContainText("More is open on this link by now.");
  await expect(dialog).toContainText("The newest version from here isn’t in Google Drive yet.");
  await expect(dialog.getByRole("button", { name: "Wait", exact: true })).toBeVisible();
  await dialog.getByRole("button", { name: "End it all the same", exact: true }).press("Enter");
  await expect(page.getByText(/^The link to Google Drive has ended\. Both files stay/)).toBeVisible();
  for (const one of [page, other]) await expect(stands(one)).toHaveCount(0);
  await expect(dialog).toHaveCount(0);
  await expect(heading(page)).toBeFocused();
  const step = (seen) => ({ link: "l1", step: { do: "end", seen: { ...nothing, ...seen } } });
  expect(asked("/v2/files/drive/decide")).toEqual([step({}), step({ unsent: true })]);
});

test("whoever may not end a link isn't offered it", async ({ owner }) => {
  const file = randomUUID().replaceAll("-", "");
  const once = { save: randomUUID(), epoch: Date.now() };
  const place = { kind: "private" };
  const name = `Star ${file.slice(0, 8)}.txt`;
  await owner.post("/v2/files/new", { file, once, name, format: "text", place });
  await played(owner, {
    "/v2/query/files.open": async (_, route) => {
      const opened = await (await route.fetch()).json();
      return { ...opened, links: ["l1"] };
    },
    "/v2/files/drive/status": {
      state: "active", reasons: [], notices: [], audience: null, revision: 1, copy: null, gaps: [],
      history: { versions: 2, pinned: 0, unpinned: 2, headroom: 180, earlyPurge: false },
      ending: null,
    },
  });
  const page = await owner.open(`/drive/${file}`);
  const stands = view(page).getByRole("region", { name: "Google Drive" });
  await expect(stands).toContainText("Both are kept the same.");
  await expect(stands.getByRole("button", { name: "End the link…" })).toHaveCount(0);
});
