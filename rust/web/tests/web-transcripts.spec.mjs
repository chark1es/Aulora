// Transcripts in the released client. The real server has none without a transcriber, so
// the fake one plays a workspace, a transcript that grows, and its summary.
import { readFile } from "node:fs/promises";
import { Hall } from "./hall.mjs";
import { expect, start, test } from "./support.mjs";

const view = (page) => page.locator("[data-view]:not([inert])");
const heading = (page) => view(page).getByRole("heading", { level: 1 });
const button = (within, name) => within.getByRole("button", { name, exact: true });
const dialog = (page, name) => page.getByRole("dialog", { name });
const turns = (page) =>
  view(page).getByRole("list", { name: "What was said" }).getByRole("listitem");

const DAY = 24 * 60 * 60 * 1000;
// Read once, or twelve minutes can be a millisecond short, and the page says 11.
const YESTERDAY = Date.now() - DAY;
const service = {
  installed: true,
  ready: true,
  model: "fixture",
  modelStatus: "ready",
  progress: null,
  error: null,
};
const transcript = (more = {}) => ({
  id: "t1",
  call: "c1",
  channel: null,
  meeting: null,
  startedBy: "eli",
  startedAt: YESTERDAY,
  endedAt: null,
  status: "active",
  title: "Roof repairs",
  lines: 3,
  summary: "none",
  expiresAt: null,
  canEdit: true,
  ...more,
});
const line = (id, speaker, name, startMs, text, more = {}) => ({
  id,
  speaker,
  name,
  text,
  startMs,
  endMs: startMs + 1_000,
  confidence: null,
  language: "en",
  edited: false,
  ...more,
});
const LINES = [
  line("l1", "user:mira", "Mira Solen", 0, "The north side leaks."),
  line("l2", "user:mira", "Mira Solen", 1_500, "We need new tyles."),
  line("l3", "guest:ada", "Ada", 4_000, "I can come on Friday."),
];
const summary = {
  title: "",
  overview: "The roof leaks on the north side.",
  keyPoints: ["New tiles are needed"],
  decisions: ["Ada repairs it"],
  actionItems: [{ text: "come on Friday", owner: "Ada" }],
  speakerHighlights: [],
  language: "en",
};

/** A workspace whose transcripts the test plays. */
class Library extends Hall {
  async opens(more = {}) {
    const sections = [["meetings", "available"]];
    await super.opens({ sections, addons: ["transcription"], ...more });
    await this.library(transcript());
  }

  async library(one, state = service) {
    const all = { transcripts: one ? [one] : [], service: state };
    await this.stream("transcripts", all, "service", state);
  }

  /** The transcript as it is now, with its lines and what is known besides. */
  async has(one, lines, more = {}) {
    this.now = one;
    await this.answer("transcripts.lines", { lines, next: null });
    await this.answer("transcripts.get", {
      transcript: one,
      summary: null,
      summaryModel: null,
      summaryAt: null,
      summaryEditedAt: null,
      summaryError: null,
      summariesGoTo: "summaries.example",
      ...more,
    });
    await this.stream("transcript:t1", { transcript: one, lines }, "transcript", one);
  }

  async says(lines, last) {
    await this.stream("transcript:t1", { transcript: this.now, lines }, "line", last);
  }
}

test("a transcript grows while people speak, and is corrected", async ({ page, server }) => {
  const hall = new Library(server);
  await hall.opens();
  await hall.has(transcript(), LINES.slice(0, 2));
  await start(page, "/meetings");
  await expect(view(page).getByRole("heading", { name: "Transcripts" })).toBeVisible();
  const list = view(page).getByRole("list", { name: "Transcripts" });
  await expect(list).toContainText("Running now");
  await list.getByRole("link", { name: "Roof repairs" }).click();
  await expect(heading(page)).toHaveText("Roof repairs");
  // What one person says without a pause is one turn.
  await expect(turns(page)).toHaveText([/Mira Solen.*The north side leaks\. We need new tyles\./]);
  await expect(view(page).getByText(/Whoever joined with a phone app/)).toBeVisible();
  await hall.says(LINES, LINES[2]);
  await expect(turns(page)).toHaveText([/Mira Solen/, /Ada \(guest\).*I can come on Friday\./]);

  await hall.answer("transcripts.edit_line", null);
  await button(view(page), "Correct what Mira Solen said at 0:00").click();
  const form = dialog(page, "Correct what was said");
  await form.getByRole("textbox", { name: "Part 2" }).fill("We need new tiles.");
  await button(form, "Save").click();
  await expect(form).toHaveCount(0);
  // Only what was changed is sent.
  const changed = { line: "l2", text: "We need new tiles.", before: LINES[1].text };
  expect(await hall.sent("transcripts.edit_line")).toEqual([changed]);
  const corrected = { ...LINES[1], text: changed.text, edited: true };
  await hall.says([LINES[0], corrected, LINES[2]], corrected);
  await expect(turns(page).first()).toContainText("new tiles.");
  await expect(turns(page).first()).toContainText("Corrected");

  // Two people correct the same. The second one sees that before anything is sent.
  await button(view(page), "Correct what Mira Solen said at 0:00").click();
  await form.getByRole("textbox", { name: "Part 1" }).fill("The north side is leaking.");
  const theirs = { ...LINES[0], text: "The north side has a leak.", edited: true };
  await hall.says([theirs, corrected, LINES[2]], theirs);
  await expect(form.getByText("Somebody else has changed this meanwhile.")).toBeVisible();
  await expect(form.getByRole("textbox", { name: "Part 1" })).toHaveValue("The north side is leaking.");
  await button(form, "Save").click();
  await button(form, "Keep mine").click();
  await button(form, "Save").click();
  await expect(form).toHaveCount(0);
  expect((await hall.sent("transcripts.edit_line")).slice(1)).toEqual([
    { line: "l1", text: "The north side is leaking.", before: theirs.text },
  ]);

  await hall.answer("transcripts.stop", null);
  await button(view(page), "Stop the transcript").click();
  await expect.poll(() => hall.sent("transcripts.stop")).toEqual([{ transcript: "t1" }]);
});

test("a correction that somebody is still writing stays when an older one is saved", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens();
  await hall.has(transcript(), LINES);
  await hall.answer("transcripts.edit_line", null);
  await start(page, "/transcripts/t1");
  const correct = (who) => button(view(page), `Correct what ${who}`).click();
  const form = dialog(page, "Correct what was said");
  const part = form.getByRole("textbox", { name: "Part 1" });
  // One that was on its way as the line broke is sent again.
  const sent = async () => [
    ...new Set((await hall.sent("transcripts.edit_line")).map(({ text }) => text)),
  ];
  await correct("Mira Solen said at 0:00");
  await part.fill("The north side leaks a lot.");
  // The answer takes long, and they go on writing.
  await server("outage", { on: true });
  await button(form, "Save").click();
  await part.fill("The north side leaks a lot, and the south side too.");
  await server("outage", { on: false });
  await expect.poll(sent).toEqual(["The north side leaks a lot."]);
  await page.waitForTimeout(500);
  await expect(part).toHaveValue("The north side leaks a lot, and the south side too.");

  // Or they close it and correct something else.
  await server("outage", { on: true });
  await button(form, "Save").click();
  await button(form, "Close").click();
  await expect(form).toHaveCount(0);
  await correct("Ada said at 0:04");
  await part.fill("I can come on Thursday.");
  await server("outage", { on: false });
  await expect.poll(sent).toHaveLength(2);
  await page.waitForTimeout(500);
  await expect(part).toHaveValue("I can come on Thursday.");
  await button(form, "Save").click();
  await expect(form).toHaveCount(0);
  expect(await sent()).toHaveLength(3);
});

test("a transcript with a gap says so, and closes it", async ({ page, server }) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 12 * 60_000 });
  // The stream has only the newest line, and the rest comes in pages.
  await hall.has(ended, [LINES[2]]);
  const next = { startMs: 0, place: 1 };
  const lines = { name: "transcripts.lines" };
  await server("answer", { ...lines, once: true, output: { lines: [LINES[0]], next } });
  const failure = { code: "unavailable", message: "Not now.", retryAfterMs: null };
  await server("answer", { ...lines, failure });
  const asked = [];
  page.on("request", (request) => {
    if (request.url().endsWith("/transcripts.lines")) asked.push(request.postDataJSON().after);
  });
  await start(page, "/transcripts/t1");
  const gap = page.getByRole("alert").filter({ hasText: "Some of what was said is missing here" });
  await expect(gap).toBeVisible();
  await expect(turns(page)).toHaveText([/The north side leaks\./, /I can come on Friday\./]);
  await expect(turns(page).first()).not.toContainText("tyles");
  await hall.answer("transcripts.lines", { lines: LINES.slice(1), next: null });
  await button(gap, "Try again").click();
  await expect(gap).toHaveCount(0);
  await expect(turns(page).first()).toContainText("We need new tyles.");
  // From where it failed, and not from the start.
  expect(asked.at(0)).toBeNull();
  expect(new Set(asked.slice(1).map((after) => JSON.stringify(after)))).toEqual(
    new Set([JSON.stringify(next)]),
  );
});

test("a page that comes after a correction doesn't undo it", async ({ page, server }) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 12 * 60_000 });
  await hall.has(ended, LINES);
  const last = line("l4", "user:mira", "Mira Solen", 9_000, "See you then.");
  await hall.answer("transcripts.lines", { lines: [...LINES, last], next: null });
  let release;
  const held = new Promise((resolve) => (release = resolve));
  let isRead;
  const read = new Promise((resolve) => (isRead = resolve));
  await page.route(/\/transcripts\.lines$/, async (route) => {
    const response = await route.fetch();
    isRead();
    await held;
    await route.fulfill({ response });
  });
  await start(page, "/transcripts/t1");
  await expect(turns(page).first()).toContainText("new tyles.");
  await read;
  const corrected = { ...LINES[1], text: "We need new tiles.", edited: true };
  await hall.says([LINES[0], corrected, LINES[2]], corrected);
  await expect(turns(page).first()).toContainText("new tiles.");
  release();
  await expect(turns(page).last()).toContainText("See you then.");
  await expect(turns(page).first()).toContainText("new tiles.");
});

test("a summary is asked for with the name of the host that gets the text", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 12 * 60_000 });
  await hall.has(ended, LINES);
  await hall.answer("transcripts.summarize", null);
  await start(page, "/transcripts/t1");
  await expect(view(page).getByText("There is no summary yet.")).toBeVisible();
  await button(view(page), "Write a summary").click();
  const sure = dialog(page, "Write a summary?");
  await expect(sure).toContainText("sends the whole transcript to summaries.example");
  expect(await hall.sent("transcripts.summarize")).toEqual([]);
  await button(sure, "Send it").click();
  await expect
    .poll(() => hall.sent("transcripts.summarize"))
    .toEqual([{ transcript: "t1", editedAt: null }]);
  await hall.has({ ...ended, summary: "pending" }, LINES);
  await expect(view(page).getByText("The summary is being written.")).toBeVisible();
  await hall.has({ ...ended, summary: "ready" }, LINES, { summary });
  await expect(view(page).getByText(summary.overview)).toBeVisible();
  await expect(view(page).getByText("Ada: come on Friday")).toBeVisible();
  await expect(view(page).getByText(/^A machine wrote this summary/)).toBeVisible();

  await hall.answer("transcripts.edit_summary", null);
  await button(view(page), "Correct the summary").click();
  const form = dialog(page, "Correct the summary");
  await form.getByRole("textbox", { name: /^Decisions/ }).fill("Ada repairs it\n\nEli pays");
  // Somebody else is quicker, and theirs isn't replaced without a word.
  const theirs = "Everybody agrees about the roof.";
  await hall.has({ ...ended, summary: "ready" }, LINES, { summary: { ...summary, overview: theirs } });
  await expect(page.getByText(theirs)).toBeVisible();
  await button(form, "Save").click();
  await expect(form.getByRole("alert")).toContainText("Somebody else has changed this summary");
  expect(await hall.sent("transcripts.edit_summary")).toEqual([]);
  await button(form, "Save").click();
  await expect(form).toHaveCount(0);
  const [{ summary: sent, before }] = await hall.sent("transcripts.edit_summary");
  // The server compares that with what it has.
  expect(before).toEqual({ ...summary, overview: theirs });
  expect(sent).toEqual({ ...summary, decisions: ["Ada repairs it", "Eli pays"] });
});

test("a new summary is asked for with the correction that somebody has read", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 60_000, summary: "ready" });
  await hall.has(ended, LINES, { summary, summaryEditedAt: 5 });
  const message = "Somebody has corrected this summary meanwhile.";
  await server("answer", { name: "transcripts.summarize", failure: { code: "conflict", message } });
  await start(page, "/transcripts/t1");
  await button(view(page), "Write a new summary").click();
  const sure = dialog(page, "Write a summary?");
  await expect(sure).toContainText("corrections are lost");
  // Another correction arrives while the question is open, and its words are the same.
  const theirs = "Everybody agrees about the roof.";
  const newer = { summary: { ...summary, overview: theirs }, summaryEditedAt: 9 };
  await hall.has(ended, LINES, newer);
  await expect(page.getByText(theirs)).toBeVisible();
  await button(sure, "Send it").click();
  await expect(page.getByText(message).first()).toBeVisible();
  // Whoever has read that one can ask again.
  await button(view(page), "Write a new summary").click();
  await button(sure, "Send it").click();
  const sent = async () => (await hall.sent("transcripts.summarize")).map((one) => one.editedAt);
  await expect.poll(sent).toEqual([5, 9]);
});

test("a transcript is found by what was said, saved as a file, and deleted", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 12 * 60_000 });
  await hall.library(ended);
  await hall.has(ended, LINES);
  // The server looks through a part of all transcripts for each answer.
  const next = { startedAt: 1, transcript: "t1", after: null };
  const search = { name: "transcripts.search", once: true };
  await server("answer", { ...search, output: { hits: [], next } });
  await server("answer", {
    ...search,
    output: { hits: [{ transcript: ended, line: LINES[2] }], next: null },
  });
  await start(page, "/meetings");
  await expect(view(page).getByText("12 min · 3 lines")).toBeVisible();
  const name = view(page).getByRole("textbox", { name: "Filter by title or channel" });
  await name.fill("nothing like this");
  await expect(view(page).getByText("None of these is called that.")).toBeVisible();
  await expect(view(page).getByRole("list", { name: "Transcripts" }).getByRole("link")).toHaveCount(0);
  await name.fill("");
  await expect(view(page).getByRole("list", { name: "Transcripts" }).getByRole("link")).toHaveCount(1);
  const field = view(page).getByRole("textbox", { name: "Search what was said" });
  await field.fill("friday");
  await field.press("Enter");
  const found = view(page).getByRole("list", { name: "Found" });
  await expect(found).toContainText("Ada: I can come on Friday.");
  await found.getByRole("link", { name: "Roof repairs" }).click();
  await expect(heading(page)).toHaveText("Roof repairs");

  const place = { startMs: 1_500, place: 2 };
  const part = { name: "transcripts.export", once: true };
  await server("answer", { ...part, output: { text: "# Roof repairs\n", next: place } });
  await server("answer", { ...part, output: { text: "Mira: It leaks.\n", next: null } });
  const saved = page.waitForEvent("download");
  await button(view(page), "Save as a file").click();
  const file = await saved;
  expect(file.suggestedFilename()).toBe("transcript.md");
  expect(await readFile(await file.path(), "utf8")).toBe("# Roof repairs\nMira: It leaks.\n");

  await hall.answer("transcripts.delete", null);
  await button(view(page), "Delete").click();
  await button(dialog(page, "Delete this transcript?"), "Delete").click();
  await expect(heading(page)).toHaveText("Meetings");
  expect(await hall.sent("transcripts.delete")).toEqual([{ transcript: "t1" }]);
});

test("older hits are about what was looked for, whatever is typed since", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens();
  const ended = transcript({ status: "ended", endedAt: YESTERDAY + 12 * 60_000 });
  await hall.library(ended);
  const next = { startedAt: 1, transcript: "t1", after: null };
  const search = { name: "transcripts.search", once: true };
  const hit = (one) => ({ transcript: ended, line: one });
  await server("answer", { ...search, output: { hits: [hit(LINES[0])], next } });
  await server("answer", { ...search, output: { hits: [hit(LINES[1])], next: null } });
  const asked = [];
  page.on("request", (request) => {
    if (request.url().endsWith("/transcripts.search")) asked.push(request.postDataJSON().text);
  });
  await start(page, "/meetings");
  const field = view(page).getByRole("textbox", { name: "Search what was said" });
  await field.fill("e");
  await field.press("Enter");
  const found = view(page).getByRole("list", { name: "Found" });
  await expect(found).toContainText("The north side leaks.");
  await field.fill("friday");
  await button(view(page), "Look through older ones").click();
  await expect(found).toContainText("We need new tyles.");
  expect(asked).toEqual(["e", "e"]);
});

test("the settings show a download, and send only what was changed", async ({ page, server }) => {
  const hall = new Library(server);
  await hall.opens();
  await hall.library(null, { ...service, ready: false, modelStatus: "notInstalled" });
  await hall.answer("transcripts.install_model", null);
  await hall.answer("transcripts.settings", {
    provider: "openrouter",
    baseUrl: "https://openrouter.ai/api/v1",
    model: "",
    language: null,
    style: null,
    retentionDays: 30,
    addressProblem: null,
    hasKey: true,
    service,
  });
  await hall.answer("transcription.settings", null);
  await start(page, "/meetings");
  await button(view(page), "Settings for transcripts").click();
  const form = dialog(page, "Settings for transcripts");
  await button(form, "Download the speech model").click();
  await expect.poll(() => hall.sent("transcripts.install_model")).toHaveLength(1);
  await hall.library(null, { ...service, ready: false, modelStatus: "downloading", progress: 40 });
  await expect(form.getByText("The speech model is being downloaded. 40 %")).toBeVisible();

  await expect(form.getByText(/^There is one already/)).toBeVisible();
  const days = form.getByRole("spinbutton", { name: "Days" });
  await days.fill("4000");
  await button(form, "Save").click();
  await expect(form.getByRole("alert")).toContainText("from 0 to 3650");
  await days.fill("90");
  await form.getByRole("textbox", { name: "Language of summaries" }).fill("German");
  await button(form, "Save").click();
  await expect(form).toHaveCount(0);
  const routes = (await hall.read()).filter(({ route }) => route === "transcription.settings");
  const nothing = { provider: null, baseUrl: null, key: null, model: null, style: null };
  expect(routes.map(({ args }) => args)).toEqual([
    { ...nothing, language: "German", retentionDays: 90 },
  ]);
});

test("the newest of a call stands beside it, and follows until somebody scrolls back", async ({
  page,
  server,
}) => {
  const hall = new Library(server);
  await hall.opens({ voiceEnabled: true });
  const person = (user, guest, more = {}) => ({
    user,
    generation: 1,
    identity: `${user}#1`,
    guest,
    joinedAt: 0,
    media: { muted: false, deafened: false, camera: false, sharing: false },
    silenced: false,
    client: null,
    rights: null,
    ...more,
  });
  const call = (version, participants) => ({
    id: "c1",
    channel: null,
    kind: "voice",
    status: "active",
    initiator: "mira",
    version,
    room: 1,
    startedAt: Date.now() - 65_000,
    ringing: [],
    sharer: null,
    participants,
    aloneDeadline: null,
    aloneTimeoutSeconds: null,
    endedBecause: null,
    transcript: "t1",
    putOut: null,
    report: false,
    serverNow: Date.now(),
  });
  const ada = person("g1", "Ada");
  const all = { available: true, calls: [call(1, [ada])] };
  await hall.stream("calls", all, "calls", all);
  // Nobody may speak, so no microphone is asked for. There is no LiveKit behind it, but the
  // seat is there while the engine tries.
  const rights = { speak: false, camera: false, share: false };
  await hall.answer("calls.join", {
    type: "joined",
    call: call(2, [ada, person("eli", null, { client: "tab", rights })]),
    generation: 1,
    created: false,
  });
  await hall.answer("calls.relay", null);
  // Whoever may not speak is muted, and the server hears it.
  await hall.answer("calls.set_media", "held");
  await hall.answer("calls.grant", {
    type: "grant",
    grant: {
      url: "wss://localhost:38443/livekit",
      token: "fixture-token",
      generation: 1,
      room: 1,
      expiresAt: 0,
      serverNow: 0,
      rights,
    },
  });
  const many = Array.from({ length: 60 }, (_, at) =>
    line(`m${at}`, `guest:${at % 2}`, at % 2 ? "Ada" : "Ben", at * 2_000, `Part ${at}.`),
  );
  await hall.has(transcript(), many);
  await start(page, "/calls/c1");
  await button(view(page), "Join").click();
  await button(view(page), "Text of the call").click();
  const text = view(page).getByRole("region", { name: "Text of the call" });
  const newest = text.getByText("Part 59.");
  await expect(newest).toBeInViewport();
  const more = line("m60", "guest:0", "Ben", 120_000, "Part 60.");
  await hall.says([...many, more], more);
  await expect(text.getByText("Part 60.")).toBeInViewport();
  // Whoever reads something older isn't moved away from it.
  const box = text.locator("[tabindex='0']");
  await box.evaluate((element) => element.scrollTo(0, 0));
  await expect(text.getByText("Part 0.")).toBeInViewport();
  const last = line("m61", "guest:1", "Ada", 122_000, "Part 61.");
  await hall.says([...many, more, last], last);
  await expect(text.getByText("Part 61.")).toHaveCount(1);
  await expect(text.getByText("Part 0.")).toBeInViewport();
  await expect(text.getByRole("link", { name: "Open the whole transcript" })).toHaveAttribute(
    "href",
    "/transcripts/t1",
  );
});
