// What every page has to keep, for the client's pages and for the one for guests: names for
// everything that can be used, an outline, room for large text and narrow pages, targets that a
// finger hits, and the keyboard. `root` is a selector of the page's own content.

/** What a screen reader gets. Something to use without a name has nothing behind its role. */
export async function nameless(page) {
  const tree = await page.locator("body").ariaSnapshot();
  return tree
    .split("\n")
    .filter((line) =>
      /^\s*- (button|link|textbox|searchbox|checkbox|radio|combobox|slider|switch|tab|menuitem|img|dialog|region|form)( \[[^\]]*\])*:?\s*$/.test(line),
    );
}

/** The outline of the page, its IDs and its targets. */
export const shape = (page, root) =>
  page.evaluate((root) => {
    const seen = (one) => one.checkVisibility({ visibilityProperty: true }) && !one.closest("[inert]");
    const ids = [...document.querySelectorAll("[id]")].map((one) => one.id);
    const levels = [...document.querySelectorAll(root)]
      .flatMap((own) => [...own.querySelectorAll("h1, h2, h3, h4")])
      .filter((one) => seen(one) && !one.closest("dialog, .document-text, .text"))
      .map((one) => Number(one.localName[1]));
    const small = [...document.querySelectorAll("button, [role=button], a[href], summary")]
      .filter((one) => seen(one) && getComputedStyle(one).display !== "inline")
      .map((one) => [one, one.getBoundingClientRect()])
      // The rule of WCAG 2.2 for the level AA.
      .filter(([one, box]) => box.width > 0 && (box.width < 24 || box.height < 24) && !one.matches(".link, .skip"))
      .map(([one, box]) => `${one.textContent.trim().slice(0, 30)} ${Math.round(box.width)}×${Math.round(box.height)}`);
    return {
      twice: [...new Set(ids.filter((id, at) => ids.indexOf(id) !== at))],
      h1: levels.filter((level) => level === 1).length,
      jumps: levels.filter((level, at) => level > (levels[at - 1] ?? 0) + 1),
      small,
      language: document.documentElement.lang,
      title: document.title,
    };
  }, root);

/** What sticks out to the side, and by how much. */
export const tooWide = (page, root) =>
  page.evaluate((root) => {
    const html = document.documentElement;
    const found = [];
    if (html.scrollWidth > html.clientWidth + 1) found.push(`the page by ${html.scrollWidth - html.clientWidth}`);
    const view = document.querySelector(root);
    if (view && view.scrollWidth > view.clientWidth + 1) {
      // Names whatever reaches furthest, unless it scrolls by itself.
      const edge = view.getBoundingClientRect().right;
      const scrolls = (one) => {
        for (let up = one.parentElement; up && up !== view; up = up.parentElement) {
          if (["auto", "scroll", "hidden", "clip"].includes(getComputedStyle(up).overflowX)) return true;
        }
        return false;
      };
      const out = [...view.querySelectorAll("*")].filter(
        (one) => one.getBoundingClientRect().right > edge + 1 && !scrolls(one),
      );
      const last = out.at(-1);
      found.push(`the view by ${view.scrollWidth - view.clientWidth}: <${last?.localName} class="${last?.className}">`);
    }
    return found;
  }, root);

/** More stops than any page of these tests has. */
const MOST = 600;

/**
 * Goes through the page's own content with the keyboard alone, from its beginning to its end.
 * Says what isn't on screen or has no mark when it is reached, and what is never reached.
 */
export async function walk(page, root, key) {
  await page.evaluate((root) => {
    const about = (one) => {
      const name = one.getAttribute("aria-label") ?? one.labels?.[0]?.textContent ?? one.textContent;
      return `<${one.localName}> ${name.trim().slice(0, 40)}`;
    };
    /** What the keyboard has to reach now. */
    const usable = () =>
      [
        ...document.querySelector(root).querySelectorAll(
          "a[href], button, input, textarea, select, summary, [tabindex], [contenteditable=true]",
        ),
      ].filter(
        (one) =>
          one.tabIndex >= 0 &&
          !one.disabled &&
          !one.closest("[inert]") &&
          one.checkVisibility({ visibilityProperty: true }),
      );
    window.walk = { about, usable, stops: new Set(), last: undefined, first: usable() };
    const begin = document.querySelector(root).closest("main") ?? document.querySelector(root);
    if (begin.tabIndex < 0 && !begin.hasAttribute("tabindex")) begin.tabIndex = -1;
    begin.focus({ preventScroll: true });
  }, root);
  const problems = [];
  let inside = false;
  let same = 0;
  let step = 0;
  for (; step < MOST; step++) {
    await page.keyboard.press(key);
    const stop = await page.evaluate(async (root) => {
      const { about, stops } = window.walk;
      const one = document.activeElement;
      if (!one || one === document.body || one === document.documentElement) return { out: true };
      // A field for a date has several stops of its own.
      if (window.walk.last === one) return { same: true };
      if (stops.has(one)) return { again: true };
      window.walk.last = one;
      stops.add(one);
      const look = () => {
        const box = one.getBoundingClientRect();
        return box.bottom > 0 && box.right > 0 && box.top < innerHeight && box.left < innerWidth;
      };
      // The browser scrolls to it with one of the next frames.
      for (let frame = 0; frame < 3 && !look(); frame++) await new Promise((done) => requestAnimationFrame(done));
      const style = getComputedStyle(one);
      return {
        about: about(one),
        inside: !!one.closest(root),
        onScreen: look(),
        marked: style.outlineStyle !== "none" || style.boxShadow !== "none",
      };
    }, root);
    // Round once, or out of the page into the browser's own controls.
    if (stop.out || stop.again) break;
    if (stop.same) {
      if (++same > 8) break;
      continue;
    }
    same = 0;
    // Behind its end is the rest of the page.
    if (inside && !stop.inside) break;
    inside = stop.inside;
    if (!stop.onScreen) problems.push(`${stop.about} isn't on screen`);
    if (!stop.marked) problems.push(`${stop.about} has no mark`);
  }
  if (step === MOST) problems.push(`it has no end after ${MOST} stops`);
  const missed = await page.evaluate(() => {
    const { about, usable, stops, first } = window.walk;
    const now = new Set(usable());
    // One of a group is a stop, and the arrows lead to the others.
    const group = (one) => one.type === "radio" && one.name;
    const groups = new Set([...stops].map(group).filter(Boolean));
    return first
      .filter((one) => now.has(one) && !stops.has(one) && !groups.has(group(one)))
      .map(about);
  });
  for (const one of missed) problems.push(`${one} is never reached`);
  return problems;
}
