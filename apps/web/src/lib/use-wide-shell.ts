import { useEffect, useState } from "react";

/** Tailwind's `md`, where the channel sidebar and the canvas share the screen. */
export const WIDE_SHELL_QUERY = "(min-width: 768px)";

function matchesQuery(query: string): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia(query).matches
  );
}

/**
 * Whether the viewport is wide enough for the two-pane shell.
 *
 * On a phone the sidebar and the canvas take turns (`mobilePane`), so the canvas
 * can be hidden even with `mainView === "chat"`. Tracking the media query keeps
 * visibility-based side effects (such as read receipts) honest on both sizes.
 */
export function useWideShell(): boolean {
  return useMediaMatch(WIDE_SHELL_QUERY);
}

/** Tailwind's `lg`, where the thread/pins/members panel docks beside the canvas. */
export const DOCKED_PANEL_QUERY = "(min-width: 1024px)";

/** Whether the right panel docks; below this it floats over the canvas with a scrim. */
export function useDockedPanels(): boolean {
  return useMediaMatch(DOCKED_PANEL_QUERY);
}

function useMediaMatch(query: string): boolean {
  const [matches, setMatches] = useState(() => matchesQuery(query));
  useEffect(() => {
    if (typeof window.matchMedia !== "function") {
      return;
    }
    const media = window.matchMedia(query);
    const update = () => {
      setMatches(media.matches);
    };
    update();
    media.addEventListener("change", update);
    return () => {
      media.removeEventListener("change", update);
    };
  }, [query]);
  return matches;
}
