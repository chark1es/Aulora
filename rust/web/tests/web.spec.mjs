// The real client, as it would be released. It has no features yet.
import { expect, start, test } from "./support.mjs";

test("starts, asks for a sign-in and names what is missing", async ({ page, server }) => {
  const errors = [];
  page.on("console", (line) => {
    // The client asks this to learn whether anyone is signed in. The answer is
    // 401 or, until the server has a query for it, that it doesn't know it.
    const question = line.location().url.endsWith("/v2/query/session.probe");
    if (line.type() === "error" && !question) errors.push(`${line.text()} ${line.location().url}`);
  });
  page.on("pageerror", (error) => errors.push(`${error}`));
  await start(page);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Sign in to Aulora");
  await server("sign-in");
  await page.reload();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Aulora");
  await page.goto("/chat/c1");
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Not here yet");
  expect(errors).toEqual([]);
});
