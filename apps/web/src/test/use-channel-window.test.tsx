import type { MessagePayload } from "@aulora/core";
import { ChatSession } from "@aulora/core";
import { act, render, renderHook } from "@testing-library/react";
import { ConvexReactClient } from "convex/react";
import { describe, expect, it, vi } from "vitest";
import { createMockPort } from "../../../../packages/core/src/chat/testing";
import type { ChatRuntime } from "../lib/chat-runtime";
import {
  type ChannelSessionState,
  MAX_RETAINED_PAGES,
  MESSAGE_PAGE_SIZE,
  useChannelSession,
} from "../lib/use-channel";

/** A channel long enough to walk many pages past the retained-window cap. */
const TOTAL_MESSAGES = 3_000;

function message(index: number): MessagePayload {
  return {
    id: `m${index}`,
    channelId: "c1",
    authorId: "u-ada",
    body: `text ${index}`,
    threadRootId: null,
    attachmentIds: [],
    mentionUserIds: [],
    editedAt: null,
    deletedAt: null,
    pinnedAt: null,
    createdAt: index * 1_000,
  };
}

const ALL_MESSAGES = Array.from({ length: TOTAL_MESSAGES }, (_, index) => message(index));

/**
 * A runtime whose `watchChannelMessages` pages a fixed, oldest-first history the
 * way Convex does: the tail is the newest page, and each `continueCursor` walks
 * one page further back. Emits synchronously so the window can be driven a page
 * at a time from the test.
 */
function pagedRuntime(): ChatRuntime {
  const port = createMockPort();
  const session = ChatSession.create({ port, subscriptions: port });
  return {
    port,
    subscriptions: port,
    session,
    client: new ConvexReactClient("https://example.convex.cloud"),
    watchThread: () => () => {},
    watchChannelMessages: (_channelId, onChange, options = {}) => {
      const end = options.cursor == null ? TOTAL_MESSAGES : Number(options.cursor);
      const start = Math.max(0, end - (options.limit ?? MESSAGE_PAGE_SIZE));
      const isDone = start === 0;
      onChange({
        page: ALL_MESSAGES.slice(start, end),
        isDone,
        continueCursor: isDone ? "" : String(start),
      });
      return () => {};
    },
  };
}

function renderSession(runtime: ChatRuntime): () => ChannelSessionState {
  let latest: ChannelSessionState | undefined;
  function Probe() {
    latest = useChannelSession(runtime, "c1", "me");
    return null;
  }
  render(<Probe />);
  return () => {
    if (latest === undefined) {
      throw new Error("useChannelSession has not rendered yet");
    }
    return latest;
  };
}

describe("useChannelSession retained window", () => {
  it("keeps the mounted window bounded while scrolling up and re-anchors to the tail", () => {
    const state = renderSession(pagedRuntime());
    const mountedCap = (MAX_RETAINED_PAGES + 1) * MESSAGE_PAGE_SIZE;

    // Tail only: the newest page is mounted and older history is available.
    expect(state().messages).toHaveLength(MESSAGE_PAGE_SIZE);
    expect(state().hasOlder).toBe(true);
    expect(state().historySeamId).toBeNull();

    // Scroll all the way to the oldest message, one page at a time. The mounted
    // window must never exceed the cap, no matter how deep the reader goes.
    let pages = 0;
    while (state().hasOlder && pages < 100) {
      act(() => {
        state().loadOlder();
      });
      expect(state().messages.length).toBeLessThanOrEqual(mountedCap);
      pages += 1;
    }

    expect(state().hasOlder).toBe(false);
    expect(state().messages.length).toBeLessThanOrEqual(mountedCap);
    // The window slid with the reader all the way to the oldest message.
    expect(state().messages[0]?.id).toBe("m0");
    // Truncated, so the seam marks the oldest live-tail message.
    expect(state().historySeamId).toBe(`m${TOTAL_MESSAGES - MESSAGE_PAGE_SIZE}`);

    // Settling back at the newest message re-anchors the window to the tail.
    act(() => {
      state().resetHistoryWindow();
    });
    expect(state().messages).toHaveLength(MESSAGE_PAGE_SIZE);
    expect(state().historySeamId).toBeNull();

    // The pages the cap evicted are re-fetched from the tail cursor, newest
    // older page first — not a deep one.
    act(() => {
      state().loadOlder();
    });
    expect(state().messages).toHaveLength(2 * MESSAGE_PAGE_SIZE);
    expect(state().messages[0]?.id).toBe(`m${TOTAL_MESSAGES - 2 * MESSAGE_PAGE_SIZE}`);
  });
});

it("reuses the live previous tail, releases history and drops late results on eviction", async () => {
  vi.useFakeTimers();
  const watches: {
    id: string;
    publish: (rows: MessagePayload[]) => void;
    off: ReturnType<typeof vi.fn>;
  }[] = [];
  const runtime: ChatRuntime = {
    ...pagedRuntime(),
    watchChannelMessages(id, listener) {
      const off = vi.fn();
      watches.push({
        id,
        off,
        publish: (page) => listener({ page, isDone: false, continueCursor: "next" }),
      });
      return off;
    },
  };
  const { result, rerender, unmount } = renderHook(
    (id: string) => useChannelSession(runtime, id, "me"),
    { initialProps: "c1" },
  );
  try {
    await act(async () => watches[0]?.publish(ALL_MESSAGES.slice(-100)));
    act(() => result.current.loadOlder());
    rerender("c2");
    expect(watches[1]?.off).toHaveBeenCalledOnce();
    expect(result.current.messages).toEqual([]);
    expect(result.current.loading).toBe(true);
    await act(async () => watches[2]?.publish([{ ...message(0), id: "b", channelId: "c2" }]));
    const edited = { ...message(2999), body: "updated" };
    act(() => {
      for (let i = 0; i < 50; i++) watches[0]?.publish([...ALL_MESSAGES.slice(-100, -1), edited]);
    });
    expect(result.current.messages.map((row) => row.id)).toEqual(["b"]);
    rerender("c1");
    expect(result.current.loading).toBe(false);
    expect(result.current.messages.at(-1)).toEqual(edited);
    expect(result.current.decrypted.get(edited.id)).toBe("updated");
    expect(watches.map((watch) => watch.id)).toEqual(["c1", "c1", "c2"]);
    rerender("c3");
    expect(watches[2]?.off).toHaveBeenCalledOnce();
    act(() => vi.advanceTimersByTime(60_000));
    expect(watches[0]?.off).toHaveBeenCalledOnce();
    rerender("c1");
    act(() => watches[0]?.publish([message(0)]));
    expect(result.current.messages).toEqual([]);
    expect(result.current.loading).toBe(true);
    await act(async () => watches[4]?.publish([]));
    expect(result.current.loading).toBe(false);
  } finally {
    unmount();
    vi.useRealTimers();
  }
  for (const watch of watches) expect(watch.off).toHaveBeenCalledOnce();
});

it("does not replay revoked history or carry a warm page across runtimes", async () => {
  const watches = new Map<string, (messages: MessagePayload[]) => void>();
  const runtime: ChatRuntime = {
    ...pagedRuntime(),
    watchChannelMessages(id, listener) {
      watches.set(id, (page) => listener({ page, isDone: true, continueCursor: "" }));
      return () => {
        watches.delete(id);
      };
    },
  };
  const { result, rerender, unmount } = renderHook(
    ({ id, owner }) => useChannelSession(owner, id, "me"),
    { initialProps: { id: "c1", owner: runtime } },
  );
  await act(async () => watches.get("c1")?.([message(1)]));
  rerender({ id: "c2", owner: runtime });
  // The subscription adapter delivers an empty page on permission loss.
  act(() => watches.get("c1")?.([]));
  rerender({ id: "c1", owner: runtime });
  expect(result.current.messages).toEqual([]);
  expect(result.current.decrypted.size).toBe(0);
  await act(async () => watches.get("c1")?.([message(2)]));
  expect(result.current.messages).toHaveLength(1);
  rerender({ id: "c1", owner: { ...pagedRuntime(), watchChannelMessages: () => () => {} } });
  expect(watches.size).toBe(0);
  expect(result.current.messages).toEqual([]);
  expect(result.current.loading).toBe(true);
  unmount();
});
