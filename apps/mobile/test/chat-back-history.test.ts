import type { MessagePayload, Paginated } from "@aulora/core";
import { ConvexError } from "convex/values";
import { setBadgeCountAsync } from "expo-notifications";
import { beforeEach, expect, it, vi } from "vitest";
import { useChatScreenNavigation } from "../src/components/chat/use-chat-screen-actions";
import type { ChatScreenData } from "../src/components/chat/use-chat-screen-data";
import { useChatScreenUiState } from "../src/components/chat/use-chat-screen-ui-state";
import { createMobileChatRuntime } from "../src/lib/chat-runtime";
import type { ChatSurfaceRuntime } from "../src/lib/chat-surface";
import { useLocalNotifications } from "../src/lib/notifications";
import { useChannelSession } from "../src/lib/use-channel";

// The hook cells let the real chat controllers run without a native renderer.
const hooks = vi.hoisted(() => ({
  cells: [] as unknown[],
  slot: 0,
  changed: false,
  effects: [] as (() => void)[],
}));
vi.mock("../src/lib/push", () => ({ devicePushPlatform: () => "ios" }));
vi.mock("expo-notifications", () => ({
  setBadgeCountAsync: vi.fn(async () => true),
  scheduleNotificationAsync: vi.fn(async () => "notification"),
}));
vi.mock("react-native", () => ({
  AppState: { currentState: "active" },
  Alert: { alert: vi.fn() },
  Keyboard: { dismiss: vi.fn() },
}));
vi.mock("@react-native-async-storage/async-storage", () => ({
  default: {
    getItem: vi.fn(async () => null),
    setItem: vi.fn(async () => undefined),
    removeItem: vi.fn(async () => undefined),
  },
}));
vi.mock("expo-haptics", () => ({
  ImpactFeedbackStyle: { Light: "light" },
  impactAsync: vi.fn(async () => undefined),
  selectionAsync: vi.fn(async () => undefined),
}));
vi.mock("react", () => {
  const memo = (factory: () => unknown, deps: readonly unknown[]) => {
    const slot = hooks.slot++;
    const previous = hooks.cells[slot] as { deps: readonly unknown[]; value: unknown } | undefined;
    if (!previous || deps.some((dep, index) => dep !== previous.deps[index])) {
      hooks.cells[slot] = { deps, value: factory() };
    }
    return (hooks.cells[slot] as { value: unknown }).value;
  };
  return {
    useState: (initial: unknown) => {
      const slot = hooks.slot++;
      if (!(slot in hooks.cells)) hooks.cells[slot] = initial;
      return [
        hooks.cells[slot],
        (next: unknown) => {
          const value = typeof next === "function" ? next(hooks.cells[slot]) : next;
          if (value !== hooks.cells[slot]) hooks.changed = true;
          hooks.cells[slot] = value;
        },
      ];
    },
    useMemo: memo,
    useCallback: (callback: unknown, deps: readonly unknown[]) => memo(() => callback, deps),
    useRef: (current: unknown) => memo(() => ({ current }), []),
    useLayoutEffect: (effect: () => void, deps: readonly unknown[]) =>
      memo(() => {
        hooks.effects.push(effect);
      }, deps),
    useEffect: (effect: () => void, deps: readonly unknown[]) =>
      memo(() => {
        hooks.effects.push(effect);
      }, deps),
  };
});

beforeEach(() => {
  hooks.cells = [];
  hooks.changed = false;
});

function setup(overrides: Partial<ChatSurfaceRuntime> = {}) {
  const opened: string[] = [];
  const availability = { boards: true, notes: true };
  const runtime = {
    session: {
      onDecrypted: () => () => {},
      receiveMessages: async () => {},
    },
    subscriptions: {
      watchReadState: () => () => {},
      watchTyping: () => () => {},
      watchMessages: (id: string, publish: (rows: MessagePayload[]) => void) => {
        opened.push(id);
        publish([
          { id, channelId: id, authorId: "other", mentionUserIds: [] } as unknown as MessagePayload,
        ]);
        return () => {};
      },
    },
    ...overrides,
  } as unknown as ChatSurfaceRuntime;
  const render = (nextAvailability?: { boards: boolean; notes: boolean }) => {
    if (nextAvailability !== undefined) {
      availability.boards = nextAvailability.boards;
      availability.notes = nextAvailability.notes;
    }
    let ui: ReturnType<typeof useChatScreenUiState>;
    let conversation: ReturnType<typeof useChannelSession>;
    let navigation: ReturnType<typeof useChatScreenNavigation>;
    do {
      hooks.changed = false;
      hooks.slot = 0;
      hooks.effects = [];
      // biome-ignore lint/correctness/useHookAtTopLevel: this loop simulates native renders with stable hook cells.
      ui = useChatScreenUiState(availability);
      // biome-ignore lint/correctness/useHookAtTopLevel: this loop simulates native renders with stable hook cells.
      navigation = useChatScreenNavigation({
        ...ui,
        runtime,
      } as unknown as ChatScreenData);
      // biome-ignore lint/correctness/useHookAtTopLevel: run the reader with the navigation state.
      conversation = useChannelSession(runtime, ui.activeChannelId, "me");
      for (const effect of hooks.effects) effect();
    } while (hooks.changed);
    return { ui, navigation, conversation };
  };
  return { render, opened };
}

it("restores A after A -> hub -> B -> Back -> Back and reopens A's session", () => {
  const { render, opened } = setup();
  let { ui, navigation } = render();

  ui.setActiveChannelId("A");
  ({ ui, navigation } = render());
  expect({ channel: ui.activeChannelId, pane: ui.pane }).toEqual({ channel: "A", pane: 1 });

  // Leave A for the hub, open B from it.
  ui.setPane(0);
  ({ ui } = render());
  expect(ui.pane).toBe(0);
  ui.setActiveChannelId("B");
  ui.setPane(1);
  ({ ui, navigation } = render());
  expect({ channel: ui.activeChannelId, pane: ui.pane }).toEqual({ channel: "B", pane: 1 });

  expect(navigation.handleBack()).toBe(true);
  expect(render().ui.pane).toBe(0);

  ({ ui, navigation } = render());
  expect(navigation.handleBack()).toBe(true);
  expect(render().ui).toMatchObject({ activeChannelId: "A", pane: 1 });
  expect(render().conversation.messages.map((row) => row.channelId)).toEqual(["A"]);
  expect(opened).toEqual(["A", "B"]);
});

it("leaves a restored addon tab that was revoked mid-session", () => {
  const { render } = setup();
  let { ui, navigation } = render();
  ui.setHubTab("boards");
  ({ ui } = render());
  expect(ui.hubTab).toBe("boards");

  // Move on to chats, then the addon is revoked. Back still has the boards
  // frame in history; restoring it must not leave the settings fallback
  // rendered under a boards value the dock no longer offers.
  ui.setHubTab("chats");
  ({ ui, navigation } = render());
  ({ ui, navigation } = render({ boards: false, notes: true }));
  expect(navigation.handleBack()).toBe(true);
  ({ ui } = render({ boards: false, notes: true }));
  expect(ui.hubTab).toBe("chats");
});

it("normalizes a current addon tab when its permission disappears", () => {
  const { render } = setup();
  let { ui } = render();
  ui.setHubTab("notes");
  ({ ui } = render());
  expect(ui.hubTab).toBe("notes");

  ({ ui } = render({ boards: true, notes: false }));
  expect(ui.hubTab).toBe("chats");
});

it("restores the thread, quote and message jump that belonged to the conversation", () => {
  const { render, opened } = setup();
  let { ui, navigation } = render();
  const threadRoot = { id: "root", channelId: "A" } as never;
  const quote = { id: "quoted", channelId: "A" } as never;

  ui.setActiveChannelId("A");
  ui.setThreadRoot(threadRoot);
  ui.setQuote(quote);
  ui.setJumpToMessageId("jump-1");
  ({ ui } = render());
  ui.setPane(0);
  ({ ui } = render());
  ui.setActiveChannelId("B");
  ui.setThreadRoot(null);
  ui.setQuote(null);
  ui.setJumpToMessageId(null);
  ui.setPane(1);
  ({ ui, navigation } = render());

  expect(navigation.handleBack()).toBe(true);
  ({ ui, navigation } = render());
  expect(navigation.handleBack()).toBe(true);
  expect(render().ui).toMatchObject({
    activeChannelId: "A",
    threadRoot,
    quote,
    jumpToMessageId: "jump-1",
  });
  expect(render().conversation.messages.map((row) => row.channelId)).toEqual(["A"]);
  expect(opened).toEqual(["A", "B"]);
});

it("returns from an addon to its chooser before the prior hub tab", () => {
  const { render } = setup();
  let { ui, navigation } = render();
  ui.setPane(0);
  ({ ui } = render());
  ui.setHubTab("addons");
  ({ ui } = render());
  ui.setHubTab("notes");
  ({ ui, navigation } = render());
  expect(navigation.handleBack()).toBe(true);
  ({ ui, navigation } = render());
  expect(ui.hubTab).toBe("addons");
  expect(navigation.handleBack()).toBe(true);
  expect(render().ui.hubTab).toBe("chats");
});

it("retains mobile history on a temporary failure and clears loaded and pending pages on revocation", async () => {
  const row = (id: string) =>
    ({ id, channelId: "A", authorId: "other", mentionUserIds: [] }) as unknown as MessagePayload;
  const page = (id: string) => ({ page: [row(id)], isDone: false, continueCursor: id });
  let error: Error | undefined;
  let update = () => {};
  const mobile = await createMobileChatRuntime({
    client: {
      mutation: async () => null,
      watchQuery: () => ({
        onUpdate: (listener: () => void) => {
          update = listener;
          return () => {};
        },
        localQueryResult: () => {
          if (error) throw error;
          return page("latest");
        },
      }),
    } as never,
  });
  const pending = Promise.withResolvers<Paginated<MessagePayload>>();
  const { render } = setup({
    watchHistory: mobile.watchHistory,
    port: {
      listMessages: vi
        .fn()
        .mockResolvedValueOnce(page("older"))
        .mockReturnValueOnce(pending.promise),
    } as never,
  });
  render().ui.setActiveChannelId("A");
  render().conversation.loadOlder();
  await vi.waitFor(() => expect(render().conversation.loadingOlder).toBe(false));
  error = new Error("temporary failure");
  update();
  expect(render().conversation.messages.map((message) => message.id)).toEqual(["older", "latest"]);
  render().conversation.loadOlder();
  expect(render().conversation.loadingOlder).toBe(true);
  error = new ConvexError("Not a channel member");
  update();
  expect(render().conversation).toMatchObject({
    messages: [],
    hasOlder: false,
    loadingOlder: false,
  });
  pending.resolve(page("late"));
  await pending.promise;
  expect(render().conversation.messages).toEqual([]);
  mobile.session.dispose();
});

it("cues once per summary update with or without a retained mobile conversation", () => {
  const onCue = vi.fn();
  let publish = (_messages: MessagePayload[]) => {};
  const runtime = {
    client: { watchQuery: () => ({ localQueryResult: () => [], onUpdate: () => () => {} }) },
    session: {
      onDecrypted(listener: typeof publish) {
        publish = listener;
        listener([]);
        return () => {};
      },
      decryptedText: () => "hi",
    },
  };
  const render = (count: number) => {
    const row = {
      unread: true,
      unreadCount: count,
      mentionCount: 0,
      lastActivityAt: count,
      lastAuthorId: "ada",
    };
    hooks.slot = 0;
    hooks.effects = [];
    useLocalNotifications(runtime as never, "me", new Map(), {
      activeChannelId: "B",
      mutedChannelIds: new Set(["muted"]),
      unreadByChannel: new Map([
        ["A", row],
        ["B", row],
        ["muted", row],
      ]),
      onCue,
    });
    for (const effect of hooks.effects) effect();
  };
  render(1);
  expect(onCue).not.toHaveBeenCalled();
  publish([
    {
      id: "new",
      channelId: "A",
      authorId: "ada",
      createdAt: Date.now(),
      threadRootId: null,
    } as MessagePayload,
  ]);
  render(2);
  expect(onCue).toHaveBeenCalledOnce();
  expect(setBadgeCountAsync).toHaveBeenLastCalledWith(1);
  // After eviction only the summary arrives.
  render(3);
  expect(onCue).toHaveBeenCalledTimes(2);
  expect(setBadgeCountAsync).toHaveBeenLastCalledWith(2);
});
