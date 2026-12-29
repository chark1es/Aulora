// A call between two people: the client as it is released, the real server and the real
// LiveKit, with the false devices of the browser. The rest of calls is tried in parts:
// what the client does in demo-calls, and the engine in tests/call.
import { expect, phone, stage, test } from "./people.mjs";

const bar = (page) => page.getByRole("region", { name: "Call", exact: true });
const button = (within, name) => within.getByRole("button", { name, exact: true });
const seat = (page, name) =>
  page.getByRole("list", { name: "In the call" }).getByRole("listitem").filter({ hasText: name });

test.use({
  // Both kinds of false devices need options that only these tests want.
  launchOptions: async ({ browserName }, use) => {
    const options = {
      firefox: {
        firefoxUserPrefs: {
          "media.navigator.streams.fake": true,
          "media.navigator.permission.disabled": true,
          "media.autoplay.default": 0,
          "media.autoplay.blocking_policy": 0,
        },
      },
      chromium: {
        args: [
          "--use-fake-ui-for-media-stream",
          "--use-fake-device-for-media-stream",
          "--autoplay-policy=no-user-gesture-required",
        ],
      },
      // It has no calls, and doesn't start with an option that it doesn't know.
      webkit: {},
    };
    await use(options[browserName]);
  },
});

/** Keeps the connections of a page, to see what arrives, and gives it a screen to share. */
const watching = () => {
  const made = [];
  window.RTCPeerConnection = class extends window.RTCPeerConnection {
    constructor(...options) {
      super(...options);
      made.push(this);
    }
  };
  // The empty page that a tab begins with has no devices, and no screen to share.
  if (!navigator.mediaDevices) return;
  // No driver can choose in a browser's own picker. tests/call tries Chromium's.
  navigator.mediaDevices.getDisplayMedia = async () => {
    const canvas = Object.assign(document.createElement("canvas"), { width: 1280, height: 720 });
    const pen = canvas.getContext("2d");
    let step = 0;
    setInterval(() => {
      step += 1;
      pen.fillStyle = "rgb(40, 60, 230)";
      pen.fillRect(0, 0, 1280, 720);
      pen.fillStyle = "white";
      pen.fillRect((step * 9) % 1280, 300, 60, 60);
    }, 1000 / 15);
    return canvas.captureStream(15);
  };
  window.call = {
    /** Pictures and packets of sound that came so far, over every connection. */
    async got() {
      const got = { video: 0, audio: 0, wide: 0 };
      for (const connection of made) {
        if (connection.connectionState === "closed") continue;
        for (const entry of (await connection.getStats()).values()) {
          if (entry.type !== "inbound-rtp") continue;
          if (entry.kind === "audio") got.audio += entry.packetsReceived ?? 0;
          else {
            got.video += entry.framesDecoded ?? 0;
            got.wide = Math.max(got.wide, entry.frameWidth ?? 0);
          }
        }
      }
      return got;
    },
    /** How many connections there were so far. */
    lines: () => made.length,
    /** What goes out now, over every connection that is open. */
    sends: () =>
      made
        .filter((connection) => connection.connectionState !== "closed")
        .flatMap((connection) => connection.getSenders())
        .filter(({ track }) => track?.readyState === "live")
        .map(({ track }) => track.kind)
        .sort(),
    /** As if the computer had slept. */
    end: () => made.forEach((connection) => connection.close()),
  };
};

/** Sound or pictures go on arriving. */
async function arrives(page, ...kinds) {
  for (const kind of kinds) {
    let before = null;
    await expect
      .poll(
        async () => {
          const now = (await page.evaluate(() => window.call.got()))[kind];
          const more = before !== null && now > before;
          before = now;
          return more;
        },
        { message: `${kind} arrives`, timeout: 30_000 },
      )
      .toBe(true);
  }
}

/** Something of this person is drawn on the page, and not only received. */
const drawn = (page, name) =>
  expect
    .poll(
      () =>
        seat(page, name)
          .locator("video")
          .evaluateAll((all) => all.some((video) => video.videoWidth > 0 && !video.paused)),
      { message: `${name} is seen`, timeout: 30_000 },
    )
    .toBe(true);

test("two people hear and see each other, share a screen, and one comes back", async ({
  owner,
  member,
  browserName,
}) => {
  test.skip(browserName === "webkit", "Playwright's WebKit is built without calls.");
  test.skip(phone(), "It is the same call, and a small computer has enough to do with two.");
  test.setTimeout(300_000);
  await stage(owner.context, "calls", { on: true });
  const theo = await member("Theo Park");
  const kind = { kind: "voice", name: `cabin-${Date.now()}`, private: false, members: [] };
  const channel = await owner.run("access.create_channel", kind);
  const people = [owner, theo];
  for (const person of people) {
    await person.context.addInitScript(watching);
    const page = await person.open(`/chat/${channel}`);
    const strip = page.getByRole("region", { name: "Call of this channel" });
    await button(strip, "Join").click();
    await expect(bar(page)).toBeVisible();
    await expect(bar(page)).not.toContainText("Connecting…", { timeout: 30_000 });
    // To the page of the call, by its name in the bar.
    await bar(page).getByRole("link").first().click();
    await expect(page.getByRole("region", { name: "Stage" })).toBeVisible();
  }
  const [mira, other] = people.map((person) => person.page);
  await expect(seat(mira, "Theo Park")).toBeVisible();
  await expect(seat(other, "Mira Solen")).toBeVisible();
  for (const page of [mira, other]) await arrives(page, "audio");

  for (const page of [mira, other]) {
    await button(bar(page), "Camera").click();
    await expect(button(bar(page), "Camera")).toHaveAttribute("aria-pressed", "true");
  }
  await drawn(mira, "Theo Park");
  await drawn(other, "Mira Solen");
  for (const page of [mira, other]) await arrives(page, "audio", "video");

  // A notice about something else covers none of the buttons.
  const elsewhere = { kind: "text", name: `porch-${Date.now()}`, private: false, members: [] };
  const porch = await owner.run("access.create_channel", elsewhere);
  await theo.run("access.join_channel", { channel: porch });
  const named = { mentions: { users: [owner.user] } };
  await theo.say(porch, "@Mira Solen the kettle is on", named);
  const cards = mira.getByRole("list", { name: "Notifications" }).getByRole("listitem");
  await expect(cards).toHaveCount(1);
  for (const one of await bar(mira).getByRole("button").all()) {
    await one.click({ trial: true, timeout: 5_000 });
  }

  // Theo shares a screen, and Mira gets it as large as it is.
  await button(bar(other), "Share screen").click();
  await expect(button(bar(other), "Share screen")).toHaveAttribute("aria-pressed", "true");
  await expect
    .poll(() => mira.evaluate(async () => (await window.call.got()).wide), { timeout: 30_000 })
    .toBe(1280);
  await button(bar(other), "Share screen").click();
  await expect(button(bar(other), "Share screen")).toHaveAttribute("aria-pressed", "false");

  // Theo, who came last, drops out: every line is gone, and for a while no new one gets
  // through.
  await stage(owner.context, "drop", { on: true });
  await other.evaluate(() => window.call.end());
  await expect(bar(other)).toContainText("Reconnecting…", { timeout: 30_000 });
  await expect(bar(mira)).not.toContainText("Reconnecting…");
  await stage(owner.context, "drop");
  await expect(bar(other)).not.toContainText("Reconnecting…", { timeout: 60_000 });
  await drawn(mira, "Theo Park");
  await drawn(other, "Mira Solen");
  for (const page of [mira, other]) await arrives(page, "audio", "video");
  await expect(seat(mira, "Theo Park")).toHaveCount(1);

  // The call moves to another room. Both leave the old one at once, and go on in the new one
  // with a microphone and a camera that are on. Nobody has to press anything.
  const lines = (page) => page.evaluate(() => window.call.lines());
  const before = [await lines(mira), await lines(other)];
  for (const [at, page] of [mira, other].entries()) {
    await expect
      .poll(
        async () => {
          await stage(owner.context, "move");
          return lines(page);
        },
        { message: "a line to the new room", timeout: 60_000 },
      )
      .toBeGreaterThan(before[at]);
  }
  for (const page of [mira, other]) {
    await expect(bar(page)).not.toContainText("Reconnecting…", { timeout: 60_000 });
    await expect
      .poll(() => page.evaluate(() => window.call.sends()), { timeout: 30_000 })
      .toEqual(["audio", "video"]);
  }
  await drawn(mira, "Theo Park");
  await drawn(other, "Mira Solen");
  for (const page of [mira, other]) await arrives(page, "audio", "video");

  // Whoever leaves is gone for the others too.
  await button(bar(other), "Leave").click();
  await expect(bar(other)).toHaveCount(0);
  await expect(seat(mira, "Theo Park")).toHaveCount(0);
  await button(bar(mira), "Leave").click();
  await expect(bar(mira)).toHaveCount(0);
});
