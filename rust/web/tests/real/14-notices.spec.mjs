// What someone is told about: levels, sounds and quiet times, notices in the page, and a push
// that arrives while no page is open.
import { chromium } from "@playwright/test";
import { pusher } from "../support.mjs";
import {
  OWNER,
  PASSWORD,
  Person,
  SITE,
  expect,
  heading,
  menu,
  phone,
  row,
  stage,
  test,
  view,
} from "./people.mjs";

const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const cards = (page) => page.getByRole("list", { name: "Notifications" }).getByRole("listitem");
const section = (page, name) => page.getByRole("region", { name });
const dialog = (page) => page.getByRole("dialog");
/** A message that names someone, as the composer sends it. */
const name = (from, channel, to, words) =>
  from.say(channel, `@${OWNER.name} ${words}`, { mentions: { users: [to.user] } });
/**
 * A test has no push service, so the browser's half of a subscription is made up. The server's
 * half, the service worker and the notification are real.
 */
const subscribes = () => {
  const KEY = "test.subscription";
  const made = (endpoint) =>
    Object.create(PushSubscription.prototype, {
      toJSON: { value: () => ({ endpoint, keys: { p256dh: "AA", auth: "AA" } }) },
      unsubscribe: { value: async () => !localStorage.removeItem(KEY) },
    });
  PushManager.prototype.subscribe = async () => {
    const known = localStorage.getItem(KEY);
    const endpoint = known ?? `https://push.example.com/${crypto.randomUUID()}`;
    localStorage.setItem(KEY, endpoint);
    return made(endpoint);
  };
  PushManager.prototype.getSubscription = async () => {
    const known = localStorage.getItem(KEY);
    return known ? made(known) : null;
  };
};
test("a mention shows a notice, and a message that isn't wanted doesn't count", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const [quiet, other] = [await newChannel("levels"), await newChannel("elsewhere")];
  await theo.run("access.join_channel", { channel: quiet });
  const page = await owner.open(`/chat/${quiet}`);
  await expect(heading(page)).toHaveText(/^levels/);
  await menu(page, "Notifications");
  await dialog(page).getByLabel("Notify me about").selectOption({ label: "What is meant for you" });
  await expect(dialog(page).getByText(/Not saved yet/)).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "Close" }).click();

  await rail(page).getByRole("link", { name: "Settings" }).click();
  await expect(heading(page)).toHaveText("Settings");
  await view(page).getByRole("link", { name: "Notifications" }).click();
  await expect(heading(page)).toHaveText("Notifications");
  // The settings name each channel that differs.
  const channels = section(page, "Channels and conversations");
  await expect(channels.getByText("What is meant for you")).toBeVisible();
  await theo.say(quiet, "Nobody has to hear this");
  await name(theo, quiet, owner, "please look at the map");
  await expect(cards(page)).toHaveCount(1);
  await expect(cards(page)).toContainText("Theo Park in #levels");
  await expect(cards(page)).toContainText("please look at the map");
  await expect(page).toHaveTitle("(1) Notifications · Aulora");
  await cards(page).getByRole("button", { name: "Open" }).click();
  await expect(heading(page)).toHaveText(/^levels/);
  await expect(row(page, "please look at the map")).toBeVisible();
  await expect(cards(page)).toHaveCount(0);
  // Once it was read, nothing waits any more.
  await expect(page).toHaveTitle(/^levels/);

  // What is in front of someone needs no notice, and another channel does.
  await name(theo, quiet, owner, "thank you");
  await expect(row(page, "thank you")).toBeVisible();
  await theo.run("access.join_channel", { channel: other });
  await name(theo, other, owner, "and over here");
  await expect(cards(page)).toHaveCount(1);
  await expect(cards(page)).toContainText("and over here");
  await cards(page).getByRole("button", { name: "Dismiss" }).click();
  await expect(cards(page)).toHaveCount(0);
  // Whoever puts a notice away hasn't read the message.
  await expect(page).toHaveTitle(/^\(1\) levels/);
});

test("a notice about a reply leads to that reply", async ({ owner, member, newChannel }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("replies");
  await theo.run("access.join_channel", { channel: id });
  const { id: root } = await owner.say(id, "Where do we meet?");
  const page = await owner.open("/settings/notifications");
  // In a new browser nothing is news that came before the rules were there. This waits for them.
  const sounds = section(page, "Sounds in this browser");
  await expect(sounds.getByRole("button", { name: /Someone leaves$/ })).toBeEnabled();
  const mentions = { users: [owner.user] };
  await theo.say(id, `@${OWNER.name} at the old mill`, { thread: root, mentions });
  const own = cards(page).filter({ hasText: "at the old mill" });
  await own.getByRole("button", { name: "Open" }).click();
  await expect(page).toHaveURL(new RegExp(`/chat/${id}/thread/${root}$`));
  const replies = view(page).getByRole("list", { name: "Replies" });
  // The thread alone would open at its end, with the focus nowhere in it.
  await expect(replies.getByRole("listitem").filter({ hasText: "at the old mill" })).toBeFocused();
});

test("a channel that a thread covers isn't in front of anybody", async ({ owner, member, newChannel }) => {
  test.skip(phone(), "It is about windows between a phone and a desktop.");
  const theo = await member("Theo Park");
  const id = await newChannel("covered");
  await theo.run("access.join_channel", { channel: id });
  const { id: root } = await owner.say(id, "Which way round?");
  const page = await owner.open("/settings/notifications");
  const sounds = section(page, "Sounds in this browser");
  await expect(sounds.getByRole("button", { name: /Someone leaves$/ })).toBeEnabled();
  await rail(page).getByRole("link", { name: /^Chat/ }).click();
  await page.getByRole("navigation", { name: "Channels" }).getByRole("link", { name: /^covered/ }).first().click();
  await row(page, "Which way round?").getByRole("button", { name: /^Actions for/ }).click();
  await dialog(page).getByRole("button", { name: "Open thread", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`/thread/${root}$`));
  const { width, height } = page.viewportSize();
  // Both stand beside each other, so the message is seen where it comes.
  await name(theo, id, owner, "over the ridge");
  await expect(row(page, "over the ridge")).toBeVisible();
  await expect(cards(page)).toHaveCount(0);
  // Now the thread stands there alone.
  await page.setViewportSize({ width: 900, height });
  await expect(row(page, "over the ridge")).toHaveCount(0);
  await name(theo, id, owner, "the bridge is out");
  await expect(cards(page)).toHaveCount(1);
  await expect(cards(page)).toContainText("the bridge is out");
  await cards(page).getByRole("button", { name: "Dismiss" }).click();
  await page.setViewportSize({ width, height });
});

test("a mute holds in every browser of a person", async ({ owner, member, newChannel, browser, contextOptions }) => {
  const theo = await member("Theo Park");
  const id = await newChannel("muted");
  await theo.run("access.join_channel", { channel: id });
  const page = await owner.open(`/chat/${id}`);
  await menu(page, "Notifications");
  await dialog(page).getByLabel("Mute").selectOption({ label: "For an hour" });
  await expect(dialog(page).getByLabel("Mute")).toHaveValue("until");
  await expect(dialog(page).getByText(/Not saved yet/)).toHaveCount(0);

  const second = new Person(await browser.newContext(contextOptions));
  await second.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
  const other = await second.open(`/chat/${id}`);
  await menu(other, "Notifications");
  await expect(dialog(other).getByLabel("Mute")).toHaveValue("until");
  await dialog(other).getByLabel("Mute").selectOption({ label: "Not muted" });
  // The first one hears of it without a reload.
  await expect(dialog(page).getByLabel("Mute")).toHaveValue("no");
  await second.context.close();
});

test("choices for this browser stay, and only what they allow is shown", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("discreet");
  await theo.run("access.join_channel", { channel: id });
  const page = await owner.open("/settings/notifications");
  const device = section(page, "In this browser");
  await device.getByLabel("What they show").selectOption({ label: "Only who and where" });
  await section(page, "Sounds in this browser").getByLabel("Volume").selectOption("25");
  const left = section(page, "Sounds in this browser").getByLabel("Someone leaves", {
    exact: true,
  });
  await expect(left).toBeChecked();
  await left.uncheck();
  await section(page, "Quiet times in this browser").getByLabel("Quiet hours").check();
  await page.reload();
  await expect(left).not.toBeChecked();
  await expect(device.getByLabel("What they show")).toHaveValue("who");
  await expect(section(page, "Sounds in this browser").getByLabel("Volume")).toHaveValue("25");
  const quiet = section(page, "Quiet times in this browser");
  await expect(quiet.getByLabel("From")).toHaveValue("22:00");
  await quiet.getByLabel("Quiet hours").uncheck();

  await name(theo, id, owner, "the code is 7391");
  await expect(cards(page)).toHaveCount(1);
  await expect(cards(page)).toContainText("Mentioned you");
  await expect(cards(page)).not.toContainText("7391");
  await cards(page).getByRole("button", { name: "Dismiss" }).click();
  await quiet.getByRole("button", { name: "Pause for an hour" }).click();
  await expect(quiet.getByText(/^Quiet until /)).toBeVisible();
  await name(theo, id, owner, "are you there?");
  // It counts, and nobody is told.
  await expect(rail(page).getByRole("link", { name: /^Chat, \d+ for you$/ })).toBeVisible();
  await expect(cards(page)).toHaveCount(0);
  await quiet.getByRole("button", { name: "End the pause" }).click();
  await expect(quiet.getByText("Not quiet now.")).toBeVisible();
});

test.describe("before the rules are here", () => {
  // Otherwise the service worker would bring them.
  test.use({ serviceWorkers: "block" });

  test("the settings of this browser can be changed already", async ({ owner }) => {
    let held = 0;
    let release;
    const released = new Promise((resolve) => {
      release = resolve;
    });
    await owner.context.route(/\/assets\/part-notices\./, async (route) => {
      held += 1;
      await released;
      await route.continue();
    });
    const page = await owner.open("/settings/notifications");
    const sounds = section(page, "Sounds in this browser");
    const left = sounds.getByLabel("Someone leaves", { exact: true });
    await expect(left).toBeChecked();
    await left.uncheck();
    await sounds.getByLabel("Volume").selectOption("25");
    await expect(left).not.toBeChecked();
    // What only the rules can do waits for them.
    await expect(sounds.getByRole("button", { name: /Someone leaves$/ })).toBeDisabled();
    await expect(section(page, "When Aulora is closed").getByRole("status")).toHaveText("Looking…");
    await expect.poll(() => held).toBeGreaterThan(0);

    release();
    await expect(sounds.getByRole("button", { name: /Someone leaves$/ })).toBeEnabled();
    // Not before the part is here: the end of a route lets go of what it holds by itself, and
    // then the function above has nothing to continue.
    await owner.context.unrouteAll({ behavior: "wait" });
    // They begin with what was chosen meanwhile.
    await expect(left).not.toBeChecked();
    await expect(sounds.getByLabel("Volume")).toHaveValue("25");
    await page.reload();
    await expect(left).not.toBeChecked();
  });
});

test("turning notifications on says so when the client didn't arrive whole, and works later", async ({
  owner,
  browserName,
}) => {
  test.skip(browserName !== "chromium" || phone(), "Only Chromium lets a test allow notifications.");
  const full = await chromium.launch({ channel: "chromium" });
  try {
    const context = await full.newContext({ ignoreHTTPSErrors: true, baseURL: `${SITE}/` });
    await context.grantPermissions(["notifications"], { origin: SITE });
    await context.addInitScript(subscribes);
    const person = new Person(context);
    await person.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
    // The page itself doesn't need this file. The worker keeps it, so without it it isn't installed.
    const worker = await owner.context.request.get(`${SITE}/sw.js`);
    expect(await worker.text()).toContain('"/licences.html"');
    await stage(owner.context, "lose", { file: "licences.html" });
    const page = await person.open("/settings/notifications");
    const away = section(page, "When Aulora is closed");
    await away.getByRole("button", { name: "Turn on notifications" }).click();
    await expect(away.getByRole("alert")).toContainText("Try again", { timeout: 30_000 });
    await stage(owner.context, "lose");
    await away.getByRole("button", { name: "Turn on notifications" }).click();
    await expect(away.getByText(/^On\. /)).toBeVisible({ timeout: 30_000 });
    const all = await owner.ask("notifications.devices");
    for (const { id: device } of all) await owner.run("notifications.revoke_device", { device });
  } finally {
    await full.close();
  }
});

test("a check for notifications that fails says so, and is made again", async ({
  owner,
  browserName,
}) => {
  test.skip(browserName !== "chromium" || phone(), "Only Chromium lets a test allow notifications.");
  const full = await chromium.launch({ channel: "chromium" });
  try {
    const context = await full.newContext({ ignoreHTTPSErrors: true, baseURL: `${SITE}/` });
    await context.grantPermissions(["notifications"], { origin: SITE });
    await context.addInitScript(subscribes);
    const person = new Person(context);
    await person.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
    const refuse = (route) =>
      route.fulfill({ status: 503, json: { code: "unavailable", message: "Not today." } });
    await context.route("**/v2/query/notifications.push", refuse);
    const page = await person.open("/settings/notifications");
    const away = section(page, "When Aulora is closed");
    const lost = away.getByText(/^Aulora couldn't find out/);
    await expect(lost).toBeVisible();
    await expect(away.getByText("Looking…")).toHaveCount(0);
    await expect(away.getByRole("alert")).toHaveText("Not today.");
    await context.unroute("**/v2/query/notifications.push", refuse);
    await away.getByRole("button", { name: "Try again" }).click();
    await away.getByRole("button", { name: "Turn on notifications" }).click();
    await expect(away.getByText(/^On\. /)).toBeVisible();

    // Without the list of devices nobody knows whether it is still on.
    await context.route("**/v2/query/notifications.devices", refuse);
    await page.reload();
    await expect(lost).toBeVisible();
    await expect(away.getByText(/^On\. /)).toHaveCount(0);
    await context.unroute("**/v2/query/notifications.devices", refuse);
    // The next connection asks again by itself.
    await stage(owner.context, "outage", { on: true });
    await expect(page.getByText(/^Reconnecting/)).toBeVisible();
    await stage(owner.context, "outage", { on: false });
    await expect(away.getByText(/^On\. /)).toBeVisible({ timeout: 30_000 });
    await expect(lost).toHaveCount(0);
    const all = await owner.ask("notifications.devices");
    for (const { id: device } of all) await owner.run("notifications.revoke_device", { device });
  } finally {
    await full.close();
  }
});

test("a push wakes the browser while no page is open, and says nothing of what it is about", async ({
  owner,
  member,
  newChannel,
  browserName,
}) => {
  test.skip(browserName !== "chromium" || phone(), "Only Chromium lets a test deliver a push.");
  const theo = await member("Theo Park");
  const id = await newChannel("woken");
  await theo.run("access.join_channel", { channel: id });
  // The smaller build that the other tests use shows no notifications at all.
  const full = await chromium.launch({ channel: "chromium" });
  try {
    const context = await full.newContext({ ignoreHTTPSErrors: true, baseURL: `${SITE}/` });
    await context.grantPermissions(["notifications"], { origin: SITE });
    await context.addInitScript(subscribes);
    const person = new Person(context);
    await person.post("/v2/auth/sign-in", { email: OWNER.email, password: PASSWORD });
    const page = await person.open("/settings/notifications");
    const away = section(page, "When Aulora is closed");
    // The browser allows it, and the server doesn't take it. Then the page says so.
    const refusal = { code: "invalid", message: "A push address must be a public https address." };
    await context.route("**/v2/push/device", (route) => route.fulfill({ status: 400, json: refusal }));
    await away.getByRole("button", { name: "Turn on notifications" }).click();
    await expect(away.getByRole("alert")).toContainText("the server didn't take it");
    await expect(away.getByRole("alert")).toContainText(refusal.message);
    await context.unroute("**/v2/push/device");
    await away.getByRole("button", { name: "Turn on notifications" }).click();
    await expect(away.getByText(/^On\. /)).toBeVisible();
    await expect(away.getByRole("alert")).toBeEmpty();
    const devices = section(page, "Devices that the server wakes");
    await expect(devices.getByRole("listitem").filter({ hasText: "This one" })).toHaveCount(1);
    // It stays on, and stays one device.
    await page.reload();
    await expect(away.getByText(/^On\. /)).toBeVisible();
    await expect(devices.getByRole("listitem").filter({ hasText: "This one" })).toHaveCount(1);
    const push = await pusher(page, SITE);

    await page.goto(`${SITE}/call/guest`);
    // The server still believes for a moment that the page is open. It has to notice by itself
    // that nobody saw this.
    const said = await name(theo, id, owner, "the private words");
    await expect.poll(async () => (await stage(owner.context, "pushed")).count).toBeGreaterThan(0);
    await push();
    const shown = () =>
      page.evaluate(async () => {
        const registration = await navigator.serviceWorker.getRegistration("/");
        const all = await registration.getNotifications();
        return all.map(({ title, body, data }) => ({ title, body, open: data?.open }));
      });
    const body = "Something new is waiting for you.";
    const open = expect.stringMatching(/^wake=./);
    await expect.poll(shown).toEqual([{ title: "Aulora", body, open }]);
    // What a click on it opens, and where that leads.
    const [notice] = await shown();
    await page.goto(`${SITE}/#${notice.open}`);
    await expect(heading(page)).toHaveText(/^woken/);
    await expect(page).toHaveURL(new RegExp(`/chat/${id}/message/`));
    await expect(row(page, "the private words")).toBeVisible();
    expect(said).toBeTruthy();

    // Taken off the list elsewhere, it doesn't come back by itself.
    const all = await owner.ask("notifications.devices");
    for (const { id: device } of all) await owner.run("notifications.revoke_device", { device });
    await page.goto(`${SITE}/settings/notifications`);
    await expect(away.getByRole("button", { name: "Turn on notifications" })).toBeVisible();
    await expect(devices.getByText("None yet.")).toBeVisible();
  } finally {
    await full.close();
  }
});
