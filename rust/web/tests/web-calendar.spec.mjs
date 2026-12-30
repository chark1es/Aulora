// The calendar in the released client. The fake server plays a workspace and what the server
// has read from Google.
import { expect, start, test } from "./support.mjs";

test.use({ timezoneId: "Europe/Berlin", serviceWorkers: "block" });

const HOUR = 3_600_000;
const view = (page) => page.locator("[data-view]:not([inert])");
const heading = (page) => view(page).getByRole("heading", { level: 1 });
const button = (page, name) => view(page).getByRole("button", { name, exact: true });
const dialog = (page, name) => page.getByRole("dialog", { name });
const personal = { member: true, directs: [], more: false, preferences: [] };

// A Wednesday, in winter.
const DAY = "2027-03-03";
const at = (time, day = DAY) => Date.parse(`${day}T${time}:00+01:00`);
const time = (moment) => ({ at: moment, zone: "Europe/Berlin" });
const event = (id, title, from, to, more = {}) => ({
  calendar: "work",
  event: id,
  series: null,
  title,
  description: null,
  location: null,
  start: time(from),
  end: time(to),
  tentative: false,
  url: `https://calendar.google.com/event?eid=${id}`,
  guests: [],
  editable: true,
  version: "v1",
  meeting: null,
  incomplete: false,
  ...more,
});
const meeting = (id, title, from) => ({
  id,
  title,
  description: "Bring the maps.",
  startsAt: from,
  durationMinutes: 30,
  leadMinutes: 10,
  opensAt: from - 600_000,
  endsAt: from + HOUR / 2,
  channel: null,
  inviteOnly: true,
  people: ["eli"],
  roles: [],
  createdBy: "eli",
  status: "scheduled",
  locked: false,
  call: null,
  invited: true,
  hosts: true,
  early: true,
  copied: true,
});
const work = {
  id: "work",
  name: "Work",
  color: "#0b8043",
  timeZone: "Europe/Berlin",
  primary: true,
  role: "owner",
  selected: true,
  syncedAt: 1,
};

/** From now on this browser has no room for anything while `window.full` is true. */
const canBeFull = (page) =>
  page.addInitScript(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (...args) {
      if (window.full) throw new DOMException("There is no room", "QuotaExceededError");
      return put.apply(this, args);
    };
  });

/** From now on the clock of the page can be set: `window.shift` is in milliseconds. */
const hasClock = (page) =>
  page.addInitScript(() => {
    const now = Date.now;
    window.shift = 0;
    Date.now = () => now() + window.shift;
  });
/**
 * Nothing that is stored can be read any more until the server says yes again, as after weeks without
 * it. Not with weeks that go by: then the page connects anew by itself, and nobody knows when.
 */
const locksStore = (page) => page.evaluate(() => (window.shift = -60 * 60 * 1000));

/** The workspace of one member. */
class Hall {
  constructor(server) {
    this.server = server;
  }

  answer(name, output, more = {}) {
    return this.server("answer", { name, output, ...more });
  }

  events(events, more = {}) {
    return this.answer("calendar.events", { events, more: false, since: null, ...more });
  }

  /** What the client asked for last under this name. */
  async sent(name) {
    this.log = [...(this.log ?? []), ...(await this.server("log")).log];
    const frames = this.log.map(({ frame }) => frame);
    const own = frames.filter((frame) => frame?.type === "command" && frame.name === name);
    return own.at(-1)?.args;
  }

  /** The IDs under which the client asked for this, each time. */
  async operations(name) {
    await this.sent(name);
    const frames = this.log.map(({ frame }) => frame);
    const own = frames.filter((frame) => frame?.type === "command" && frame.name === name);
    return own.map((frame) => frame.op);
  }

  tell(kind, data = {}) {
    const stream = "user:eli";
    return this.server("play", { stream, snapshot: personal, kind, data });
  }

  async opens({ access = "write", meetings = [], permissions = "0" } = {}) {
    await this.server("sign-in");
    const play = (stream, snapshot) => this.server("play", { stream, snapshot });
    await play("user:eli", personal);
    await play("workspace", {
      workspace: {
        id: "w",
        name: "Ridgeline",
        description: "",
        iconSeed: "ridgeline",
        logo: null,
        owners: ["mira"],
        inviteOnly: false,
        voiceEnabled: false,
        videoEnabled: false,
        screenShareEnabled: false,
        maxCallParticipants: 10,
        addons: ["calendar", "scheduledCalls"],
      },
      roles: [],
      categories: [],
      access: {
        me: {
          user: "eli",
          owner: false,
          nickname: null,
          roles: [],
          timeoutUntil: null,
          permissions,
          sections: [],
        },
        channels: [],
        more: false,
      },
    });
    await play("meetings", { meetings, own: [], waiting: [] });
    await this.answer("meetings.list", []);
    await this.answer("connections.list", [
      {
        service: "googleCalendar",
        state: access ? "active" : "notConnected",
        id: access ? "g1" : null,
        account: access ? { id: "7", name: "eli@example.com" } : null,
        access,
        lost: null,
        connectedAt: null,
        restingUntil: null,
      },
    ]);
    await this.answer("calendar.list", [work]);
    await this.events([]);
  }
}

const withHall = test.extend({
  hall: async ({ server }, use) => use(new Hall(server)),
});

withHall("a week has the events at Google and the meetings once", async ({ page, hall }) => {
  const sync = meeting("m1", "Map sync", at("11:00"));
  await hall.opens({ meetings: [sync] });
  await hall.events([
    event("e1", "Standup", at("09:00"), at("09:15")),
    event("e2", "Fair", 0, 0, {
      start: { date: "2027-03-04" },
      end: { date: "2027-03-06" },
    }),
    event("e3", "Map sync", at("11:00"), at("11:30"), { meeting: "m1" }),
  ]);
  await start(page, `/calendar/day/${DAY}`);
  await expect(heading(page)).toHaveText("Calendar");
  await expect(view(page)).toContainText("Wednesday, 3 March 2027");
  await button(page, "Week").click();
  await expect(view(page)).toContainText("1 to 7 March 2027");
  await expect(view(page).locator("[data-day]")).toHaveCount(7);
  const entry = (name) => view(page).getByRole("button", { name });
  await expect(entry(/^Standup, .*09:00 to 09:15$/)).toHaveCount(1);
  await expect(entry(/^Map sync, .*11:00 to 11:30$/)).toHaveCount(1);
  // It takes two days, and the end isn't one of them.
  await expect(entry(/^Fair, /)).toHaveCount(2);

  await entry(/^Map sync, /).click();
  const about = dialog(page, "Map sync");
  await expect(about).toContainText("Bring the maps.");
  const link = about.getByRole("link", { name: "Open the meeting" });
  await expect(link).toHaveAttribute("href", "/meetings/m1");
});

withHall("the arrow keys go from day to day", async ({ page, hall }) => {
  await hall.opens();
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "Month").click();
  const day = (date) => view(page).locator(`[data-day="${date}"]`);
  // Whole weeks from 1 March to 4 April.
  await expect(view(page).locator("[data-day]")).toHaveCount(35);
  await day(DAY).focus();
  await page.keyboard.press("ArrowRight");
  await expect(day("2027-03-04")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(day("2027-03-11")).toBeFocused();
  await page.keyboard.press("PageDown");
  await expect(day("2027-04-11")).toBeFocused();
  await expect(view(page)).toContainText("April 2027");
  await page.keyboard.press("Enter");
  await expect(view(page)).toContainText("Sunday, 11 April 2027");
});

withHall("an event is written, and stays until Google has it", async ({ page, hall }) => {
  await hall.opens();
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "New event").click();
  const form = dialog(page, "New event");
  await form.getByRole("textbox", { name: "Title" }).fill("Survey");
  await expect(form.getByLabel("Starts at")).toHaveValue("09:00");
  await form.getByLabel("Starts at").fill("10:30");
  await form.getByLabel("Starts at").blur();
  // It stays as long as it was.
  await expect(form.getByLabel("Ends at")).toHaveValue("11:30");
  await form.getByRole("button", { name: "Close" }).click();
  await expect(view(page)).toContainText("You have an event that isn’t saved.");
  await page.reload();
  await button(page, "Go on").click();
  await expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("Survey");
  await expect(form.getByLabel("Starts at")).toHaveValue("10:30");

  await hall.answer("calendar.create", { id: "w1", event: "e9" });
  await hall.answer("calendar.write", { state: "sending" });
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toContainText("Your event is on its way to Google Calendar.");
  await expect(form.getByRole("button", { name: "Save" })).toBeDisabled();
  await hall.answer("calendar.write", { state: "failed", message: "Google is resting." });
  await hall.tell("calendar.write", { id: "w1" });
  await expect(form.getByRole("alert")).toHaveText("Google is resting.");
  await expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("Survey");

  await hall.answer("calendar.create", { id: "w2", event: "e9" });
  await hall.answer("calendar.write", { state: "done" });
  await hall.events([event("e9", "Survey", at("10:30"), at("11:30"))]);
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  const survey = view(page).getByRole("button", { name: /^Survey, .*10:30 to 11:30$/ });
  await expect(survey).toBeVisible();
  await expect(view(page)).not.toContainText("isn’t saved");
});

withHall("a page that closes before the answer doesn't save it twice", async ({ page, hall }) => {
  await hall.opens();
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "New event").click();
  const form = dialog(page, "New event");
  await form.getByRole("textbox", { name: "Title" }).fill("Survey");
  // The server can have done it, and nobody hears of that.
  const failure = { code: "unavailable", message: "Not now." };
  await hall.answer("calendar.create", null, { failure });
  await form.getByRole("button", { name: "Save" }).click();
  await expect.poll(async () => (await hall.operations("calendar.create")).length).toBe(1);
  await expect(form.getByRole("button", { name: "Save" })).toBeDisabled();
  await hall.answer("calendar.create", { id: "w1", event: "e9" });
  await hall.answer("calendar.write", { state: "done" });
  await hall.events([event("e9", "Survey", at("09:00"), at("10:00"))]);
  await page.reload();
  await expect(view(page).getByRole("button", { name: /^Survey, / })).toBeVisible();
  await expect(view(page)).not.toContainText("on its way");
  const operations = await hall.operations("calendar.create");
  expect(operations.length).toBeGreaterThan(1);
  expect(new Set(operations).size).toBe(1);
});

withHall("an event doesn't leave before this browser has it", async ({ page, hall }) => {
  await hall.opens();
  await canBeFull(page);
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "New event").click();
  const form = dialog(page, "New event");
  const title = form.getByRole("textbox", { name: "Title" });
  await title.fill("Survey");
  await page.evaluate(() => (window.full = true));
  await hall.answer("calendar.create", { id: "w1", event: "e9" });
  await hall.answer("calendar.write", { state: "done" });
  const save = form.getByRole("button", { name: "Save" });
  await save.click();
  // A crash would forget that it was sent, and the next page would send it again. Nobody says that it
  // wasn't sent, because the next start can find it.
  await expect(form.getByRole("alert")).toHaveText(/^This browser can’t store this right now/, {
    timeout: 20_000,
  });
  await expect(form.getByRole("alert")).toContainText("It leaves by itself");
  await expect(title).toHaveValue("Survey");
  await expect(save).toBeDisabled();
  expect(await hall.operations("calendar.create")).toEqual([]);

  await page.evaluate(() => (window.full = false));
  await expect(form).toHaveCount(0, { timeout: 60_000 });
  expect((await hall.operations("calendar.create")).length).toBe(1);
});

withHall("an event that this browser remembers late leaves a newer one alone", async ({ page, hall }) => {
  await hall.opens();
  await hasClock(page);
  // On a phone, what the page says about its locked store can stand above the button.
  await page.addLocatorHandler(page.getByRole("button", { name: "Dismiss" }), (one) => one.click());
  await start(page, `/calendar/day/${DAY}`);
  const form = dialog(page, "New event");
  const title = form.getByRole("textbox", { name: "Title" });
  const unsaved = view(page).getByText("You have an event that isn’t saved.");
  await button(page, "New event").click();
  await title.fill("Survey");
  await form.getByRole("button", { name: "Close" }).click();
  await expect(unsaved).toBeVisible();

  // Another page is open for long, and then this one is drawn anew.
  await start(page, "/settings");
  await expect(view(page)).toBeVisible();
  await locksStore(page);
  await page.evaluate((path) => {
    const link = document.createElement("a");
    link.href = path;
    document.querySelector("[data-view]:not([inert])").append(link);
    link.click();
    link.remove();
  }, `/calendar/day/${DAY}`);
  await button(page, "New event").click();
  await expect(title).toHaveValue("");
  await title.fill("Repairs");
  await hall.server("drop");
  await expect(form.getByRole("alert")).toContainText("You began another event here earlier", {
    timeout: 30_000,
  });
  await expect(title).toHaveValue("Repairs");

  // Both are still there after a reload, one after the other.
  await form.getByRole("button", { name: "Close" }).click();
  await page.reload();
  await button(page, "Go on").click();
  await expect(title).toHaveValue("Repairs");
  await form.getByRole("button", { name: "Discard" }).click();
  await expect(form).toHaveCount(0);
  await button(page, "Go on").click();
  await expect(title).toHaveValue("Survey");
  await form.getByRole("button", { name: "Discard" }).click();
  await expect(form).toHaveCount(0);
  await expect(unsaved).toHaveCount(0);
});

withHall("a question that fails once is asked again", async ({ page, hall }) => {
  await hall.opens();
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "New event").click();
  const form = dialog(page, "New event");
  await form.getByRole("textbox", { name: "Title" }).fill("Survey");
  await hall.answer("calendar.create", { id: "w1", event: "e9" });
  const failure = { code: "unavailable", message: "Not now." };
  await hall.answer("calendar.write", null, { failure, once: true });
  await hall.answer("calendar.write", { state: "done" });
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0, { timeout: 15_000 });
});

withHall("whoever deletes an event decides whether guests hear of it", async ({ page, hall }) => {
  await hall.opens();
  const guest = { email: "mira@example.com", name: "Mira", answer: "accepted" };
  await hall.events([
    event("e1", "Review", at("14:00"), at("15:00"), {
      guests: [{ ...guest, own: false, organizer: false }],
    }),
  ]);
  await start(page, `/calendar/day/${DAY}`);
  await view(page).getByRole("button", { name: /^Review, / }).click();
  const about = dialog(page, "Review");
  await expect(about).toContainText("Mira: Coming");
  await about.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(about.getByRole("button", { name: "Delete and tell the guests" })).toBeVisible();
  await about.getByRole("button", { name: "Keep it" }).click();
  await expect(about.getByRole("button", { name: "Change" })).toBeVisible();
  await about.getByRole("button", { name: "Delete", exact: true }).click();
  await hall.answer("calendar.delete", { id: "w3", event: "e1" });
  await hall.answer("calendar.write", { state: "done" });
  await hall.events([]);
  await about.getByRole("button", { name: "Delete without a mail" }).click();
  await expect(about).toHaveCount(0);
  await expect(view(page).getByRole("button", { name: /^Review, / })).toHaveCount(0);
});

withHall("a yes deletes only the event that was in the question", async ({ page, hall }) => {
  await hall.opens();
  await hall.events([event("e1", "Review", at("14:00"), at("15:00"))]);
  await start(page, `/calendar/day/${DAY}`);
  await view(page).getByRole("button", { name: /^Review, / }).click();
  await dialog(page, "Review").getByRole("button", { name: "Delete", exact: true }).click();
  await expect(dialog(page, "Review").getByRole("button", { name: "Delete it" })).toBeVisible();
  // Somebody else gives it another purpose, and guests.
  const guest = { email: "mira@example.com", name: "Mira", answer: "accepted" };
  await hall.events([
    event("e1", "Survey", at("14:00"), at("15:00"), {
      version: "v2",
      guests: [{ ...guest, own: false, organizer: false }],
    }),
  ]);
  await hall.tell("calendar");
  const about = dialog(page, "Survey");
  await expect(about.getByRole("alert")).toContainText("Somebody has changed this event");
  await expect(about.getByRole("button", { name: /^Delete/ })).toHaveText("Delete");
  await about.getByRole("button", { name: "Delete", exact: true }).click();
  await hall.answer("calendar.delete", { id: "w3", event: "e1" });
  await about.getByRole("button", { name: "Delete without a mail" }).click();
  await expect.poll(async () => (await hall.sent("calendar.delete"))?.version).toBe("v2");
});

withHall("without the right to write, nothing offers a change", async ({ page, hall }) => {
  await hall.opens({ access: "read" });
  await hall.events([event("e1", "Standup", at("09:00"), at("09:15"))], { more: true });
  await start(page, `/calendar/day/${DAY}`);
  await expect(view(page)).toContainText("There is more than fits here.");
  await expect(button(page, "New event")).toHaveCount(0);
  await view(page).getByRole("button", { name: /^Standup, / }).click();
  const about = dialog(page, "Standup");
  await expect(about).toContainText("Allow Aulora to change your calendar first.");
  await expect(about.getByRole("button", { name: "Change" })).toHaveCount(0);
  await about.getByRole("link", { name: "Allow changes" }).click();
  await expect(heading(page)).toHaveText("Connected accounts");
});

withHall("a meeting is planned on the chosen day", async ({ page, hall }) => {
  // Bit 47 is `ScheduleCalls`.
  await hall.opens({ permissions: String(2n ** 47n) });
  await start(page, `/calendar/day/${DAY}`);
  await button(page, "Plan a meeting").click();
  const form = page.getByRole("dialog").filter({ visible: true });
  await expect(form.locator("input[type=date]")).toHaveValue(DAY);
  await expect(form.locator("input[type=time]").first()).toHaveValue("09:00");
});

withHall("without Google the calendar still has the meetings", async ({ page, hall }) => {
  await hall.opens({ access: null, meetings: [meeting("m1", "Map sync", at("11:00"))] });
  await start(page, `/calendar/day/${DAY}`);
  await expect(view(page).getByRole("button", { name: /^Map sync, / })).toBeVisible();
  await expect(view(page)).toContainText("Connect Google Calendar to see your events");
  await expect(button(page, "Ask Google now")).toHaveCount(0);
});

withHall("a calendar with very much in it says what is missing", async ({ page, hall }) => {
  await hall.opens();
  await hall.answer("calendar.list", [{ ...work, limited: true }]);
  await hall.events([event("e1", "Standup", at("09:00"), at("09:15"))], { limited: true });
  await start(page, `/calendar/day/${DAY}`);
  await expect(view(page)).toContainText("Only its events nearest to today are kept");
  // Fewer days wouldn't show more.
  await expect(view(page)).not.toContainText("Look at fewer days");
  await button(page, "Calendars").click();
  await expect(dialog(page, "Calendars")).toContainText(
    "Only the events nearest to today are kept.",
  );
});

withHall("someone answers an invitation, and the others see the note", async ({ page, hall }) => {
  await hall.opens();
  const mira = { email: "mira@example.com", name: "Mira", answer: "accepted", note: "I cook" };
  const eli = { email: "eli@example.com", name: null, answer: "needsAction" };
  const dinner = (own) =>
    event("e1", "Dinner", at("18:00"), at("20:00"), {
      editable: false,
      invited: true,
      guests: [
        { ...mira, own: false, organizer: true },
        { ...eli, ...own, own: true, organizer: false },
      ],
    });
  await hall.events([dinner()]);
  await start(page, `/calendar/day/${DAY}`);
  const entry = view(page).getByRole("button", { name: /^Dinner, / });
  await entry.click();
  const about = dialog(page, "Dinner");
  await expect(about).toContainText("Mira, organizer: Coming. “I cook”");
  await expect(about.getByRole("button", { name: "Change" })).toHaveCount(0);
  await about.getByRole("button", { name: "Maybe" }).click();
  const note = about.getByRole("textbox", { name: "Note for everyone, optional" });
  await note.fill("I bring bread");
  // Whoever closes the page finds it again.
  await page.reload();
  await entry.click();
  await about.getByRole("button", { name: "Maybe" }).click();
  await expect(note).toHaveValue("I bring bread");
  // Another answer keeps the note, and nobody gets a mail before somebody says so.
  await about.getByRole("button", { name: "Yes", exact: true }).click();
  await expect(note).toHaveValue("I bring bread");
  const mail = about.getByRole("checkbox", { name: "Let Google mail the organizer" });
  await expect(mail).not.toBeChecked();
  await hall.answer("calendar.respond", { id: "w1", event: "e1" });
  await hall.answer("calendar.write", { state: "failed", message: "It has moved." });
  await about.getByRole("button", { name: "Send the answer" }).click();
  await expect(about).toHaveCount(0);
  await expect(page.getByText("Your answer to “Dinner” wasn’t sent. It has moved.")).toBeVisible();
  const args = await hall.sent("calendar.respond");
  expect(args).toMatchObject({ answer: "accepted", note: "I bring bread", notify: false });

  // What Google didn't take is still there.
  await entry.click();
  await about.getByRole("button", { name: "Yes", exact: true }).click();
  await expect(note).toHaveValue("I bring bread");
  await hall.answer("calendar.respond", { id: "w2", event: "e1" });
  await hall.answer("calendar.write", { state: "done" });
  await hall.events([dinner({ answer: "accepted", note: "I bring bread" })]);
  await about.getByRole("button", { name: "Send the answer" }).click();
  await entry.click();
  await expect(about).toContainText("eli@example.com (you): Coming. “I bring bread”");
});

withHall("an earlier answer leaves a newer note alone", async ({ page, hall }) => {
  await hall.opens();
  const dinner = (note) =>
    event("e1", "Dinner", at("18:00"), at("20:00"), {
      editable: false,
      invited: true,
      guests: [
        { email: "eli@example.com", name: null, answer: "tentative", note, own: true, organizer: false },
      ],
    });
  await hall.events([dinner(null)]);
  await start(page, `/calendar/day/${DAY}`);
  const entry = view(page).getByRole("button", { name: /^Dinner, / });
  const about = dialog(page, "Dinner");
  const note = about.getByRole("textbox", { name: "Note for everyone, optional" });
  const opens = async () => {
    await entry.click();
    await about.getByRole("button", { name: "Maybe" }).click();
  };
  const closes = async () => {
    await about.getByRole("button", { name: "Close" }).click();
    await expect(about).toHaveCount(0);
  };
  const sends = async (id) => {
    await hall.answer("calendar.respond", { id, event: "e1" });
    await hall.answer("calendar.write", { state: "sending" });
    await about.getByRole("button", { name: "Send the answer" }).click();
    await expect(about).toHaveCount(0);
  };
  await opens();
  await note.fill("I bring bread");
  await sends("w1");
  await opens();
  await expect(note).toHaveValue("I bring bread");
  await note.fill("I bring soup");
  await closes();
  await hall.answer("calendar.write", { state: "done" });
  await hall.events([dinner("I bring bread")]);
  await hall.tell("calendar.write", { id: "w1" });
  // The first answer has arrived, and what was written since is still there.
  await entry.click();
  await expect(about).toContainText("“I bring bread”");
  await about.getByRole("button", { name: "Maybe" }).click();
  await expect(note).toHaveValue("I bring soup");

  // The same if Google doesn't take it. Then the page says what it was.
  await sends("w2");
  await opens();
  await note.fill("I bring nothing");
  await closes();
  await hall.answer("calendar.write", { state: "failed", message: "It has moved." });
  await hall.tell("calendar.write", { id: "w2" });
  const words = "Your answer to “Dinner” wasn’t sent. It had the note “I bring soup”. It has moved.";
  await expect(page.getByText(words)).toBeVisible();
  await opens();
  await expect(note).toHaveValue("I bring nothing");

  // No note is a choice as well, and not the one that was there before.
  await note.fill("");
  await page.reload();
  await opens();
  await expect(note).toHaveValue("");
});

withHall("whoever changes only the end keeps the second of two hours", async ({ page, hall }) => {
  // The clocks in Berlin show half past two twice that night. This is the second time.
  const from = Date.parse("2027-10-31T01:30:00Z");
  await hall.opens();
  await hall.events([event("e1", "Watch", from, from + HOUR)]);
  await start(page, "/calendar/day/2027-10-31");
  await view(page)
    .getByRole("button", { name: /^Watch, / })
    .click();
  await dialog(page, "Watch").getByRole("button", { name: "Change" }).click();
  const form = dialog(page, "Change event");
  await expect(form.getByLabel("Starts at")).toHaveValue("02:30");
  await form.getByLabel("Ends at").fill("04:00");
  await form.getByLabel("Ends at").blur();
  await hall.answer("calendar.update", { id: "w1", event: "e1" });
  await hall.answer("calendar.write", { state: "done" });
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  const { draft } = await hall.sent("calendar.update");
  expect(draft).toMatchObject({ start: time(from), end: time(from + 1.5 * HOUR) });
});

withHall("a change of a series says which times it is for", async ({ page, hall }) => {
  await hall.opens();
  const guests = [{ email: "mira@example.com", name: "Mira", answer: "accepted", own: false }];
  const series = event("e1", "Standup", at("09:00"), at("09:15"), {
    series: "e1",
    reaches: ["one", "later", "all"],
    guests: guests.map((guest) => ({ ...guest, organizer: false })),
  });
  await hall.events([series]);
  await start(page, `/calendar/day/${DAY}`);
  const entry = view(page).getByRole("button", { name: /^Standup, / });
  await entry.click();
  await dialog(page, "Standup").getByRole("button", { name: "Change" }).click();
  const form = dialog(page, "Change event");
  const which = form.getByRole("combobox", { name: "Which times" });
  await expect(which).toHaveValue("Only this one");
  await which.selectOption("This and all later ones");
  await expect(form).toContainText("go back to the series. Google asks the guests again");
  await form.getByRole("textbox", { name: "Title" }).fill("Sit-down");
  await hall.answer("calendar.update", { id: "w1", event: "e1" });
  await hall.answer("calendar.write", { state: "done" });
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  const update = await hall.sent("calendar.update");
  expect(update).toMatchObject({ reach: "later", at: time(at("09:00")), notify: false });

  await entry.click();
  const about = dialog(page, "Standup");
  await about.getByRole("button", { name: "Delete", exact: true }).click();
  await about.getByRole("combobox", { name: "Which times" }).selectOption("All of them");
  await expect(about.getByRole("alert").first()).toHaveText(
    "Delete the whole series from Google Calendar?",
  );
  await hall.answer("calendar.delete", { id: "w2", event: "e1" });
  await about.getByRole("button", { name: "Delete without a mail" }).click();
  await expect(about).toHaveCount(0);
  await expect
    .poll(() => hall.sent("calendar.delete"))
    .toMatchObject({ reach: "all", notify: false });
});

withHall("a draft for one time of a series isn't taken for another", async ({ page, hall }) => {
  await hall.opens();
  const of = (from, to) =>
    event("e1", "Standup", at(from), at(to), { series: "e1", reaches: ["one", "later", "all"] });
  await hall.events([of("09:00", "09:15"), of("13:00", "13:15")]);
  await start(page, `/calendar/day/${DAY}`);
  const entry = (clock) =>
    view(page).getByRole("button", { name: new RegExp(`^Standup, .*${clock} to`) });
  const change = () => dialog(page, "Standup").getByRole("button", { name: "Change" }).click();
  await entry("09:00").click();
  await change();
  const form = dialog(page, "Change event");
  await expect(form).toContainText(/This changes “Standup” · .*09:00 to 09:15\./);
  await form.getByRole("textbox", { name: "Title" }).fill("Sit-down");
  await form.getByRole("button", { name: "Close" }).click();
  await expect(form).toHaveCount(0);

  await entry("13:00").click();
  await change();
  await expect(form.getByRole("alert")).toContainText("This is a draft that you began before.");
  await expect(form).toContainText("09:00 to 09:15.");
  await expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("Sit-down");
});

withHall("a calendar can only say when somebody is busy", async ({ page, hall }) => {
  await hall.opens();
  const boss = { ...work, id: "boss", name: "Boss", role: "freeBusy", primary: false };
  const other = { ...boss, id: "other", name: "Other", selected: false, needsAccess: true };
  await hall.answer("calendar.list", [work, boss, other]);
  const busy = { calendar: "boss", busy: true, editable: false, url: null };
  await hall.events([event("busy-1", null, at("09:00"), at("10:00"), busy)]);
  await start(page, `/calendar/day/${DAY}`);
  await view(page).getByRole("button", { name: /^Boss: busy, / }).click();
  const about = dialog(page, "Boss: busy");
  await expect(about).toContainText("This calendar only shares when somebody is busy.");
  await about.getByRole("button", { name: "Close" }).click();
  await button(page, "Calendars").click();
  const calendars = dialog(page, "Calendars");
  await expect(calendars).toContainText("It only says when somebody is busy.");
  await expect(calendars).toContainText("Connect Google Calendar again to see when others");
});
