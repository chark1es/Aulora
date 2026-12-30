// The server can't say something now, and the connection stays. Whoever waits for it is told why,
// can ask again, and nothing says that it is still coming.
import { randomUUID } from "node:crypto";
import { expect, heading, only, test, view } from "./people.mjs";

// The browser may keep what goes through the service worker from the test.
test.use({ serviceWorkers: "block" });

const RESTS = { code: "unavailable", message: "The server is resting." };

async function note(owner) {
  await owner.run("access.set_addon", { addon: "notes", enabled: true });
  const title = only("Ridge log");
  const id = await owner.run("notes.create", { title, body: "Bring maps" });
  return { id, title };
}
const changes = (page) =>
  view(page).getByRole("list", { name: "Changes of this note" }).getByRole("listitem");

/** What it is, the question behind it, and what makes one and says where it is and what it shows. */
const THINGS = [
  [
    "a note",
    "notes.note",
    async (owner) => {
      const { id, title } = await note(owner);
      return [`/notes/${id}`, (page) => expect(heading(page)).toHaveText(title)];
    },
  ],
  [
    "the history of a note that can't be read itself",
    "notes.note",
    async (owner) => {
      const { id } = await note(owner);
      return [`/notes/${id}/history`, (page) => expect(changes(page)).toHaveCount(1)];
    },
  ],
  [
    "the changes of a note",
    "notes.history",
    async (owner) => {
      const { id } = await note(owner);
      return [`/notes/${id}/history`, (page) => expect(changes(page)).toHaveCount(1)];
    },
  ],
  [
    "a file",
    "files.open",
    async (owner) => {
      const [file, name] = [randomUUID().replaceAll("-", ""), `${only("Plan")}.docx`];
      const once = { save: randomUUID(), epoch: Date.now() };
      const place = { kind: "private" };
      await owner.post("/v2/files/new", { file, once, name, format: "docx", place, people: [] });
      return [`/drive/${file}`, (page) => expect(heading(page)).toHaveText(name)];
    },
  ],
  [
    "a meeting that was cancelled",
    "meetings.get",
    async (owner) => {
      await owner.run("access.set_addon", { addon: "scheduledCalls", enabled: true });
      const [title, name] = [only("Ridge walk"), `over-${randomUUID().slice(0, 8)}`];
      const kind = { kind: "voice", name, private: false, members: [] };
      const channel = await owner.run("access.create_channel", kind);
      const startsAt = Date.now() + 3 * 60 * 60 * 1000;
      const plan = { title, startsAt, durationMinutes: 45, channel, inviteOnly: true };
      const meeting = await owner.run("meetings.create", plan);
      await owner.run("meetings.cancel", { meeting });
      return [`/meetings/${meeting}`, (page) => expect(heading(page)).toHaveText(title)];
    },
  ],
  [
    "the list of one's threads",
    "chat.threads",
    async (owner, newChannel) => {
      const [id, words] = [await newChannel("rests"), only("Which map")];
      const { id: thread } = await owner.say(id, words);
      await owner.say(id, "The one with contour lines", { thread });
      const list = (page) => view(page).getByRole("region", { name: "Your threads" });
      return ["/chat", (page) => expect(list(page)).toContainText(words)];
    },
  ],
  [
    "the list of one's devices",
    "identity.sessions",
    () => {
      const list = (page) => view(page).getByRole("region", { name: "Where you're signed in" });
      return ["/settings", (page) => expect(list(page).getByText("This one")).toBeVisible()];
    },
  ],
];

for (const [what, question, make] of THINGS) {
  test(`${what} can be asked for again`, async ({ owner, newChannel }) => {
    const [path, shows] = await make(owner, newChannel);
    let rests = true;
    await owner.context.route(`**/v2/query/${question}`, (route) =>
      rests ? route.fulfill({ status: 503, json: RESTS }) : route.continue(),
    );
    const page = await owner.open(path);
    await expect(view(page).getByText(RESTS.message).first()).toBeVisible();
    await expect(view(page).getByText("Loading…")).toHaveCount(0);
    rests = false;
    // The page also tries by itself now and then, and can be quicker.
    const again = view(page).getByRole("button", { name: "Try again" }).first();
    await expect(async () => {
      if (await again.isVisible()) await again.click({ timeout: 1_000 });
      await shows(page);
      await expect(view(page).getByText(RESTS.message)).toHaveCount(0, { timeout: 1_000 });
    }).toPass();
  });
}

test("the threads that didn't come are asked for again, and not the first ones", async ({
  owner,
  newChannel,
}) => {
  const [id, words] = [await newChannel("next"), only("Which map")];
  const { id: thread } = await owner.say(id, words);
  await owner.say(id, "The one with contour lines", { thread });
  let rests = true;
  await owner.context.route("**/v2/query/chat.threads", async (route) => {
    const isNext = Boolean(route.request().postDataJSON().before);
    if (isNext && rests) return route.fulfill({ status: 503, json: RESTS });
    const response = await route.fetch({ postData: "{}" });
    const { items } = await response.json();
    const one = items.find(({ root }) => root.id === thread);
    const older = { ...one, root: { ...one.root, id: "older", body: "An older thread" } };
    const next = { mentioned: false, last: { at: 1, id: "older" } };
    await route.fulfill({ json: isNext ? { items: [older], next: null } : { items: [one], next } });
  });
  const page = await owner.open("/chat");
  const list = view(page).getByRole("region", { name: "Your threads" });
  await expect(list).toContainText(words);
  await list.getByRole("button", { name: "Show more" }).click();
  await expect(list.getByText(RESTS.message)).toBeVisible();
  rests = false;
  const again = list.getByRole("button", { name: "Try again" });
  await expect(async () => {
    if (await again.isVisible()) await again.click({ timeout: 1_000 });
    await expect(list).toContainText("An older thread", { timeout: 2_000 });
  }).toPass();
  await expect(list).toContainText(words);
  await expect(list.getByText(RESTS.message)).toHaveCount(0);
});

test("a page that nobody touches asks again by itself", async ({ owner }) => {
  const { id, title } = await note(owner);
  let rests = true;
  await owner.context.route("**/v2/query/notes.note", (route) =>
    rests ? route.fulfill({ status: 503, json: RESTS }) : route.continue(),
  );
  const page = await owner.open(`/notes/${id}`);
  await expect(view(page).getByText(RESTS.message)).toBeVisible();
  rests = false;
  await expect(heading(page)).toHaveText(title, { timeout: 30_000 });
});
