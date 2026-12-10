import { contrastRatio, ROLE_COLOR_PASS_RATIO, roleColorCss } from "@aulora/core";
import { palettes } from "@aulora/tokens";
import type { CSSProperties } from "react";

/**
 * Per-theme name colors for a message author. A stored role or member color is
 * used only where it reads on the timeline surface (WCAG AA, 4.5:1); otherwise that
 * theme falls back to the normal text color. Both themes are resolved up front
 * so the `dark:` class variant picks one in CSS, with no runtime theme state.
 */
export interface AuthorNameColors {
  readonly light: string;
  readonly dark: string;
}

function readable(color: string, theme: "light" | "dark"): string {
  const palette = palettes[theme];
  // Timelines render on `.pane` (surface-1) and `.chat-canvas` (chat); the name
  // has to pass on whichever one wins, so it must pass on both.
  const passes = [palette.chat, palette["surface-1"]].every((background) => {
    const ratio = contrastRatio(color, background);
    return ratio !== null && ratio >= ROLE_COLOR_PASS_RATIO;
  });
  return passes ? color : palette.text;
}

export function authorNameColors(stored: string | null | undefined): AuthorNameColors | null {
  const color = roleColorCss(stored);
  return color === null ? null : { light: readable(color, "light"), dark: readable(color, "dark") };
}

/** Utility classes that read the variables from {@link authorNameStyle}. */
export const AUTHOR_NAME_COLOR_CLASS =
  "text-[color:var(--author-light)] dark:text-[color:var(--author-dark)]";

export function authorNameStyle(colors: AuthorNameColors | null): CSSProperties | undefined {
  return colors === null
    ? undefined
    : ({
        "--author-light": colors.light,
        "--author-dark": colors.dark,
      } as CSSProperties);
}
