import { contrastRatio, ROLE_COLOR_PASS_RATIO } from "@aulora/core";
import { palettes } from "@aulora/tokens";
import { describe, expect, it } from "vitest";
import { authorNameColors, authorNameStyle } from "./author-color";

describe("authorNameColors", () => {
  it("returns null for missing or invalid colors", () => {
    expect(authorNameColors(undefined)).toBeNull();
    expect(authorNameColors("nope")).toBeNull();
    expect(authorNameStyle(null)).toBeUndefined();
  });

  it("keeps a color that clears 4.5:1 on that theme's canvas", () => {
    expect(authorNameColors("#C2410C")?.light).toBe("#C2410C");
    expect(authorNameColors("#FF9B68")?.dark).toBe("#FF9B68");
  });

  it("falls back to the text color where the color is too faint", () => {
    // Pale teal fails on the white light canvas but reads on dark.
    const teal = authorNameColors("#0E9F8E");
    expect(contrastRatio("#0E9F8E", palettes.light.chat)).toBeLessThan(ROLE_COLOR_PASS_RATIO);
    expect(teal?.light).toBe(palettes.light.text);
    expect(teal?.dark).toBe("#0E9F8E");
    // Dark purple fails on the dark canvas but reads on light.
    const purple = authorNameColors("#7C5CFF");
    expect(purple?.dark).toBe(palettes.dark.text);
  });

  it("must also pass on the surface-1 pane that timelines render on", () => {
    // #767676 just clears 4.5:1 on the light chat color but not on light surface-1.
    expect(contrastRatio("#767676", palettes.light.chat)).toBeGreaterThanOrEqual(
      ROLE_COLOR_PASS_RATIO,
    );
    expect(contrastRatio("#767676", palettes.light["surface-1"])).toBeLessThan(
      ROLE_COLOR_PASS_RATIO,
    );
    expect(authorNameColors("#767676")?.light).toBe(palettes.light.text);
  });

  it("exposes both variants as CSS variables", () => {
    const style = authorNameStyle({ light: "#111111", dark: "#EEEEEE" });
    expect(style).toEqual({ "--author-light": "#111111", "--author-dark": "#EEEEEE" });
  });
});
