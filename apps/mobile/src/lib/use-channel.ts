import type {
  MessagePayload,
  PresenceRow,
  ReactionRow,
  ReadStateRow,
  TypingRow,
} from "@aulora/core";
import { ChannelTails, summarizeUnread, type UnreadSummary } from "@aulora/core";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ChatSurfaceRuntime } from "./chat-surface";

const EMPTY_MESSAGES: readonly MessagePayload[] = [];

export interface ChannelSessionState {
  readonly messages: readonly MessagePayload[];
  readonly decrypted: ReadonlyMap<string, string>;
  readonly typers: readonly TypingRow[];
  readonly readState: ReadStateRow | null;
  readonly unread: UnreadSummary;
  readonly hasOlder: boolean;
  readonly loadingOlder: boolean;
  readonly loadOlder: () => void;
}

/**
 * Subscribes to one channel's live messages, typing and read state. The server
 * returns message bodies as plaintext, so no decryption happens here; the map
 * is just a stable id-to-text view for rendering. Mirrors the web hook so both
 * clients behave identically.
 */
export function useChannelSession(
  runtime: ChatSurfaceRuntime | undefined,
  channelId: string | undefined,
  userId: string,
): ChannelSessionState {
  const [messages, setMessages] = useState<readonly MessagePayload[]>([]);
  const [attachmentRevision, setAttachmentRevision] = useState(0);
  const [typers, setTypers] = useState<readonly TypingRow[]>([]);
  const [readState, setReadState] = useState<ReadStateRow | null>(null);
  const [reader, setReader] = useState<{ id: string; tails: ChannelTails }>();
  const [hasOlder, setHasOlder] = useState(false);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const loadOlderRef = useRef<() => void>(() => {});

  const tails = useMemo(
    () =>
      runtime &&
      new ChannelTails(
        (id, listener) =>
          runtime.watchHistory === undefined
            ? runtime.subscriptions.watchMessages(id, (page) =>
                listener({ page, isDone: true, continueCursor: "" }),
              )
            : runtime.watchHistory(id, null, (page) =>
                listener({ page: page.messages, isDone: page.isDone, continueCursor: page.cursor }),
              ),
        // Local notification cues and search listen to the session, not the reader.
        (id, page) => {
          void runtime.session.receiveMessages(page.page, `mobile:channel:${id}`);
        },
      ),
    [runtime],
  );
  useLayoutEffect(() => () => tails?.clear(), [tails]);

  useLayoutEffect(() => {
    setHasOlder(false);
    setLoadingOlder(false);
    loadOlderRef.current = () => {};
    if (runtime === undefined || tails === undefined || channelId === undefined) {
      tails?.clear();
      setMessages([]);
      setTypers([]);
      setReadState(null);
      setReader(undefined);
      return;
    }
    // Clear the previous channel's state immediately so a switch never shows a
    // stale timeline or reactions for one frame.
    setMessages([]);
    setTypers([]);
    setReadState(null);
    setReader({ id: channelId, tails });
    const receive = (incoming: readonly MessagePayload[]) => {
      setMessages(incoming);
      void runtime.session.receiveMessages(incoming, `mobile:channel:${channelId}`);
    };
    // The newest page stays live; older pages are fetched on demand as one-off
    // snapshots (not subscriptions) and prepended, so scrolling back N pages
    // never adds subscriptions or re-sorts the whole window.
    let tail: readonly MessagePayload[] = [];
    let tailNext: string | null = null;
    let tailLoaded = false;
    let historyGeneration = 0;
    let loading = false;
    let cancelled = false;
    const olderPages: { messages: readonly MessagePayload[]; nextCursor: string | null }[] = [];

    function hasOlderNow(): boolean {
      if (!tailLoaded) return false;
      const last = olderPages.at(-1);
      return (last === undefined ? tailNext : last.nextCursor) !== null;
    }
    function merge() {
      const merged: MessagePayload[] = [];
      // Oldest loaded page first, then newer pages, then the live tail — the
      // pages are already chronological, so no re-sort is needed.
      for (let index = olderPages.length - 1; index >= 0; index -= 1) {
        merged.push(...(olderPages[index]?.messages ?? []));
      }
      merged.push(...tail);
      receive(merged);
    }
    tails.select(channelId, (page) => {
      if (page.isDone && page.page.length === 0) {
        // Access loss is a definitive empty page. Invalidate even a history
        // request already in flight so it cannot restore the old messages.
        historyGeneration++;
        olderPages.length = 0;
        loading = false;
        setLoadingOlder(false);
      }
      tail = page.page;
      tailNext = page.isDone ? null : page.continueCursor;
      tailLoaded = true;
      setHasOlder(hasOlderNow());
      merge();
    });
    loadOlderRef.current = () => {
      if (loading) return;
      const last = olderPages.at(-1);
      const cursor = last === undefined ? tailNext : last.nextCursor;
      const listMessages = runtime.port.listMessages;
      if (cursor === null || listMessages === undefined) return;
      const generation = historyGeneration;
      loading = true;
      setLoadingOlder(true);
      void listMessages
        .call(runtime.port, { channelId, cursor })
        .then((page) => {
          if (cancelled || generation !== historyGeneration) return;
          olderPages.push({
            messages: page.page,
            nextCursor: page.isDone ? null : page.continueCursor,
          });
          setHasOlder(hasOlderNow());
          merge();
        })
        .catch(() => undefined)
        .finally(() => {
          if (cancelled || generation !== historyGeneration) return;
          loading = false;
          setLoadingOlder(false);
        });
    };
    const offDecrypted = runtime.session.onDecrypted(() => {
      setAttachmentRevision((current) => current + 1);
    });
    const offTyping = runtime.subscriptions.watchTyping(channelId, setTypers);
    const offRead = runtime.subscriptions.watchReadState(channelId, setReadState);
    return () => {
      cancelled = true;
      offDecrypted();
      offTyping();
      offRead();
    };
  }, [runtime, channelId, tails]);

  const settled = reader !== undefined && reader.id === channelId && reader.tails === tails;
  const cached = !settled && channelId !== undefined ? tails?.peek(channelId) : undefined;
  const activeMessages = settled ? messages : (cached?.page ?? EMPTY_MESSAGES);
  const activeReadState = settled ? readState : null;
  const decrypted = useMemo(() => {
    // Also notify the attachment renderer when descriptors finish loading.
    void attachmentRevision;
    return new Map(
      activeMessages.map(
        (message) => [message.id, message.deletedAt === null ? message.body : ""] as const,
      ),
    );
  }, [activeMessages, attachmentRevision]);

  const unread = useMemo(
    () =>
      summarizeUnread(
        activeMessages.map((message) => ({
          id: message.id,
          createdAt: message.createdAt,
          authorId: message.authorId,
          mentionedUserIds: message.mentionUserIds,
          mentionEveryone: message.mentionEveryone ?? false,
          mentionHere: message.mentionHere ?? false,
        })),
        {
          lastReadAt: null,
          lastReadMessageId: activeReadState?.lastReadMessageId ?? null,
          mentionCount: activeReadState?.mentionCount ?? 0,
        },
        userId,
      ),
    [activeMessages, activeReadState, userId],
  );

  return {
    messages: activeMessages,
    decrypted,
    typers: settled ? typers : [],
    readState: activeReadState,
    unread,
    hasOlder: settled && hasOlder,
    loadingOlder: settled && loadingOlder,
    loadOlder: () => loadOlderRef.current(),
  };
}

export type { PresenceRow, ReactionRow };
