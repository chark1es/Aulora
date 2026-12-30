// A page that was without its server while this person was busy elsewhere. The server has too much to
// repeat of what it said to them alone, and answers with how that stream is now. Every other stream
// goes on from where it was, so nothing else says what changed.
import { ALL, Hall } from "./hall.mjs";
import { expect, start, test } from "./support.mjs";

// Otherwise the worker makes the requests that these tests answer.
test.use({ serviceWorkers: "block" });

const personal = { member: true, directs: [], more: false, preferences: [] };
const general = {
  id: "general",
  kind: "text",
  category: null,
  name: "general",
  topic: null,
  position: 0,
  private: false,
  archived: false,
  joined: true,
  permissions: ALL,
  people: [],
};
const counted = (unread, read) => ({
  channel: "general",
  read,
  unread,
  mentions: 0,
  massMentions: 0,
  threads: 0,
  lastAt: 1,
  lastSeq: 9,
  lastAuthor: "mira",
  cursor: 0,
});

test("rights and read marks are right again after a long time away", async ({ page, server }) => {
  const hall = new Hall(server);
  await hall.opens({ channels: [general], permissions: "0" });
  await hall.stream("activity:general", counted(3, 0));
  await hall.answer("chat.unread", [counted(3, 0)]);
  await start(page, "/chat");
  const channel = page.locator('a[href="/chat/general"]:visible');
  const create = page.getByRole("button", { name: "New channel", exact: true });
  await expect(channel).toHaveAccessibleName("general, 3 unread messages");
  await expect(create).toHaveCount(0);

  await server("outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // They read it on their phone, and get a role there.
  await hall.answer("chat.unread", [counted(0, 9)]);
  const me = {
    user: "eli",
    owner: false,
    nickname: null,
    roles: [],
    timeoutUntil: null,
    permissions: ALL,
    sections: [],
  };
  await hall.answer("access.channels", { me, channels: [general], more: false });
  await hall.stream("user:eli", personal, "access", {});
  await server("outage", { on: false });
  await expect(create.first()).toBeVisible({ timeout: 30_000 });
  await expect(channel).toHaveAccessibleName("general");
});
