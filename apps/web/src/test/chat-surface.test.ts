import { afterEach, describe, expect, it } from "vitest";
import {
  type ChatSurfaceState,
  escapeBelongsElsewhere,
  isChatCanvasOnScreen,
  isThreadsInboxOnScreen,
} from "../lib/chat-surface";

function state(overrides: Partial<ChatSurfaceState> = {}): ChatSurfaceState {
  return {
    mainView: "chat",
    adminOpen: false,
    userSettingsOpen: false,
    mobilePane: "chat",
    wideShell: true,
    ...overrides,
  };
}

describe("chat surface visibility", () => {
  it("shows the timeline only while the chat view is the active surface", () => {
    expect(isChatCanvasOnScreen(state())).toBe(true);
    for (const mainView of ["notes", "kanban", "scheduled", "transcripts", "threads"] as const) {
      expect(isChatCanvasOnScreen(state({ mainView }))).toBe(false);
    }
  });

  it("hides the timeline behind an admin sheet or the settings page", () => {
    expect(isChatCanvasOnScreen(state({ adminOpen: true }))).toBe(false);
    expect(isChatCanvasOnScreen(state({ userSettingsOpen: true }))).toBe(false);
  });

  it("ignores an overlay left open inside an inert subtree", () => {
    const root = document.createElement("div");
    root.innerHTML = '<section inert><ul role="listbox"></ul></section>';
    const event = { defaultPrevented: false, target: document.body };
    expect(escapeBelongsElsewhere(event, root)).toBe(false);
    root.innerHTML = '<ul role="listbox"></ul>';
    expect(escapeBelongsElsewhere(event, root)).toBe(true);
  });

  it("hides the timeline behind a full-screen panel on a phone", () => {
    expect(isChatCanvasOnScreen(state({ wideShell: false, panelCoversCanvas: true }))).toBe(false);
    expect(isChatCanvasOnScreen(state({ wideShell: false, panelCoversCanvas: false }))).toBe(true);
  });

  it("hides the timeline behind the sidebar on a phone", () => {
    expect(isChatCanvasOnScreen(state({ wideShell: false, mobilePane: "list" }))).toBe(false);
    expect(isChatCanvasOnScreen(state({ wideShell: false, mobilePane: "chat" }))).toBe(true);
  });

  it("does not require the phone pane when both panes are on screen", () => {
    expect(isChatCanvasOnScreen(state({ wideShell: true, mobilePane: "list" }))).toBe(true);
  });

  it("shows the threads inbox with the same surface rules", () => {
    expect(isThreadsInboxOnScreen(state({ mainView: "threads" }))).toBe(true);
    expect(isThreadsInboxOnScreen(state({ mainView: "chat" }))).toBe(false);
    expect(isThreadsInboxOnScreen(state({ mainView: "threads", adminOpen: true }))).toBe(false);
    expect(
      isThreadsInboxOnScreen(state({ mainView: "threads", wideShell: false, mobilePane: "list" })),
    ).toBe(false);
  });
});

describe("escapeBelongsElsewhere", () => {
  afterEach(() => {
    document.body.replaceChildren();
  });

  const press = (target: EventTarget | null, defaultPrevented = false) => ({
    defaultPrevented,
    target,
  });

  it("yields to a handler that already consumed the event", () => {
    expect(escapeBelongsElsewhere(press(document.body, true))).toBe(true);
    expect(escapeBelongsElsewhere(press(document.body))).toBe(false);
  });

  it("yields to an open dialog, menu or listbox", () => {
    for (const role of ["dialog", "menu", "listbox"]) {
      const node = document.createElement("div");
      node.setAttribute("role", role);
      document.body.append(node);
      expect(escapeBelongsElsewhere(press(document.body))).toBe(true);
      node.remove();
    }
  });

  it("yields to text fields but not the main composer", () => {
    const edit = document.createElement("textarea");
    edit.setAttribute("aria-label", "Edit message");
    const composer = document.createElement("textarea");
    composer.setAttribute("aria-label", "Message");
    const input = document.createElement("input");
    document.body.append(edit, composer, input);
    expect(escapeBelongsElsewhere(press(edit))).toBe(true);
    expect(escapeBelongsElsewhere(press(input))).toBe(true);
    expect(escapeBelongsElsewhere(press(composer))).toBe(false);
  });
});
