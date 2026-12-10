/** The top-level surfaces the signed-in chat shell can show. */
export type ChatMainView = "chat" | "threads" | "kanban" | "notes" | "scheduled" | "transcripts";

export interface ChatSurfaceState {
  readonly mainView: ChatMainView;
  readonly adminOpen: boolean;
  readonly userSettingsOpen: boolean;
  /** `list` is the channel sidebar; `chat` is the conversation on a phone. */
  readonly mobilePane: "list" | "chat";
  /** Whether the sidebar and the canvas are both on screen (`md` and up). */
  readonly wideShell: boolean;
  /** A phone-width right panel (thread, pins, members) fills the screen over the timeline. */
  readonly panelCoversCanvas?: boolean;
}

/**
 * Whether the conversation timeline is actually on screen.
 *
 * Kept panes stay mounted while another surface is active (see `KeepAlive`),
 * and their effects still run. Read receipts and thread acknowledgements have
 * to check this, or a message in a hidden canvas is marked seen for the reader
 * who is looking at Notes, the Kanban board or an admin sheet.
 */
export function isChatCanvasOnScreen(state: ChatSurfaceState): boolean {
  return (
    state.mainView === "chat" &&
    !state.adminOpen &&
    !state.userSettingsOpen &&
    state.panelCoversCanvas !== true &&
    (state.wideShell || state.mobilePane === "chat")
  );
}

/** The same visibility check for the Threads inbox, which replaces the timeline. */
export function isThreadsInboxOnScreen(state: ChatSurfaceState): boolean {
  return (
    state.mainView === "threads" &&
    !state.adminOpen &&
    !state.userSettingsOpen &&
    (state.wideShell || state.mobilePane === "chat")
  );
}

/** Overlays that own Escape while they are in the document. */
const ESCAPE_OVERLAY_SELECTOR =
  '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';

/** The main composer closes its own reply on Escape and marks the event handled. */
const COMPOSER_SELECTOR = 'textarea[aria-label="Message"]';

/**
 * Whether an open overlay is actually shown. An overlay that stays mounted while
 * hidden (for example `display: none`) must not swallow Escape for the page.
 * Engines without `checkVisibility` (jsdom) count every mounted overlay.
 */
function hasShownOverlay(root: ParentNode): boolean {
  for (const element of root.querySelectorAll(ESCAPE_OVERLAY_SELECTOR)) {
    // A menu left open under a floating panel sits in an inert subtree: the
    // reader can't reach it, so it must not keep Escape from closing the panel.
    if (element.closest("[inert]") !== null) {
      continue;
    }
    if (!(element instanceof HTMLElement) || typeof element.checkVisibility !== "function") {
      return true;
    }
    if (element.checkVisibility()) {
      return true;
    }
  }
  return false;
}

/**
 * Whether an Escape press already belongs to something other than the right
 * panel: a handler that marked it handled, an open modal or menu, or a text
 * field that uses Escape itself (message edit, rename, search inputs). The main
 * composer is the one field that falls through, because it prevents the event
 * whenever it consumes it (reply or suggestions) and otherwise has no use for it.
 */
export function escapeBelongsElsewhere(
  event: { readonly defaultPrevented: boolean; readonly target: EventTarget | null },
  root: ParentNode = document,
): boolean {
  if (event.defaultPrevented || hasShownOverlay(root)) {
    return true;
  }
  const target = event.target;
  if (!(target instanceof HTMLElement) || target.matches(COMPOSER_SELECTOR)) {
    return false;
  }
  return target.isContentEditable || target.matches("input, textarea, select");
}
