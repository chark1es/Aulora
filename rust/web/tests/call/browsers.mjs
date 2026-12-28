// Opens the page in a browser. Playwright drives Chromium and Firefox. Its
// WebKit isn't Safari, so Safari itself is driven through WebDriver.
import { spawn } from "node:child_process";
import { PORT, pause } from "./stage.mjs";

const PAGE = `http://localhost:${PORT}/`;

async function playwright(name, options) {
  const began = Date.now();
  // The last of these lines names what hangs.
  const step = (what) => console.log(`${name}, ${Date.now() - began} ms: ${what}`);
  const { [name]: type } = await import("@playwright/test");
  step("starting it");
  const browser = await type.launch({ ...options, timeout: 30_000 });
  step(`opening the page in version ${browser.version()}`);
  const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
  const noise = [];
  page.on("pageerror", (error) => noise.push(String(error)));
  page.on("console", (line) => {
    if (line.type() === "error") noise.push(line.text());
  });
  await page.goto(PAGE);
  await page.waitForSelector("body[data-loaded]");
  step("clicking");
  await page.click("#begin");
  step("getting the page ready");
  const about = await page.evaluate(() => window.begun);
  return {
    about: { ...about, version: browser.version() },
    noise: () => noise.splice(0),
    run: (method, ...args) =>
      page.evaluate(([method, args]) => window.trial[method](...args), [method, args]),
    click: () => page.click("#begin"),
    close: () => browser.close(),
  };
}

async function safari() {
  const port = 38600;
  const driver = spawn("safaridriver", ["-p", String(port)], { stdio: "inherit" });
  const send = async (method, path, body) => {
    const reply = await fetch(`http://localhost:${port}${path}`, {
      method,
      headers: { "content-type": "application/json" },
      body: body && JSON.stringify(body),
    });
    const { value } = await reply.json();
    if (value?.error) throw new Error(`Safari: ${value.error}: ${value.message}`);
    return value;
  };
  for (let tries = 0; ; tries += 1) {
    try {
      await send("GET", "/status");
      break;
    } catch (error) {
      if (tries > 50) throw error;
      await pause(200);
    }
  }
  const { sessionId, capabilities } = await send("POST", "/session", {
    capabilities: {
      alwaysMatch: {
        browserName: "safari",
        // The page isn't under HTTPS here, and there is no camera to protect.
        "webkit:WebRTC": { DisableInsecureMediaCapture: true, DisableICECandidateFiltering: true },
      },
    },
  });
  const session = `/session/${sessionId}`;
  await send("POST", `${session}/timeouts`, { script: 60_000, pageLoad: 30_000, implicit: 5_000 });
  await send("POST", `${session}/url`, { url: PAGE });
  await send("POST", `${session}/apple/permissions`, { permissions: { getUserMedia: true } }).catch(
    (error) => console.log(String(error)),
  );
  const button = Object.values(
    await send("POST", `${session}/element`, { using: "css selector", value: "body[data-loaded] #begin" }),
  )[0];
  const click = () => send("POST", `${session}/element/${button}/click`, {});
  const execute = async (script, ...args) => {
    const answer = await send("POST", `${session}/execute/async`, {
      script: `const done = arguments[arguments.length - 1];
        Promise.resolve().then(() => { ${script} })
          .then((value) => done({ value: value === undefined ? null : value }),
                (error) => done({ error: String(error) }));`,
      args,
    });
    if (answer.error) throw new Error(answer.error);
    return answer.value;
  };
  await click();
  const about = await execute("return window.begun");
  return {
    about: { ...about, version: capabilities.browserVersion },
    noise: () => [],
    // The arguments of a WebDriver script aren't those of an arrow function.
    run: (method, ...args) => {
      const given = JSON.stringify(args);
      return execute(`return window.trial[${JSON.stringify(method)}](...${given})`);
    },
    click,
    close: async () => {
      await send("DELETE", session).catch(() => {});
      driver.kill();
    },
  };
}

const firefox = () =>
  playwright("firefox", {
    firefoxUserPrefs: {
      "media.navigator.streams.fake": true,
      "media.navigator.permission.disabled": true,
      "media.autoplay.default": 0,
      "media.autoplay.blocking_policy": 0,
    },
  });

const chromium = () =>
  playwright("chromium", {
    channel: "chromium",
    args: [
      "--use-fake-ui-for-media-stream",
      // The second of them measures depth, which Chromium shows and never sends.
      // The first and the last are ordinary cameras.
      "--use-fake-device-for-media-stream=device-count=4",
      "--autoplay-policy=no-user-gesture-required",
    ],
  });

export const open = {
  chromium,
  /**
   * With its own picker, which takes the whole screen, and no other devices. In
   * CI that is the screen of xvfb.
   */
  "chromium-picker": () =>
    playwright("chromium", {
      channel: "chromium",
      headless: false,
      args: [
        "--auto-select-desktop-capture-source=Entire screen",
        "--autoplay-policy=no-user-gesture-required",
      ],
    }),
  firefox,
  /** The same on a computer without any sound output. The workflow sees to that. */
  "firefox-silent": firefox,
  /** These only measure a shared screen. */
  "firefox-share": firefox,
  "chromium-share": chromium,
  safari,
};
