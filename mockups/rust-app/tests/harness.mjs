import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
const here = dirname(fileURLToPath(import.meta.url));
const FILE = resolve(process.argv[2] || join(here, "..", "01g-ember-loam.html"));
const F = pathToFileURL(FILE).href;
// biome-ignore lint/suspicious/noUndeclaredEnvVars: Standalone Node suite selects its Playwright module outside Turbo.
const { chromium } = await import(process.env.PLAYWRIGHT_CORE || "playwright-core");
// biome-ignore lint/suspicious/noUndeclaredEnvVars: Standalone Node suite selects its browser executable outside Turbo.
const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
// biome-ignore lint/suspicious/noUndeclaredEnvVars: Standalone Node suite selects its screenshot directory outside Turbo.
const SHOT_DIR = process.env.SHOT_DIR || "";
// WCAG 2.x contrast ratio of two #rrggbb colours.
const lum = (h) => {
  const [r, g, b] = h.replace("#", "").match(/../g).slice(0, 3).map((x) => parseInt(x, 16) / 255).map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const cr = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return +((x + 0.05) / (y + 0.05)).toFixed(2); };
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
const errs = [];
// Every navigation gets a fresh page, so no pointer position (and no hover it implies) carries over from
// the previous section. A reused page keeps its last mouse position, and on some Chromium builds the next
// document receives a pointermove there, which clears the default state's .hovered stand-in.
let page;
const freshPage = async () => {
  if (page) await page.close();
  page = await ctx.newPage();
  page.on("pageerror", (e) => errs.push(e.message));
};
let pass = 0, fail = 0;
const ok = (name, v, detail) => {
  const good = v === true;
  good ? pass++ : fail++;
  const suffix = good ? "" : ` -> ${JSON.stringify(detail === undefined ? v : detail)}`;
  console.log(`${good ? "PASS" : "FAIL"} ${name}${suffix}`);
};
const ev = (f, a) => page.evaluate(f, a);
const go = async (hash = "", q = "", { keepStorage = false } = {}) => {
  if (!keepStorage) {
    await freshPage();
    await page.goto(F + q + hash);
    await ev(() => localStorage.clear());
  }
  await freshPage();
  await page.goto(F + q + hash);
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(250);
};
const active = () => ev(() => {
  const a = document.activeElement;
  return { tag: a.tagName, id: a.id, cls: a.className && a.className.baseVal === undefined ? a.className : "", text: (a.textContent || "").trim().slice(0, 40), visible: a.offsetParent !== null, body: a === document.body, label: a.getAttribute("aria-label") };
});
const ACCENT = "rgb(255, 155, 104)";
const center = (sel) => ev((s) => { const r = document.querySelector(s).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }, sel);
const curDest = (sel = ".pane:first-of-type") => ev((s) => document.querySelector(`${s} .tab.current`)?.dataset.dest, sel);
const tabCount = (sel) => ev((s) => document.querySelectorAll(`${s} .tab`).length, sel);
const announced = () => ev(() => document.getElementById("announce").textContent);
const paletteOpen = () => ev(() => !document.getElementById("palette-scrim").hidden);
const settle = () => page.waitForTimeout(120);
const shot = async (name) => SHOT_DIR && page.screenshot({ path: join(SHOT_DIR, name) });

/* ===== Fixtures ===================================================================================== */
const LONG = "Before we commit to offline maps on the July field trip, can we confirm the tile pack fits on the guides' oldest phones, works without a signal at the trailhead, and survives a cold restart halfway up the ridge";
const LONG_NAME = "Maximiliana Oyelaran-Vanderbijl de la Cruz Hernández (Field Ops)";
const fx = {
  longLines: () => ev(([long, name]) => {
    document.querySelectorAll(".message .body > p:first-of-type").forEach((p) => { p.textContent = long; });
    document.querySelectorAll(".message h2").forEach((h) => { h.textContent = name; });
  }, [LONG, LONG_NAME]),
  narrow: (px) => ev((w) => { document.querySelector("main").style.setProperty("--side-width", `${w}px`); }, px),
  tallLog: (sel = ".pane:first-of-type .log") => ev((s) => {
    const log = document.querySelector(s);
    for (const where of ["afterbegin", "beforeend"]) {
      const d = document.createElement("div");
      d.className = "fixture-filler";
      d.style.cssText = "flex:none;height:900px";
      log.insertAdjacentElement(where, d);
    }
  }, sel),
  tallPage: () => ev(() => {
    const d = document.createElement("div");
    d.style.cssText = "height:1400px";
    document.querySelector(".page").append(d);
    const top = document.createElement("div");
    top.style.cssText = "height:700px";
    document.querySelector(".page").prepend(top);
  }),
};
// Hover a row, then check its strip against every text rect of that row (not the strip's own).
const stripClear = (rowSel, i) => ev(([s, n]) => {
  const row = document.querySelectorAll(s)[n];
  const strip = row.querySelector(":scope > .actions");
  if (!strip) return "no strip";
  if (getComputedStyle(strip).visibility !== "visible") return "strip hidden";
  const S = strip.getBoundingClientRect();
  const bad = [];
  const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
  for (let t = walker.nextNode(); t; t = walker.nextNode()) {
    if (!t.textContent.trim() || strip.contains(t.parentNode)) continue;
    const el = t.parentElement;
    const r = document.createRange();
    r.selectNodeContents(t);
    // Clip each text rect to the element's own box: an ellipsized name only draws inside it.
    let clip = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    if (cs.overflow === "hidden") clip = { left: clip.left + parseFloat(cs.paddingLeft), right: clip.right - parseFloat(cs.paddingRight), top: clip.top, bottom: clip.bottom };
    for (const q of r.getClientRects()) {
      const x1 = Math.max(q.left, clip.left), x2 = Math.min(q.right, clip.right);
      if (x2 <= x1 || q.width === 0) continue;
      if (x1 < S.right - 0.5 && x2 > S.left + 0.5 && q.top < S.bottom - 0.5 && q.bottom > S.top + 0.5) bad.push(t.textContent.trim().slice(0, 24));
    }
  }
  return bad.length ? bad : true;
}, [rowSel, i]);
async function hoverEachRow(paneSel, label) {
  const n = await ev((s) => [...document.querySelectorAll(`${s} .log .message`)].filter((m) => m.offsetParent).length, paneSel);
  const failures = [];
  for (let i = 0; i < n; i++) {
    const sel = `${paneSel} .log .message`;
    await ev(([s, k]) => document.querySelectorAll(s)[k].scrollIntoView({ block: "center" }), [sel, i]);
    const [x, y] = await ev(([s, k]) => { const r = document.querySelectorAll(s)[k].querySelector(".gutter").getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, [sel, i]);
    await page.mouse.move(x, y);
    await settle();
    const r = await stripClear(sel, i);
    if (r !== true) failures.push([i, r]);
  }
  ok(`B ${label}: every row's strip clears its own text (${n} rows)`, failures.length === 0 && n > 0, failures);
}
const fire = (o) => ev((init) => {
  const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  if (init.keyCode) Object.defineProperty(e, "keyCode", { get: () => init.keyCode });
  document.activeElement.dispatchEvent(e);
}, o);
const targets = async (label) => {
  const small = await ev(() => [...document.querySelectorAll("button, input, [role=checkbox], [role=option], [role=separator][tabindex], .divider, a")]
    .filter((el) => el.offsetParent !== null && getComputedStyle(el).visibility === "visible")
    .map((el) => { const r = el.getBoundingClientRect(); return { el: (el.getAttribute("aria-label") || el.className || el.textContent.trim()).slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) }; })
    .filter((x) => x.w < 24 || x.h < 24));
  ok(`A7 ${label}: every visible target >= 24px`, small.length === 0, small);
};
const typeStats = () => ev(() => {
  const sizes = new Set(), weights = new Set();
  for (const el of document.querySelectorAll("body *")) {
    if (!el.offsetParent && el.tagName !== "BODY") continue;
    if (![...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim())) continue;
    const cs = getComputedStyle(el);
    sizes.add(cs.fontSize);
    weights.add(cs.fontWeight);
  }
  return { sizes: [...sizes].sort(), weights: [...weights].sort() };
});
const allowedSizes = new Set(["12px", "14px", "15px", "18px", "20px", "36px"]), allowedWeights = new Set(["400", "500", "600", "700"]);
const sendOn = (sel) => ev((s) => !document.querySelector(s).closest(".compose").querySelector('[aria-label="Send"]').disabled, sel);
const inputValue = (sel) => ev((s) => document.querySelector(s).value, sel);
const toastText = () => ev(() => { const t = document.getElementById("toast"); return t.hidden ? null : t.textContent.trim(); });
const pressedOf = (id) => ev((i) => document.getElementById(i).getAttribute("aria-pressed"), id);
const clearAnnounce = () => ev(() => (document.getElementById("announce").textContent = ""));
const widthOf = (sel) => ev((s) => document.querySelector(s).getBoundingClientRect().width, sel);
const findState = (sel) => ev((s) => {
  const p = document.querySelector(s), bar = p.querySelector(".findbar");
  return bar && !bar.hidden ? { count: bar.querySelector(".find-count").textContent, hits: p.querySelectorAll(".find-hit").length, cur: [...p.querySelectorAll(".find-hit")].findIndex((h) => h.classList.contains("current")), focus: document.activeElement === bar.querySelector("input") } : null;
}, sel);

export { FILE, browser, page, errs, ok, pass, fail, ev, go, active, ACCENT, center, curDest, tabCount, announced, paletteOpen, settle, shot, LONG, LONG_NAME, fx, stripClear, hoverEachRow, fire, targets, typeStats, allowedSizes, allowedWeights, sendOn, inputValue, toastText, pressedOf, clearAnnounce, widthOf, findState, cr };
