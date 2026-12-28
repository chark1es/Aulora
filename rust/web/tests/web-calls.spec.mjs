// Calls in the released client. The real server has none without LiveKit, so the fake one
// plays the workspace and its calls. Being in one is tried in demo-calls.spec.mjs.
import { Hall } from "./hall.mjs";
import { expect, start, test } from "./support.mjs";

const button = (within, name) => within.getByRole("button", { name, exact: true });

const channel = (id, name, more = {}) => ({
  id,
  kind: "voice",
  category: null,
  name,
  topic: null,
  position: 0,
  private: false,
  archived: false,
  joined: true,
  // Bit 22 is `Administrator`.
  permissions: String(1 << 22),
  people: [],
  ...more,
});
const guest = (user, name, more = {}) => ({
  user,
  generation: 1,
  identity: `${user}#1`,
  guest: name,
  joinedAt: 0,
  media: { muted: false, deafened: false, camera: false, sharing: false },
  silenced: false,
  client: null,
  rights: null,
  ...more,
});
const call = (version, participants) => ({
  id: "c1",
  channel: "porch",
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
  transcript: null,
  putOut: null,
  report: false,
  serverNow: Date.now(),
});

/** The calls that the server has now. */
async function has(hall, ...calls) {
  const all = { available: true, calls };
  await hall.stream("calls", all, "calls", all);
}

test("the list of channels shows who is in the call of each", async ({ page, server }) => {
  const hall = new Hall(server);
  const channels = [channel("porch", "Porch"), channel("shed", "Shed", { position: 1 })];
  await hall.opens({ channels, voiceEnabled: true });
  await has(hall, call(1, [guest("g1", "Ada"), guest("g2", "Ben", { silenced: true })]));
  await start(page, "/chat");
  const list = page.getByRole("navigation", { name: "Channels" });
  const people = list.getByRole("list", { name: "People in its call" });
  await expect(people).toHaveCount(1);
  await expect(people.getByRole("listitem")).toHaveText([
    /Ada \(guest\)/,
    /Ben \(guest\).*Muted/,
  ]);
  await expect(list.getByRole("link", { name: "Porch" })).toBeVisible();
  await has(hall);
  await expect(people).toHaveCount(0);
});

test("an administrator puts somebody out, and silences nobody without that right", async ({
  page,
  server,
}) => {
  const hall = new Hall(server);
  await hall.opens({ channels: [channel("porch", "Porch")], voiceEnabled: true });
  await hall.answer("calls.remove", null);
  await has(hall, call(1, [guest("g1", "Ada"), guest("g2", "Ben")]));
  await start(page, "/call/c1");
  await button(page, "Manage Ada (guest)").click();
  const about = page.getByRole("dialog", { name: "Ada (guest)" });
  await expect(button(about, "Remove from the call…")).toBeVisible();
  await expect(button(about, "Take the microphone away")).toHaveCount(0);
  await button(about, "Remove from the call…").click();
  await button(page.getByRole("dialog", { name: "Remove Ada (guest)?" }), "Remove").click();
  const removed = { call: "c1", user: "g1", removed: true };
  await expect.poll(() => hall.sent("calls.remove")).toEqual([removed]);
  await has(hall, call(2, [guest("g2", "Ben")]));
  await expect(button(page, "Manage Ada (guest)")).toHaveCount(0);
  // A guest has no account that could come back. They knock again.
  await expect(button(page, "Let them in again")).toHaveCount(0);
});
