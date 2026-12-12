import {
  type ChannelSummary,
  ChatSession,
  isClosedChannelError,
  type MessagePayload,
} from "@aulora/core";
import type { ConvexReactClient } from "convex/react";
import { api } from "../../../../packages/convex/convex/_generated/api";
import type { ChatSurfaceRuntime } from "./chat-surface";
import { convexPort, convexSubscriptions, createScopedPresence } from "./convex-chat";
import { devicePushPlatform } from "./push";
import { watchAllThreadPages } from "./thread-pages";

/**
 * Wires the chat session for one signed-in mobile device.
 *
 * Content is plaintext between this client and the server, which seals it at
 * rest with its External Key Manager; the client holds no key and does no
 * cryptographic work. The device row is registered on start so push wakes can
 * reach it.
 */
export interface MobileChatRuntime extends ChatSurfaceRuntime {
  readonly client: ConvexReactClient;
  /**
   * Narrows the live presence subscription to the users the UI is rendering,
   * backed by `presence.getMany` rather than the whole-table `presence.list`.
   * De-duplicated and capped; safe to call on every scope change.
   */
  setPresenceScope?(userIds: readonly string[]): void;
}

export interface CreateMobileChatRuntimeOptions {
  readonly client: ConvexReactClient;
  /** Platform tag for the device record. Defaults to the real `Platform.OS`. */
  readonly platform?: string;
}

export async function createMobileChatRuntime(
  options: CreateMobileChatRuntimeOptions,
): Promise<MobileChatRuntime> {
  const port = convexPort(options.client);
  // Presence is scoped to what the UI renders; the session's aggregate
  // `watchPresence` and the provider's subscription share this one controller.
  const presence = createScopedPresence(options.client);
  const subscriptions = {
    ...convexSubscriptions(options.client),
    watchPresence: presence.watch,
  };
  const session = ChatSession.create({ port, subscriptions });
  await port.upsertDevice({ platform: options.platform ?? devicePushPlatform() });
  await session.start();
  return {
    session,
    port,
    subscriptions,
    client: options.client,
    setPresenceScope: presence.setScope,
    watchHistory(channelId, cursor, onChange) {
      const watch = options.client.watchQuery(api.messages.list, {
        channelId: channelId as never,
        paginationOpts: { numItems: 100, cursor },
      });
      const emit = () => {
        let value: ReturnType<typeof watch.localQueryResult>;
        try {
          value = watch.localQueryResult();
        } catch (error) {
          // Keep the last good page through transient failures. A revoked
          // channel must replace it, including when the reader is elsewhere.
          if (isClosedChannelError(error)) onChange({ messages: [], cursor: "", isDone: true });
          return;
        }
        if (value !== undefined)
          onChange({ messages: value.page, cursor: value.continueCursor, isDone: value.isDone });
      };
      const off = watch.onUpdate(emit);
      emit();
      return off;
    },
    watchThread: (threadRootId, onChange, pageOptions) =>
      watchAllThreadPages(
        (cursor) =>
          options.client.watchQuery(api.messages.listThread, {
            threadRootId: threadRootId as never,
            paginationOpts: { numItems: 100, cursor },
          }),
        onChange,
        pageOptions,
      ),
  };
}

export type { ChannelSummary, MessagePayload };
