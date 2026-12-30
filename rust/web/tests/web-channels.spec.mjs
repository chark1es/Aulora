// More channels than the server allows streams for on one connection.
import { ALL, Hall } from "./hall.mjs";
import { expect, start, test } from "./support.mjs";

// Otherwise the worker makes the requests that these tests answer.
test.use({ serviceWorkers: "block" });

const FOLLOWED = 180;

const channel = (id, name) => ({
  id,
  kind: "text",
  category: null,
  name,
  topic: null,
  position: 0,
  private: false,
  archived: false,
  joined: true,
  permissions: ALL,
  people: [],
});
const counted = (id, more) => ({
  channel: id,
  read: 0,
  unread: 0,
  mentions: 0,
  massMentions: 0,
  threads: 0,
  lastAt: null,
  lastSeq: null,
  lastAuthor: null,
  cursor: 0,
  ...more,
});

test("a new channel is heard of at once when all streams are taken", async ({ page, server }) => {
  const hall = new Hall(server);
  const old = Array.from({ length: FOLLOWED }, (_, at) => `old-${100 + at}`);
  await hall.opens({ channels: old.map((id) => channel(id, id)) });
  const counts = old.map((id, at) => counted(id, { read: 1, lastAt: 1 + at, lastSeq: 1 }));
  for (const one of counts) await hall.stream(`activity:${one.channel}`, one);
  await hall.answer("chat.unread", counts);
  await start(page, "/chat");
  const followed = async () => {
    const frames = (await hall.read()).map(({ frame }) => frame);
    return frames.filter((frame) => frame?.stream?.startsWith("activity:"));
  };
  await expect.poll(async () => (await followed()).length).toBe(FOLLOWED);

  // As the server makes an ID: 12 digits of the time, and then any others.
  const porch = `${Date.now().toString(16).padStart(12, "0")}${"0".repeat(20)}`;
  await hall.stream(`activity:${porch}`, counted(porch));
  await hall.answer("chat.unread", [counted(porch)]);
  await hall.stream("workspace", null, "channel", channel(porch, "porch"));
  // The quietest one makes room first, or the server could have none.
  await expect
    .poll(async () => (await followed()).slice(FOLLOWED))
    .toEqual([
      { type: "unsubscribe", stream: `activity:${old[0]}` },
      { type: "subscribe", stream: `activity:${porch}`, cursor: 0 },
    ]);

  // Nothing but its stream says that somebody named them there.
  const named = { unread: 1, mentions: 1, lastAt: Date.now(), lastSeq: 1, cursor: 1 };
  const said = counted(porch, { ...named, lastAuthor: "mira" });
  await hall.stream(`activity:${porch}`, said, "activity", said);
  const link = page.locator(`a[href="/chat/${porch}"]:visible`);
  await expect(link).toHaveAccessibleName("porch, 1 mention, 1 unread message");
});
