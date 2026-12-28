// Whose session it is. Every tab has the same cookie, and no page can read it.
import {
  PASSWORD,
  choose,
  composer,
  expect,
  heading,
  row,
  stage,
  test,
  view,
  write,
} from "./people.mjs";

const title = (page) => page.getByRole("heading", { level: 1 });
const rail = (page) => page.getByRole("navigation", { name: "Aulora" });
const bodies = async (owner, channel) => {
  const question = { channel, from: { type: "newest" } };
  return (await owner.ask("chat.history", question)).messages.map((m) => [m.author, m.body]);
};
async function signOut(page) {
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await view(page).getByRole("button", { name: "Sign out" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Sign out" }).click();
}
async function signIn(page, person) {
  await page.getByRole("textbox", { name: "Email", exact: true }).fill(person.email);
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}
/** Gives the browser another person's session behind the page's back. */
const become = (context, person) =>
  context.post("/v2/auth/sign-in", { email: person.email, password: PASSWORD });

test("signing out without a server sends nothing, and is finished later", async ({
  owner,
  member,
  newChannel,
}) => {
  const theo = await member("Theo Park");
  const id = await newChannel("leaving");
  const page = await theo.open(`/chat/${id}`);
  await expect(composer(page)).toBeVisible();
  await stage(owner.context, "outage", { on: true });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  await write(page, "never sent");
  await composer(page).fill("a private draft");
  await signOut(page);
  await expect(title(page)).toHaveText("Signing out");
  await expect(page.getByText(/The server can't be reached to end your session/)).toBeVisible();
  await stage(owner.context, "asked");
  // Longer than the first few tries of a connection that goes on.
  await page.waitForTimeout(12_000);
  const asked = await stage(owner.context, "asked");
  expect([...new Set(asked)]).toEqual(["/v2/auth/sign-out"]);

  // The page is closed and opened again before the server is back.
  await stage(owner.context, "outage", { on: false });
  await page.goto("/");
  await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
  await expect(theo.ask("identity.me")).rejects.toThrow(/401/);
  expect(await bodies(owner, id)).toEqual([]);

  await signIn(page, theo);
  await expect(heading(page)).toHaveText("Chat");
  await page.goto(`/chat/${id}`);
  await expect(composer(page)).toHaveValue("");
  await expect(view(page).getByRole("list", { name: "Not sent yet" })).toHaveCount(0);
  expect(await bodies(owner, id)).toEqual([]);
});

test("a sign-out that is finished later leaves the next person signed in", async ({
  owner,
  member,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const page = await theo.open("/people");
  await expect(heading(page)).toHaveText("People");
  await stage(owner.context, "outage", { on: true });
  await signOut(page);
  await expect(page.getByText(/The server can't be reached to end your session/)).toBeVisible();
  await page.close();
  await stage(owner.context, "outage", { on: false });
  await become(theo, nora);
  const next = await theo.open("/");
  await expect(heading(next)).toHaveText("Chat", { timeout: 30_000 });
  // Longer than the server takes to answer a sign-out.
  await next.waitForTimeout(4_000);
  expect((await theo.ask("identity.me")).email).toBe(nora.email);
  await rail(next).getByRole("link", { name: "Settings" }).click();
  await expect(view(next).getByText(nora.email)).toBeVisible();
});

test("another account in the same browser sends nothing of the first", async ({
  owner,
  member,
  newChannel,
}) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const id = await newChannel("two-accounts");
  const question = await owner.say(id, "Who is there?");
  const page = await theo.open(`/chat/${id}`);
  await expect(row(page, "Who is there?")).toBeVisible();
  await stage(owner.context, "outage", { on: true, only: "sync" });
  await expect(page.getByText(/^Reconnecting/)).toBeVisible();
  // One waits in the outbox, and the other only in the page.
  await write(page, "Theo waits");
  await choose(page, "Who is there?", "👍");
  await become(theo, nora);
  await stage(owner.context, "outage", { on: false });

  // It says so first, and shows nothing of either account.
  await expect(title(page)).toHaveText("Someone else is signed in now", { timeout: 45_000 });
  await expect(page.getByText(nora.email)).toBeVisible();
  await expect(page.getByText("Who is there?")).toHaveCount(0);
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(heading(page)).toHaveText("Chat");
  await rail(page).getByRole("link", { name: "Settings" }).click();
  await expect(view(page).getByText(nora.email)).toBeVisible();
  await rail(page).getByRole("link", { name: /^Chat/ }).click();
  await page.waitForTimeout(3_000);
  expect(await bodies(owner, id)).toEqual([[owner.user, "Who is there?"]]);
  const [asked] = await owner.ask("chat.messages", { messages: [question.id] });
  expect(asked.reactions).toEqual([]);

  // Theo's message waited for Theo.
  await become(theo, theo);
  await page.goto(`/chat/${id}`);
  await expect(row(page, "Theo waits")).toHaveCount(1);
  expect(await bodies(owner, id)).toEqual([
    [owner.user, "Who is there?"],
    [theo.user, "Theo waits"],
  ]);
});

test("every tab signs out and in together", async ({ member }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const first = await theo.open("/people");
  const second = await theo.open("/people");
  await expect(heading(first)).toHaveText("People");
  await signOut(second);
  for (const page of [first, second]) {
    await expect(title(page)).toHaveText("Sign in to Aulora", { timeout: 30_000 });
    // The second tab couldn't store anything, so nothing can be left of it.
    await expect(page.getByText(/couldn't confirm/)).toHaveCount(0);
  }
  const late = [];
  theo.context.on("response", (one) => one.url().endsWith("/sign-out") && late.push(one.url()));
  await signIn(first, nora);
  for (const page of [first, second]) {
    await expect(heading(page)).toHaveText("Chat", { timeout: 30_000 });
    await rail(page).getByRole("link", { name: "Settings" }).click();
    await expect(view(page).getByText(nora.email)).toBeVisible();
  }
  // The server's answer to a sign-out takes three seconds and deletes the
  // cookie. None may still be on its way when the next person signs in.
  await first.waitForTimeout(4_000);
  expect(late).toEqual([]);
  expect((await theo.ask("identity.me")).email).toBe(nora.email);
});

test("a tab says when another one has changed the account", async ({ member }) => {
  const [theo, nora] = [await member("Theo Park"), await member("Nora Finch")];
  const first = await theo.open("/people");
  await expect(heading(first)).toHaveText("People");
  const second = await theo.open("/people");
  // Without signing out first, as after a visit to a provider.
  await become(theo, nora);
  await second.evaluate(() => localStorage.setItem("aulora.signed-in", "another"));
  await expect(title(first)).toHaveText("Someone else is signed in now", { timeout: 30_000 });
});
