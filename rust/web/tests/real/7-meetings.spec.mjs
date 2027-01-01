// Planned meetings and guest links with the real server. It has no LiveKit here, so
// everything goes as far as the call itself.
import { watch } from "../support.mjs";
import { expect, heading, only, test, view } from "./people.mjs";

const HOUR = 60 * 60 * 1000;
const NO_CALLS = "Calls aren't set up on this server.";
const button = (within, name) => within.getByRole("button", { name, exact: true });
const door = (page) => page.getByRole("list", { name: "At the door" });

test.beforeEach(async ({ owner }) => {
  for (const addon of ["scheduledCalls", "guestCalls"]) {
    await owner.run("access.set_addon", { addon, enabled: true });
  }
});

let count = 0;
/** A meeting in a voice channel that everybody sees, and only some are invited to. */
async function planned(owner, title, more = {}) {
  const kind = { kind: "voice", name: `ridge-${++count}-${Date.now()}`, private: false, members: [] };
  const channel = await owner.run("access.create_channel", kind);
  const startsAt = Date.now() + 3 * HOUR;
  return owner.run("meetings.create", {
    title,
    startsAt,
    durationMinutes: 45,
    channel,
    inviteOnly: true,
    ...more,
  });
}

test("a meeting is planned in the form, and an invited person waits at its door", async ({
  owner,
  member,
}) => {
  const name = only("Ivy Quill");
  const ivy = await member(name);
  const page = await owner.open("/meetings");
  await expect(heading(page)).toHaveText("Meetings");
  await button(view(page), "Plan a meeting").click();
  const dialog = page.getByRole("dialog", { name: "Plan a meeting" });
  await dialog.getByRole("textbox", { name: "Title" }).fill("Trail review");
  const tomorrow = await page.evaluate(() => {
    const day = new Date();
    day.setDate(day.getDate() + 1);
    const two = (number) => String(number).padStart(2, "0");
    return `${day.getFullYear()}-${two(day.getMonth() + 1)}-${two(day.getDate())}`;
  });
  await dialog.getByLabel("Day", { exact: true }).fill(tomorrow);
  await dialog.getByLabel("Start", { exact: true }).fill("14:30");
  await dialog.getByRole("combobox", { name: "Length" }).selectOption("45 min");
  // Nobody is invited to a room of its own yet, and the form says so at its end. The list of people
  // has a place of its own for what goes wrong there.
  await button(dialog, "Plan the meeting").click();
  await expect(dialog.getByRole("alert").last()).toHaveText("Invite at least one person or role.");
  await dialog.getByRole("textbox", { name: "Find by name" }).fill(name);
  await dialog.getByRole("checkbox", { name }).check();
  await button(dialog, "Plan the meeting").click();
  await expect(heading(page)).toHaveText("Trail review");
  await expect(view(page).getByText("Tomorrow, 14:30 (45 min)")).toBeVisible();
  await expect(view(page).getByText("A room of its own")).toBeVisible();

  const theirs = await ivy.open("/meetings");
  await expect(view(theirs).getByRole("heading", { name: "Tomorrow" })).toBeVisible();
  await expect(view(theirs).getByText("14:30 to 15:15")).toBeVisible();
  await view(theirs).getByRole("link", { name: "Trail review" }).click();
  await expect(heading(theirs)).toHaveText("Trail review");
  await expect(button(view(theirs), "Cancel the meeting")).toHaveCount(0);
  await button(view(theirs), "Wait for it to open: Trail review").click();
  await expect(button(view(theirs), "Stop waiting: Trail review")).toBeVisible();

  const waiting = view(page).getByRole("list", { name: "Waiting" });
  await expect(waiting).toContainText(`${name} waits for it to open.`);
  await button(waiting, `Let in ${name}`).click();
  // Their page goes in by itself, and there it ends without LiveKit.
  await expect(theirs.getByRole("status").filter({ hasText: NO_CALLS }).first()).toBeVisible();
  await expect(waiting).toHaveCount(0);
});

test("somebody without an invitation knocks, and a host answers from anywhere", async ({
  owner,
  member,
}) => {
  const kai = await member("Kai Marsh");
  const meeting = await planned(owner, "Map night");
  const theirs = await kai.open(`/meetings/${meeting}`);
  await expect(heading(theirs)).toHaveText("Map night");
  await expect(view(theirs).getByText(/You aren’t invited/)).toBeVisible();
  const page = await owner.open("/people");
  await button(view(theirs), "Ask to join: Map night").click();
  await expect(view(theirs).getByText(/You asked to join/)).toBeVisible();
  await expect(door(page)).toContainText("Kai Marsh asks to join Map night.");
  const rail = page.getByRole("navigation", { name: "Aulora" });
  await expect(rail.getByRole("link", { name: /Meetings.*1 for you/ })).toBeVisible();
  /** What waits, by the rail. Something else can wait for the owner too. */
  const waits = async (name) => {
    const says = await rail.getByRole("link", { name }).getAttribute("aria-label");
    return Number(/(\d+) for you/.exec(says)?.[1] ?? 0);
  };
  const others = async () => (await waits(/^For you/)) - (await waits(/^Meetings/));
  // The part that counts for the first of them comes in its own time.
  await expect.poll(() => waits(/^For you/)).toBeGreaterThan(0);
  const before = await others();
  await button(door(page), "Turn away Kai Marsh").click();
  await expect(door(page)).toHaveCount(0);
  await expect(view(theirs).getByText(/A host turned you away/)).toBeVisible();
  await expect.poll(() => waits(/^Meetings/)).toBe(0);
  await expect.poll(() => waits(/^For you/)).toBe(before);
});

test("whoever plans a meeting can go on with a link for guests", async ({ owner }) => {
  const page = await owner.open("/meetings");
  await button(view(page), "Plan a meeting").click();
  const dialog = page.getByRole("dialog", { name: "Plan a meeting" });
  await dialog.getByRole("textbox", { name: "Title" }).fill("Open day");
  const kind = { kind: "voice", name: `field-${Date.now()}`, private: false, members: [] };
  const channel = await owner.run("access.create_channel", kind);
  await dialog.getByRole("combobox", { name: "Where" }).selectOption(channel);
  await dialog.getByRole("checkbox", { name: "Then make a link for guests" }).check();
  await button(dialog, "Plan the meeting").click();
  await expect(heading(page)).toHaveText("Open day");
  await expect(page.getByRole("dialog", { name: "Guests" })).toBeVisible();
});

test("a meeting has one note, and the button says who can read it", async ({ owner, member }) => {
  const rio = await member("Rio Hale");
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const meeting = await planned(owner, "Bridge plans", { people: [rio.user] });
  const page = await owner.open(`/meetings/${meeting}`);
  await expect(view(page).getByText("Everyone who may see notes can read it")).toBeVisible();
  const theirs = await rio.open(`/meetings/${meeting}`);
  await expect(button(view(theirs), "Make a note")).toBeVisible();
  await button(view(page), "Make a note").click();
  await expect(page).toHaveURL(/\/notes\/./);
  const note = page.url();
  // Rio finds the same one.
  await button(view(theirs), "Open the note").click();
  await expect(theirs).toHaveURL(note);
  await page.goBack();
  await expect(heading(page)).toHaveText("Bridge plans");
  await expect(view(page).getByText("Everyone who may see notes can read it")).toHaveCount(0);
  await button(view(page), "Open the note").click();
  await expect(page).toHaveURL(note);
});

test("a host changes a meeting, closes its door and cancels it", async ({ owner, member }) => {
  const nell = await member("Nell Ortiz");
  const meeting = await planned(owner, "Gear chek", { people: [nell.user] });
  const page = await owner.open(`/meetings/${meeting}`);
  const theirs = await nell.open(`/meetings/${meeting}`);
  await expect(heading(theirs)).toHaveText("Gear chek");
  await button(view(page), "Change").click();
  const dialog = page.getByRole("dialog", { name: "Change the meeting" });
  await expect(dialog.getByText("Invited: Nell Ortiz")).toBeVisible();
  await dialog.getByRole("textbox", { name: "Title" }).fill("Gear check");
  await button(dialog, "Save").click();
  await expect(dialog).toHaveCount(0);
  for (const one of [page, theirs]) await expect(heading(one)).toHaveText("Gear check");

  const closed = view(page).getByRole("checkbox", { name: /^Closed door/ });
  await closed.click();
  await expect(closed).toBeChecked();
  await expect(view(theirs).getByText(/The door is closed/)).toBeVisible();

  await button(view(page), "Cancel the meeting").click();
  const sure = page.getByRole("dialog", { name: "Cancel this meeting?" });
  await button(sure, "Cancel the meeting").click();
  for (const one of [page, theirs]) {
    await expect(view(one).getByText("This meeting was cancelled")).toBeVisible();
  }
  await expect(button(view(page), "Change")).toHaveCount(0);
});

test("two hosts who change a meeting don't undo each other", async ({ owner, member }) => {
  const added = only("Ivy Quill");
  const [nell, , theo] = [
    await member("Nell Ortiz"),
    await member(added),
    await member("Theo Park"),
  ];
  const meeting = await planned(owner, "Gear check", { people: [nell.user, theo.user] });
  const page = await owner.open(`/meetings/${meeting}`);
  await button(view(page), "Change").click();
  const dialog = page.getByRole("dialog", { name: "Change the meeting" });
  await dialog.getByRole("textbox", { name: "Find by name" }).fill(added);
  await dialog.getByRole("checkbox", { name: added }).check();
  await dialog.getByRole("textbox", { name: "Title" }).fill("Gear check, part one");
  // The other one takes Theo off, and writes a title and a description.
  await owner.run("meetings.update", {
    meeting,
    people: [nell.user],
    title: "Boat check",
    description: "At the lake",
  });
  await expect(heading(page)).toHaveText("Boat check");
  await button(dialog, "Save").click();
  await expect(dialog.getByRole("alert").last()).toContainText("The title is “Boat check” now.");
  await expect(dialog.getByRole("textbox", { name: /^Description/ })).toHaveValue("At the lake");
  await button(dialog, "Save").click();
  await expect(dialog).toHaveCount(0);
  await expect(heading(page)).toHaveText("Gear check, part one");
  await button(view(page), "Change").click();
  await expect(dialog.getByText(/^Invited: /)).toContainText(added);
  await expect(dialog.getByText(/^Invited: /)).toContainText("Nell Ortiz");
  await expect(dialog.getByText(/^Invited: /)).not.toContainText("Theo Park");
  await expect(dialog.getByRole("textbox", { name: /^Description/ })).toHaveValue("At the lake");
});

test("two hosts who move a meeting never make a third start of it", async ({ owner }) => {
  const day = 24 * HOUR;
  const noon = new Date();
  noon.setDate(noon.getDate() + 1);
  noon.setHours(12, 0, 0, 0);
  const meeting = await planned(owner, "Rope check", { startsAt: noon.getTime() });
  const page = await owner.open(`/meetings/${meeting}`);
  await button(view(page), "Change").click();
  const dialog = page.getByRole("dialog", { name: "Change the meeting" });
  const start = dialog.getByLabel("Start", { exact: true });
  await expect(start).toHaveValue("12:00");
  await start.fill("13:00");
  // The other one keeps the time, and moves it to the day after.
  await owner.run("meetings.update", { meeting, startsAt: noon.getTime() + day });
  await expect(view(page).getByText("Tomorrow, 12:00 (45 min)")).toHaveCount(0);
  await button(dialog, "Save").click();
  await expect(dialog.getByRole("alert").last()).toContainText("at 12:00 now.");
  await expect(start).toHaveValue("13:00");
  await button(dialog, "Save").click();
  await expect(dialog).toHaveCount(0);
  await expect(view(page).getByText("Tomorrow, 13:00 (45 min)")).toBeVisible();
});

test("whoever changes a meeting sees that everybody is invited, and can take it back", async ({
  owner,
  member,
}) => {
  const nell = await member("Nell Ortiz");
  // As from another client, which offers this role too.
  const meeting = await owner.run("meetings.create", {
    title: "Open planning",
    startsAt: Date.now() + 3 * HOUR,
    people: [nell.user],
    roles: ["everyone"],
  });
  const page = await owner.open(`/meetings/${meeting}`);
  await expect(view(page).getByText(/everyone with the role/)).toBeVisible();
  await button(view(page), "Change").click();
  const dialog = page.getByRole("dialog", { name: "Change the meeting" });
  const all = dialog.getByRole("checkbox", { name: "Everyone in the workspace" });
  await expect(all).toBeChecked();
  await all.uncheck();
  // It can be put back until it is saved.
  await expect(all).toBeVisible();
  await button(dialog, "Save").click();
  await expect(dialog).toHaveCount(0);
  await expect(view(page).getByText(/everyone with the role/)).toHaveCount(0);
  await expect(view(page).getByText("Nell Ortiz").first()).toBeVisible();
  // Nobody invites everybody by mistake here.
  await button(view(page), "Change").click();
  await expect(dialog.getByText("Invited: Nell Ortiz")).toBeVisible();
  await expect(all).toHaveCount(0);
});

test("a guest link is shown once, leads to the meeting, and can be revoked", async ({
  owner,
  browser,
  contextOptions,
  crashes,
}) => {
  const meeting = await planned(owner, "Open house");
  const page = await owner.open(`/meetings/${meeting}`);
  await button(view(page), "Invite a guest").click();
  const dialog = page.getByRole("dialog", { name: "Guests" });
  const life = dialog.getByRole("combobox", { name: "The link works for" });
  await life.selectOption("15 minutes");
  await expect(dialog.getByText("It stops working before the meeting opens.")).toBeVisible();
  await life.selectOption("Until the meeting is over");
  await expect(dialog.getByText("It stops working before the meeting opens.")).toHaveCount(0);
  await dialog.getByRole("spinbutton", { name: "How many guests it lets in" }).fill("2");
  await dialog.getByRole("textbox", { name: /^Name of the link/ }).fill("For the roofers");
  await button(dialog, "Make a link").click();
  const address = await dialog.locator("code").textContent();
  expect(address).toMatch(/^https:\/\/localhost:38443\/call\/guest#agu_[0-9a-f]{64}$/);
  const links = dialog.getByRole("list", { name: "Links" });
  await expect(links).toContainText("For the roofers");
  await expect(links).toContainText("0 of 2 let in, works until");
  // It isn't there to be copied for the next one, when no second link was made.
  // The browser itself would refuse the first of these, and nobody would clear the link then.
  const count = dialog.getByRole("spinbutton", { name: "How many guests it lets in" });
  const wrong = dialog.getByText("Enter a number from 1 to 25.");
  await count.fill("");
  await button(dialog, "Make a link").click();
  await expect(wrong).toBeVisible();
  await expect(dialog.locator("code")).toHaveCount(0);
  await count.fill("1");
  await dialog.getByRole("textbox", { name: /^Name of the link/ }).fill("For Ada");
  await button(dialog, "Make a link").click();
  await expect(dialog.locator("code")).toHaveCount(1);
  await expect(wrong).toHaveCount(0);
  for (const number of ["2.5", "99"]) {
    await count.fill(number);
    await button(dialog, "Make a link").click();
    await expect(wrong).toBeVisible();
    await expect(dialog.locator("code")).toHaveCount(0);
  }

  // Someone who has no account here.
  const context = await browser.newContext(contextOptions);
  watch(context, crashes);
  const ada = await context.newPage();
  await ada.goto(address);
  const title = ada.getByRole("heading", { level: 1 });
  await expect(title).toHaveText("Open house");
  await expect(ada.getByText(/^The call hasn't started yet. It starts/)).toBeVisible();

  await button(dialog, "Close").click();
  await button(view(page), "Invite a guest").click();
  await expect(links).toContainText("For the roofers");
  await expect(dialog.locator("code")).toHaveCount(0);
  await button(links, "Revoke the link: For the roofers").click();
  await expect(links).toContainText("Revoked, 0 of 2 let in");
  await ada.goto("about:blank");
  await ada.goto(address);
  await expect(title).toHaveText("This guest link isn't available");
  await context.close();
});

/** Makes a link for somebody, in the dialog that is open. Returns what there is to copy. */
async function invites(dialog, name) {
  const shown = async () => (await dialog.locator("code").allTextContents())[0];
  const before = await shown();
  await dialog.getByRole("textbox", { name: /^Name of the link/ }).fill(name);
  await button(dialog, "Make a link").click();
  await expect.poll(async () => (await shown()) ?? before).not.toBe(before);
  return shown();
}

test("a link that was just revoked can't be copied any more", async ({ owner }) => {
  const meeting = await planned(owner, "Short notice");
  const page = await owner.open(`/meetings/${meeting}`);
  await button(view(page), "Invite a guest").click();
  const dialog = page.getByRole("dialog", { name: "Guests" });
  const links = dialog.getByRole("list", { name: "Links" });
  const first = await invites(dialog, "For Ada");
  await expect(links).toContainText("For Ada");
  const second = await invites(dialog, "For Ben");
  expect(second).not.toBe(first);
  await expect(links).toContainText("For Ben");
  // The one before is over, and this one isn't.
  await button(links, "Revoke the link: For Ada").click();
  await expect(links.getByRole("listitem").filter({ hasText: "For Ada" })).toContainText("Revoked");
  await expect(dialog.locator("code")).toHaveText(second);
  // The dialog stays open all the time.
  await button(links, "Revoke the link: For Ben").click();
  await expect(links.getByRole("listitem").filter({ hasText: "For Ben" })).toContainText("Revoked");
  await expect(dialog.locator("code")).toHaveCount(0);
  await expect(button(dialog, "Copy the link")).toHaveCount(0);
});

test.describe("with answers that change places", () => {
  // It would ask for the list itself, and no route sees that.
  test.use({ serviceWorkers: "block" });

  test("an older list of links never takes the place of a newer one", async ({ owner }) => {
    const meeting = await planned(owner, "Slow house");
    const page = await owner.open(`/meetings/${meeting}`);
    // The server answers at once, and the test says when each answer arrives.
    const held = [];
    await page.route("**/v2/query/guests.links", async (route) => {
      const response = await route.fetch();
      await new Promise((arrives) => held.push(arrives));
      await route.fulfill({ response });
    });
    const answers = (count) => expect.poll(() => held.length).toBe(count);
    const arrives = async (at) => {
      const done = page.waitForEvent("requestfinished", (one) => one.url().endsWith("guests.links"));
      held[at]();
      await done;
      // Long enough for the page to have drawn it.
      await page.waitForTimeout(300);
    };
    await button(view(page), "Invite a guest").click();
    const dialog = page.getByRole("dialog", { name: "Guests" });
    const links = dialog.getByRole("list", { name: "Links" });
    await answers(1);
    await invites(dialog, "For Ada");
    await answers(2);
    await arrives(1);
    await expect(links).toContainText("For Ada");
    // From before the link was made.
    await arrives(0);
    await expect(links).toContainText("For Ada");

    await invites(dialog, "For Ben");
    await answers(3);
    await button(links, "Revoke the link: For Ada").click();
    await answers(4);
    await arrives(3);
    const ada = links.getByRole("listitem").filter({ hasText: "For Ada" });
    await expect(ada).toContainText("Revoked");
    await expect(links).toContainText("For Ben");
    // From before it was revoked.
    await arrives(2);
    await expect(ada).toContainText("Revoked");
    await expect(button(links, "Revoke the link: For Ada")).toHaveCount(0);
  });
});

test("meetings leave the client when the workspace switches them off", async ({ owner }) => {
  const page = await owner.open("/chat");
  const link = page
    .getByRole("navigation", { name: "Aulora" })
    .getByRole("link", { name: /^Meetings/ });
  await expect(link).toBeVisible();
  await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: false });
  await expect(link).toHaveCount(0);
  await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: true });
  await expect(link).toBeVisible();
  await link.click();
  await expect(heading(page)).toHaveText("Meetings");
});

// Without a transcriber there is none to read. Its rules have tests in client-calls.
test("transcripts have their place, also without planned meetings", async ({ owner }) => {
  await owner.run("access.set_addon", { addon: "transcription", enabled: true });
  await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: false });
  const page = await owner.open("/meetings");
  await expect(view(page).getByRole("heading", { name: "Transcripts" })).toBeVisible();
  await expect(view(page).getByText(/^When somebody starts a transcript/)).toBeVisible();
  await expect(button(view(page), "Plan a meeting")).toHaveCount(0);
  await page.goto("/transcripts/unknown");
  await expect(heading(page)).toHaveText("Transcript");
  await expect(view(page).getByRole("status").first()).not.toHaveText("Loading…");
  await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: true });
  await owner.run("access.set_addon", { addon: "transcription", enabled: false });
});
