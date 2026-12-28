// The real client, as it would be released. It has no features yet.
import { expect, start, test } from "./support.mjs";

test("starts, asks for a sign-in and names what is missing", async ({ page, server }) => {
  const errors = [];
  page.on("console", (line) => {
    // The question whether anyone is signed in is answered with 401.
    if (line.type() === "error" && !/401/.test(line.text())) errors.push(line.text());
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
