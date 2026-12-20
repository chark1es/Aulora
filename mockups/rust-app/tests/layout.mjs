import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { FILE, page, ok, ev, go, active, center, settle, fx, stripClear, hoverEachRow, targets, typeStats, allowedSizes, allowedWeights, cr } from "./harness.mjs";

/* ===== 8. Shared composer menu ===================================================================== */
await go("#chat-split");
await page.click(".chat2 .compose .add");
ok("8 Theo's + opens the shared menu, focus on its first item", await ev(() => !document.getElementById("compose-menu").hidden && document.activeElement.closest("#compose-menu") !== null && document.querySelector(".chat2 .add").getAttribute("aria-expanded") === "true"));
ok("8 menu anchored to that + (left edges, above its composer)", await ev(() => {
  const m = document.getElementById("compose-menu").getBoundingClientRect(), b = document.querySelector(".chat2 .add").getBoundingClientRect(), c = document.querySelector(".chat2 .compose").getBoundingClientRect();
  return Math.abs(m.left - b.left) <= 1 && Math.abs(c.top - m.bottom - 8) <= 1 && m.right <= 1440;
}));
await page.keyboard.press("End");
await page.keyboard.press("Enter");
ok("8 Record a voice message works from Theo's DM", await ev(() => /Recording a voice message for Theo Park/.test(document.getElementById("announce").textContent) && document.activeElement.id === "composer-theo" && document.getElementById("compose-menu").hidden));
await page.click(".pane:first-of-type .compose .add");
ok("8 the same menu re-anchors to the left composer's +", await ev(() => Math.abs(document.getElementById("compose-menu").getBoundingClientRect().left - document.querySelector(".pane:first-of-type .add").getBoundingClientRect().left) <= 1));
await page.keyboard.press("Escape");
ok("8 Escape returns focus to the + that opened it", await ev(() => document.activeElement === document.querySelector(".pane:first-of-type .add")));

/* ===== 9 / B. Action strip ========================================================================= */
await go();
ok("B grouped row: the strip's bottom edge meets the top of the first line", await ev(() => {
  const row = document.getElementById("offline-maps"), s = row.querySelector(".actions").getBoundingClientRect();
  const r = document.createRange(); r.selectNodeContents(row.querySelector("p"));
  const first = r.getClientRects()[0];
  const lineTop = row.getBoundingClientRect().top + parseFloat(getComputedStyle(row).paddingTop);
  return Math.abs(s.bottom - lineTop) <= 0.5 && s.bottom <= first.top + 0.5 ? true : [s.bottom, lineTop, first.top];
}));
const mira = await center('.message[aria-label^="Mira"] .body p');
await page.mouse.move(mira[0], mira[1]);
ok("9 head row: strip docks flush at the row's top-right", await ev(() => { const row = document.querySelector('.message[aria-label^="Mira"]'), s = row.querySelector(".actions").getBoundingClientRect(), rr = row.getBoundingClientRect(); return getComputedStyle(row.querySelector(".actions")).visibility === "visible" && s.top === rr.top && s.right === rr.right; }));
ok("B head row: the name line reserves the strip's footprint (+8px)", await ev(() => { const row = document.querySelector('.message[aria-label^="Mira"]'), h = row.querySelector("h2"), s = row.querySelector(".actions").getBoundingClientRect(); const end = h.getBoundingClientRect().right - parseFloat(getComputedStyle(h).paddingRight); return Math.abs(s.left - end - 8) <= 0.5 ? true : [s.left, end]; }));
await hoverEachRow(".pane:first-of-type", "default left pane");
ok("B Theo's DM rows all have action strips", await ev(() => [...document.querySelectorAll(".chat2 .log .message")].every((m) => m.querySelector(":scope > .actions [aria-label='React']") && m.querySelector(":scope > .actions [aria-label='More actions']"))));
await go("#chat-split");
await hoverEachRow(".chat2", "#chat-split right pane (Theo's DM)");
await page.focus('.chat2 .message[aria-label^="Theo Park, 10:30"]');
await page.keyboard.press("Tab");
ok("B Theo's DM: Tab from a message reaches its own strip (React), strip visible", await ev(() => { const a = document.activeElement; return a.getAttribute("aria-label") === "React" && a.closest(".message")?.getAttribute("aria-label").startsWith("Theo Park, 10:30") && getComputedStyle(a.closest(".actions")).visibility === "visible"; }));
await page.keyboard.press("Tab");
await page.keyboard.press("Tab");
ok("B …then Reply in thread → More actions", (await active()).label === "More actions");
await go();
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: full-width first lines + long names, left pane");
ok("B fixture: long names truncate before the strip (ellipsis)", await ev(() => [...document.querySelectorAll(".pane:first-of-type .message h2")].every((h) => h.scrollWidth > h.clientWidth && getComputedStyle(h).textOverflow === "ellipsis")));
await go("#chat-split");
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, #chat-split left pane");
await hoverEachRow(".chat2", "fixture: long lines, #chat-split right pane");
await go();
await fx.longLines();
await fx.narrow(900);
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, narrow left pane (476px)");
await go("#doc-left");
await fx.longLines();
await settle();
await hoverEachRow(".pane:first-of-type", "fixture: long lines, chat in the right-hand slot (#doc-left)");
await go();
await fx.longLines();
await fx.tallLog();
await settle();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top - 2; });
await settle();
const om = await ev(() => { const r = document.querySelector("#offline-maps .gutter").getBoundingClientRect(); return [r.left + 4, r.top + r.height / 2]; });
await page.mouse.move(om[0], om[1]);
await settle();
ok("B flip: grouped row at the top of the viewport flips its strip below its last line", await ev(() => {
  const row = document.getElementById("offline-maps"), s = row.querySelector(".actions").getBoundingClientRect(), log = row.closest(".log").getBoundingClientRect();
  const r = document.createRange(); r.selectNodeContents(row.querySelector("p")); const last = [...r.getClientRects()].at(-1);
  return row.classList.contains("strip-below") && s.top >= last.bottom - 0.5 && s.top >= log.top && s.bottom <= log.bottom ? true : [row.className, s.top, last.bottom];
}));
ok("B flip: still clear of the row's text", (await stripClear("#offline-maps", 0)) === true);
await ev(() => { document.querySelector(".pane:first-of-type .log").scrollTop -= 200; });
await settle();
await page.mouse.move(om[0], om[1] + 200);
await settle();
ok("B scrolled back down: lifted again", await ev(() => !document.getElementById("offline-maps").classList.contains("strip-below")));

/* ===== 10. Close slot ============================================================================== */
await go();
const lbW = await ev(() => document.querySelector('[data-dest="launch-board"]').getBoundingClientRect().width);
const lb = await center('[data-dest="launch-board"] .tab-open');
await page.mouse.move(lb[0], lb[1]);
ok("10 hovered tab: × doesn't overlap the title and the tab doesn't reflow", await ev((w) => {
  const t = document.querySelector('[data-dest="launch-board"]'), x = t.querySelector(".close").getBoundingClientRect(), s = t.querySelector(".tab-open span").getBoundingClientRect();
  return getComputedStyle(t.querySelector(".close")).visibility === "visible" && s.right <= x.left && t.getBoundingClientRect().width === w;
}, lbW));
const ft = await center('[data-dest="field-trip"] .tab-open');
await page.mouse.move(ft[0], ft[1]);
ok("10 truncated tab: × sits clear of the ellipsis", await ev(() => { const t = document.querySelector('[data-dest="field-trip"]'); return t.querySelector(".tab-open span").getBoundingClientRect().right <= t.querySelector(".close").getBoundingClientRect().left; }));

/* ===== 11. Stale .hovered, thread recompute ======================================================== */
await go();
ok("11 default state shows the resting-pointer stand-in", await ev(() => document.getElementById("offline-maps").classList.contains("hovered")));
await page.mouse.move(1100, 800);
ok("11 first real pointer event elsewhere clears it", await ev(() => !document.getElementById("offline-maps").classList.contains("hovered") && document.getElementById("threadline").hasAttribute("hidden")));
await go();
await page.keyboard.press("Tab");
ok("11 first real focus event clears it", await ev(() => !document.getElementById("offline-maps").classList.contains("hovered")));
for (const h of ["#switcher", "#palette", "#chat-split", "#account", "#focus-right", "#compose-menu", "#server-list", "#new-tab", "#single-pane", "#doc-left"]) {
  await go(h);
  ok(`11 ${h}: no stale .hovered`, await ev(() => !document.querySelector(".message.hovered")));
}
await go();
await page.focus(".page .anchor");
const before = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
await page.waitForTimeout(150);
ok("11 thread recomputed after the directory collapses", await ev((b) => {
  const d = document.querySelector("#threadline path").getAttribute("d"), t = document.querySelector("#offline-maps .tick").getBoundingClientRect();
  const x = parseFloat(d.slice(1));
  return d !== b && Math.abs(x - (t.left + t.width / 2)) < 0.5 && !document.getElementById("threadline").hasAttribute("hidden");
}, before));

/* ===== 12–13. Cutouts, names, sizes ================================================================ */
await go();
const th = await center(".theo-tab .tab-open");
await page.mouse.move(th[0], th[1]);
ok("12 hovered non-current tab: cutout = surface-1", await ev(() => getComputedStyle(document.querySelector(".theo-tab .status")).borderColor === "rgb(30, 31, 34)"));
const ub = await center(".rail .user");
await page.mouse.move(ub[0], ub[1]);
ok("12 hovered rail avatar: cutout = surface-2", await ev(() => getComputedStyle(document.querySelector(".rail .user .status")).borderColor === "rgb(39, 40, 44)"));
ok("13 search input has an explicit name", (await page.getByRole("textbox", { name: "Search Ridgeline Studio", exact: true }).count()) === 1);
await page.keyboard.press("Control+k");
ok("13 palette combobox name excludes the shortcut hint", (await page.getByRole("combobox", { name: "Jump to a conversation, document or server", exact: true }).count()) === 1);
await page.keyboard.press("Escape");
ok("13 composer input hit height >= 24px", await ev(() => [...document.querySelectorAll(".compose input")].filter((i) => i.offsetParent).every((i) => i.getBoundingClientRect().height >= 24)));
await page.focus("#search");
const cp = await ev(() => { const c = document.querySelector(".pane:first-of-type .compose").getBoundingClientRect(); return [c.right - 6, c.top + 4]; });
await page.mouse.click(cp[0], cp[1]);
ok("13 clicking the composer's empty padding focuses its input", (await active()).id === "composer");
const head = readFileSync(FILE, "utf8").split("-->")[0];
ok("13 --status-border listed in proposed tokens", /Proposed tokens:[\s\S]*status-border/.test(head));

/* ===== 14–15. Counts =============================================================================== */
for (const h of ["", "#chat-split"]) {
  await go(h);
  ok(`14 ${h || "default"}: palette For you sum = For you row = Chat rail`, await ev(() => {
    const sum = [...document.querySelectorAll('[aria-labelledby="g-you"] [role="option"]:not([hidden]) .badge')].reduce((n, b) => n + +b.textContent, 0);
    const row = +document.querySelector("#directory-1 .foryou-count").textContent, rail = +document.getElementById("chat-count").textContent;
    return sum === row && row === rail ? true : [sum, row, rail];
  }));
}
ok("14 review requests live in a GitHub group with the GitHub rail's number", await ev(() =>
  !document.querySelector('[aria-labelledby="g-you"] [data-feature="github"]') &&
  document.querySelector('[aria-labelledby="g-github"] .badge').textContent === document.querySelector('.rail [data-feature="github"] .badge').textContent));
await go();
ok("15 row visible: Theo's tab shows the pip, not the number", await ev(() => { const t = document.querySelector(".theo-tab"); return !t.querySelector(".pip").hidden && t.querySelector(".badge").hidden; }));
await ev(() => document.querySelector(".pane:first-of-type .toggle-list").click());
ok("15 directory collapsed: the tab shows the number", await ev(() => { const t = document.querySelector(".theo-tab"); return t.querySelector(".pip").hidden && !t.querySelector(".badge").hidden && t.querySelector(".badge").textContent === "1" && getComputedStyle(t.querySelector(".badge")).visibility === "visible"; }));

/* ===== 16 / H. Thread line ======================================================================== */
await go();
ok("16 anchor right: tick → bottom padding → content edge → cubic to the anchor's left edge", await ev(() => {
  const d = document.querySelector("#threadline path").getAttribute("d");
  const m = /^M([\d.]+) ([\d.]+)V([\d.]+)Q[\d. ]+H([\d.]+)C[\d. ]+ ([\d.]+) ([\d.]+)$/.exec(d);
  if (!m) return d;
  const row = document.getElementById("offline-maps").getBoundingClientRect(), a = document.querySelector(".page .anchor").getBoundingClientRect();
  const p = document.querySelector("#offline-maps p").getBoundingClientRect();
  const yb = +m[3] + 4;
  return yb > p.bottom && yb < row.bottom && Math.abs(+m[4] - (row.right - 24)) < 0.5 && Math.abs(+m[5] - a.left) < 0.5 && (a.left - +m[4]) >= 41 ? true : [d, a.left];
}));
ok("16 tick stays a ring, stroke thickens to 3px", await ev(() => { const s = getComputedStyle(document.querySelector("#offline-maps .tick")); return s.backgroundColor === "rgba(0, 0, 0, 0)" && s.borderTopWidth === "3px"; }));
ok("16 anchor ring in thread-ink while drawn", await ev(() => /169, 95, 55/.test(getComputedStyle(document.querySelector(".page .anchor")).boxShadow)));
ok("H clip = the two content viewports (message log, page viewport)", await ev(() => {
  const [r1, r2] = [...document.querySelectorAll("#thread-clip rect")].map((r) => ["x", "y", "width", "height"].map((k) => +r.getAttribute(k)));
  const log = document.querySelector(".pane:first-of-type .log").getBoundingClientRect(), ds = document.querySelector(".doc-scroll").getBoundingClientRect();
  const near = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 0.5);
  return near(r1, [log.left, log.top, log.width, log.height]) && near(r2, [ds.left, ds.top, ds.width, ds.height]) && document.querySelector("#threadline path").getAttribute("clip-path") === "url(#thread-clip)" ? true : [r1, r2];
}));
await go("#doc-left");
await page.mouse.move(...(await ev(() => { const r = document.querySelector("#offline-maps p").getBoundingClientRect(); return [r.left + 40, r.top + 8]; })));
await settle();
ok("H #doc-left: document pane on the left, chat on the right", await ev(() => document.querySelector(".drive").getBoundingClientRect().right <= document.querySelector(".pane:first-of-type").getBoundingClientRect().left + 1));
ok("H #doc-left: anchor sits in the page's right margin (nearest the divider)", await ev(() => { const a = document.querySelector(".page .anchor").getBoundingClientRect(), p = document.querySelector(".page p").getBoundingClientRect(); return a.left >= p.right - 0.5; }));
// (the #doc-left connector checks are in section (c): the docked directory now hides the connector)
await go();
await fx.tallLog();
await settle();
await ev(() => { const row = document.getElementById("offline-maps"), log = row.closest(".log"); log.scrollTop += row.getBoundingClientRect().top - log.getBoundingClientRect().top - 200; });
await page.focus(".page .anchor");
await settle();
const d1 = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
ok("H scrolled fixture: drawn while both ends are inside their viewports", await ev(() => !document.getElementById("threadline").hasAttribute("hidden")));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop += 40));
await settle();
ok("H scrolling the conversation recomputes the path (start follows the tick)", await ev((b) => { const d = document.querySelector("#threadline path").getAttribute("d"), t = document.querySelector("#offline-maps .tick").getBoundingClientRect(); return d !== b && Math.abs(parseFloat(d.split(" ")[1]) - t.bottom) < 0.5; }, d1));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop += 400));
await settle();
ok("H tick scrolled out of the message viewport: line hidden, ends unmarked", await ev(() => document.getElementById("threadline").hasAttribute("hidden") && !document.querySelector(".page .anchor").classList.contains("thread-on")));
await ev(() => (document.querySelector(".pane:first-of-type .log").scrollTop -= 400));
await settle();
ok("H scrolled back in: line returns", await ev(() => !document.getElementById("threadline").hasAttribute("hidden")));
await fx.tallPage();
await settle();
await ev(() => { const a = document.querySelector(".page .anchor"), v = document.querySelector(".doc-scroll"); v.scrollTop += a.getBoundingClientRect().top - v.getBoundingClientRect().top - 300; });
await settle();
const d2 = await ev(() => document.querySelector("#threadline path").getAttribute("d"));
await ev(() => (document.querySelector(".doc-scroll").scrollTop += 60));
await settle();
ok("H scrolling the document recomputes the end (anchor's edge)", await ev((b) => { const d = document.querySelector("#threadline path").getAttribute("d"), a = document.querySelector(".page .anchor").getBoundingClientRect(); const end = d.trim().split(" ").slice(-2).map(Number); return d !== b && Math.abs(end[1] - (a.top + a.height / 2)) < 0.5; }, d2));
await ev(() => (document.querySelector(".doc-scroll").scrollTop -= 60));
await page.click(".pane:first-of-type .toggle-list");
await fx.narrow(760);
await settle();
await page.click(".pane:first-of-type .toggle-list");
await page.mouse.move(...(await center(".page .anchor"))); // focus would close the overlay (I-9); hover doesn't
await settle();
ok("H a covered end (directory overlay over the tick) hides the line", await ev(() => !document.getElementById("directory-1").hidden && document.getElementById("directory-1").classList.contains("overlay") && document.getElementById("threadline").hasAttribute("hidden")));
await ev(() => document.querySelector("main").style.removeProperty("--side-width"));
await page.keyboard.press("Escape");
await page.focus(".page .anchor");
await settle();
await ev(() => (document.querySelector(".doc-scroll").scrollTop += 800));
await settle();
ok("H anchor scrolled out of the page viewport: line hidden", await ev(() => document.getElementById("threadline").hasAttribute("hidden")));

/* ===== 17–19 and carried-over 01d checks ========================================================== */
await go();
ok("17 Meetings 'soon' in rail-text with 11:00 under it", await ev(() => { const b = document.querySelector('.rail [data-feature="meetings"]'); return getComputedStyle(b).color === "rgb(196, 196, 204)" && b.textContent.trim().startsWith("11:00"); }));
ok("17 Board glyph is three columns", await ev(() => document.querySelectorAll("#f-board path").length === 3));
ok("17 elsewhere is a ghost monogram chip (NB 2)", await ev(() => { const e = document.querySelector(".elsewhere"); return e.querySelector(".monogram.ghost").textContent === "NB" && e.querySelector(".badge").textContent === "2"; }));
ok("18 directory-2 lists the same rows as directory-1", await ev(() => {
  const rows = (id) => [...document.querySelectorAll(`#${id} .navrow[data-dest]`)].map((r) => r.dataset.dest).join(",");
  return rows("directory-1") === rows("directory-2") ? true : [rows("directory-1"), rows("directory-2")];
}));
ok("19 slip fold is 12×24", await ev(() => { const s = getComputedStyle(document.querySelector(".slip"), "::before"); return s.width === "12px" && s.height === "24px"; }));
await page.mouse.click(1100, 700);
ok("A1 click right pane moves focus set and rail", await ev(() => document.querySelector(".drive").classList.contains("focused") && document.querySelector('.rail [data-feature="drive"]').getAttribute("aria-current") === "page"));
await page.keyboard.press("F6");
ok("A1 F6 back to left", await ev(() => document.querySelector(".pane").classList.contains("focused")));
await page.keyboard.press("Control+Shift+F");
ok("A2 Ctrl+Shift+F focuses search", (await active()).id === "search");
await page.keyboard.press("Control+k");
ok("A2 main inert while palette open", await ev(() => document.querySelector("main").inert && document.querySelector("header").inert));
await page.keyboard.type("zzz");
ok("A2 no match hides every option and shows the empty message", await ev(() => [...document.querySelectorAll("[role=option]")].every((o) => getComputedStyle(o).display === "none") && !document.querySelector(".palette-empty").hidden));
await page.keyboard.press("Tab");
ok("A2 Tab stays in the dialog", (await active()).id === "palette-input");
await page.keyboard.press("Escape");
ok("A6 tooltips role+id+describedby", await ev(() => [...document.querySelectorAll(".tip")].every((t) => t.getAttribute("role") === "tooltip" && t.id && document.querySelector(`[aria-describedby="${t.id}"]`))));
await go("#chat-split");
ok("A10 split: Theo read → Chat 3, For you 3, row not bold, palette Theo gone", await ev(() => document.getElementById("chat-count").textContent === "3" && document.querySelector(".foryou-count").textContent === "3" && !document.getElementById("row-theo").classList.contains("unread") && document.querySelector(".theo-opt").hidden));
await go();
const an = await center(".page .anchor");
await page.mouse.move(an[0], an[1]);
ok("C20 anchor hover draws the thread and highlights the message", await ev(() => !document.getElementById("threadline").hasAttribute("hidden") && document.getElementById("offline-maps").classList.contains("linked-hot")));
const lab = await ev(() => { const r = document.querySelectorAll(".check")[1].getBoundingClientRect(); return [r.x + 200, r.y + r.height / 2]; });
await page.mouse.click(lab[0], lab[1]);
ok("A7 checklist label click toggles", await ev(() => document.querySelectorAll(".check")[1].getAttribute("aria-checked") === "true"));

/* ===== BRIEF numbers =============================================================================== */
for (const h of ["", "#chat-split", "#chat-split-list", "#server-list", "#single-pane", "#doc-left", "#new-tab", "#palette", "#account", "#switcher"]) {
  await go(h);
  await targets(h || "default");
  const t = await typeStats();
  ok(`BRIEF ${h || "default"}: rendered sizes ⊆ the 6 and weights ⊆ 400/500/600/700`, t.sizes.every((s) => allowedSizes.has(s)) && t.weights.every((w) => allowedWeights.has(w)), t);
}
await go();
await page.click(".pane:first-of-type .all-tabs");
await targets("All tabs menu open");
await page.keyboard.press("Escape");
await go("#single-pane");
await page.focus("#composer");
for (let i = 0; i < 4; i++) await page.keyboard.press("Control+w");
await targets("empty pane");
const t = await typeStats();
ok("BRIEF empty pane: sizes and weights in range", t.sizes.every((s) => allowedSizes.has(s)) && t.weights.every((w) => allowedWeights.has(w)), t);
const src = readFileSync(FILE, "utf8");
const css = src.slice(src.indexOf("<style>"), src.indexOf("</style>"));
const rootEnd = css.indexOf("}", css.indexOf(":root {"));
const hexOutsideRoot = (css.slice(0, css.indexOf(":root {")) + css.slice(rootEnd)).match(/#[0-9a-fA-F]{3,8}\b/g) || [];
ok("BRIEF no hex colours in CSS outside :root", hexOutsideRoot.length === 0, hexOutsideRoot);
const script = src.slice(src.indexOf("<script>"), src.indexOf("</script>"));
ok("BRIEF no hex colours in the script", !/#[0-9a-fA-F]{6}\b/.test(script.replace(/#i-|#f-/g, "")));
ok("BRIEF no browser-only effects (backdrop-filter, blend modes, filter, variable axes)", !/backdrop-filter|mix-blend-mode|background-blend-mode|(?<![.\w-])filter\s*:|font-variation-settings|font-weight:\s*\d*[1-9]\d?(?<!00);/.test(css));
const sizesInCss = new Set((css.match(/font-size:\s*([^;]+);/g) || []).map((s) => s.replace(/font-size:\s*|;/g, "")));
ok("BRIEF CSS font-size values are only the six tokens (or inherit)", [...sizesInCss].every((v) => /^var\(--(tiny|ui|copy|head|sub|title)\)$|^inherit$/.test(v)), [...sizesInCss]);
const weightsInCss = new Set((css.match(/font-weight:\s*([^;]+);/g) || []).map((s) => s.replace(/font-weight:\s*|;/g, "")));
ok("BRIEF CSS weights are static", [...weightsInCss].every((v) => /^(400|500|600|700)$/.test(v)), [...weightsInCss]);
ok("BRIEF no style= attributes in the source", !/\sstyle="/.test(src.slice(src.indexOf("<body"))));
const C = { text: "#f7f6f4", muted: "#b0b1bb", chat: "#222326", s1: "#1e1f22", s2: "#27282c", s3: "#34353b", bg: "#17181a", control: "#878791" };
const pairs = [["empty-state text (text-muted on chat)", C.muted, C.chat, 4.5], ["empty-state button (text on surface-3)", C.text, C.s3, 4.5], ["empty-state kbd (text-muted on surface-3)", C.muted, C.s3, 4.5], ["All tabs item (text on surface-2)", C.text, C.s2, 4.5], ["All tabs hover (text on surface-3)", C.text, C.s3, 4.5], ["strip icons (text-muted on surface-3)", C.muted, C.s3, 3], ["scrollbar thumb (control on chat)", C.control, C.chat, 3],
  ["find match (text on surface-3)", C.text, C.s3, 4.5], ["find match on paper (ink on shade)", "#23292d", "#eae7de", 4.5], ["find count (text-muted on surface-1)", C.muted, C.s1, 4.5],
  ["find field placeholder (text-muted on bg)", C.muted, C.bg, 4.5], ["toast (text on surface-3)", C.text, C.s3, 4.5], ["toast border (control on chat)", C.control, C.chat, 3],
  ["current-match underline (text on surface-3)", C.text, C.s3, 3], ["current-match underline on paper (ink on shade)", "#23292d", "#eae7de", 3],
  ["loading line (text-muted on chat)", C.muted, C.chat, 4.5], ["split tooltip kbd (text-muted on surface-3)", C.muted, C.s3, 4.5]];
for (const [n, f, b, min] of pairs) ok(`BRIEF contrast ${n} = ${cr(f, b)} ≥ ${min}`, cr(f, b) >= min);
/* ===== Jump control chevron: the owner-approved 01g amendment of 20 December 2026 ===================== */
const symbolPath = (id) => {
  const open = `<symbol id="${id}" viewBox="0 0 24 24"><path d="`;
  const start = src.indexOf(open);
  return start < 0 ? undefined : src.slice(start + open.length, src.indexOf('"', start + open.length));
};
ok("Jump up i-up is i-down mirrored about the horizontal centre line", symbolPath("i-down") === "M5 9l7 7 7-7" && symbolPath("i-up") === "M5 15l7-7 7 7", [symbolPath("i-down"), symbolPath("i-up")]);
ok("Jump up the static reference draws nothing with i-up", !src.includes('href="#i-up"'));
const gpuiUp = readFileSync(fileURLToPath(new URL("../../../rust/crates/ui-gpui/assets/up.svg", import.meta.url)), "utf8");
ok("Jump up GPUI's up.svg draws i-up with i-down's stroke", gpuiUp.includes(`<path d="${symbolPath("i-up")}" />`) && gpuiUp.includes('stroke-width="1.7"'));
