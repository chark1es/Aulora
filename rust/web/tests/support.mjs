import { expect, test as base } from "@playwright/test";

export { expect };
export const measure = (name, value) =>
  base.info().annotations.push({ type: `measure:${name}`, description: String(value) });
export const phone = () => base.info().project.name.endsWith("-phone");

export const test = base.extend({
  /** Changes the fake server: `await server("sign-in")`. */
  server: async ({ page, baseURL }, use) => {
    const server = async (name, body = {}) => {
      const response = await page.request.post(new URL(`/test/${name}`, baseURL).href, {
        data: body,
      });
      expect(response.ok()).toBe(true);
      const text = await response.text();
      return text === "ok" ? null : JSON.parse(text);
    };
    await server("reset");
    await use(server);
  },
  /** Calls the harness's Rust functions in the page. */
  rust: async ({ page }, use) => {
    await use((name, ...args) =>
      page.evaluate(
        async ({ name, args }) => {
          const link = document.querySelector('link[rel="modulepreload"]');
          const module = await import(link.href);
          const result = await module[name](...args);
          try {
            return JSON.parse(result);
          } catch {
            return result ?? null;
          }
        },
        { name, args },
      ),
    );
  },
});

/** Loads the client and waits until its Wasm runs. */
export async function start(page, path = "/") {
  await page.goto(path);
  await expect(page.locator("#starting")).toHaveCount(0, { timeout: 30_000 });
}
