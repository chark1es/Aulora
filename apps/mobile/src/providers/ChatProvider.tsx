import {
  ArchiveBackfill,
  type AttachmentDescriptor,
  type ChannelSummary,
  type ChannelView,
  hasPermission,
  isConnectivityError,
  type MembersGroupingRole,
  memorySearchStore,
  Outbox,
  type OutboxItem,
  Permission,
  type PresenceRow,
  type RoleMentionTarget,
  recordDebugFailure,
  type SearchHit,
  SearchIndex,
  searchDocumentFor,
} from "@aulora/core";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { type ConvexReactClient, useQuery } from "convex/react";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { AppState } from "react-native";
import { api } from "../../../../packages/convex/convex/_generated/api";
import { type AccountScope, createAccountScope } from "../lib/account-scope";
import { createMobileChatRuntime, type MobileChatRuntime } from "../lib/chat-runtime";
import { convexSubscriptions } from "../lib/convex-chat";
import { DraftScopeContext } from "../lib/drafts";
import { flushOutboxInScope } from "../lib/outbox-flush";
import { sendOutboxItem } from "../lib/outbox-send";
import { mobileOutboxStore } from "../lib/outbox-store";
import {
  canManageChannels,
  type MemberView,
  type MobileMemberEntry,
  memberViewToEntry,
  type RoleView,
  resolveViewerPermissions,
  roleRef,
} from "../lib/permissions";
import { usePresenceHeartbeat } from "../lib/use-presence-heartbeat";
import { AvatarProvider } from "./AvatarProvider";

export type { MobileMemberEntry } from "../lib/permissions";

export interface ChatSendOptions {
  readonly mentionUserIds?: readonly string[];
  readonly mentionEveryone?: boolean;
  readonly mentionHere?: boolean;
  readonly mentionChannelIds?: readonly string[];
  readonly mentionCategoryIds?: readonly string[];
  readonly mentionRoleIds?: readonly string[];
  readonly threadRootId?: string;
  readonly replyToId?: string;
  readonly attachments?: readonly AttachmentDescriptor[];
}

export interface ChatSendResult {
  readonly queued: boolean;
  readonly messageId?: string;
}

export interface CategoryView {
  readonly id: string;
  readonly name: string;
  readonly position: number;
}

export interface MobileChatContextValue {
  readonly runtime: MobileChatRuntime | undefined;
  readonly ready: boolean;
  readonly startupError: string | null;
  readonly retryStartup: () => void;
  readonly channels: readonly ChannelView[];
  readonly categories: readonly CategoryView[];
  readonly presence: readonly PresenceRow[];
  readonly outbox: readonly OutboxItem[];
  /** Workspace members, flattened for the channel-edit picker. */
  readonly members: readonly MobileMemberEntry[];
  /** Roles that may render as their own sections in the members pane. */
  readonly memberRoleGroups: readonly MembersGroupingRole[];
  /** Profile pictures set in this workspace, keyed by user id. */
  readonly avatarUrls: ReadonlyMap<string, string>;
  /** Mentionable roles with their member ids, for `@role` resolution. */
  readonly roles: readonly RoleMentionTarget[];
  /** All workspace roles with positions, for hierarchy-aware editors. */
  readonly roleViews: readonly RoleView[];
  /** The viewer's effective permission bitfield, resolved like the server. */
  readonly viewerPermissions: bigint;
  /** Highest role position the viewer holds; owners sit at `Infinity`. */
  readonly viewerTopPosition: number;
  readonly isOwner: boolean;
  /** Every workspace owner's user id, used for moderation hierarchy guards. */
  readonly ownerIds: readonly string[];
  /** The first owner, kept for older surfaces that show one owner. */
  readonly ownerUserId: string | null;
  /** Owner or `ManageChannels`; gates the channel-edit surfaces. */
  readonly canManageChannels: boolean;
  readonly canKick: boolean;
  readonly canBan: boolean;
  readonly canTimeout: boolean;
  readonly canModerateMembers: boolean;
  /** Owner or `MentionEveryone`; gates `@everyone`/`@here` suggestions. */
  readonly sendMessage: (
    _channelId: string,
    _text: string,
    _options?: ChatSendOptions,
  ) => Promise<ChatSendResult>;
  readonly retrySend: (_id: string) => Promise<void>;
  readonly discardSend: (_id: string) => Promise<void>;
  readonly search: (_query: string) => Promise<readonly SearchHit[]>;
  /**
   * Reads one more page of server history into the search index. Resolves
   * `true` once every conversation is indexed back to its first message.
   */
  readonly loadSearchHistory: () => Promise<boolean>;
  readonly permissionsFor: (_channel: ChannelView) => bigint;
}

const ChatContext = createContext<MobileChatContextValue | null>(null);

export interface ChatProviderProps {
  readonly client: ConvexReactClient;
  readonly userId: string;
  readonly children: ReactNode;
}

/**
 * Owns the mobile chat runtime, device-local search and the offline outbox.
 * The server seals content at rest; this provider only ever handles plaintext.
 */
export function ChatProvider({ client, userId, children }: ChatProviderProps) {
  const [runtime, setRuntime] = useState<MobileChatRuntime | undefined>(undefined);
  const [ready, setReady] = useState(false);
  const [summaries, setSummaries] = useState<readonly ChannelSummary[]>([]);
  const [presence, setPresence] = useState<readonly PresenceRow[]>([]);
  const [startupError, setStartupError] = useState<string | null>(null);
  const [startupAttempt, setStartupAttempt] = useState(0);
  const retryStartup = useCallback(() => {
    setStartupAttempt((attempt) => attempt + 1);
  }, []);
  const [outbox, setOutbox] = useState<readonly OutboxItem[]>([]);
  const outboxItemsRef = useRef<readonly OutboxItem[]>(outbox);
  outboxItemsRef.current = outbox;
  const runtimeRef = useRef<MobileChatRuntime | undefined>(undefined);
  const outboxRef = useRef<Outbox>(undefined);
  const scopeRef = useRef<AccountScope | undefined>(undefined);
  const searchRef = useRef<SearchIndex>(undefined);
  const backfillRef = useRef<ArchiveBackfill>(undefined);
  const summariesRef = useRef(summaries);
  summariesRef.current = summaries;

  usePresenceHeartbeat(runtime?.port);

  // biome-ignore lint/correctness/useExhaustiveDependencies: an explicit retry restarts the connection even when the client and account are unchanged
  useEffect(() => {
    // Work started for this client/user must never record into the next
    // account's debug report after a sign-out or workspace switch.
    const scope = createAccountScope(recordDebugFailure);
    scopeRef.current = scope;
    setReady(false);
    setRuntime(undefined);
    setStartupError(null);
    const outboxStore = new Outbox({ store: mobileOutboxStore(AsyncStorage, client.url, userId) });
    const searchIndex = new SearchIndex(memorySearchStore());
    outboxRef.current = outboxStore;
    searchRef.current = searchIndex;
    void searchIndex.load();
    void outboxStore
      .list()
      .then((items) => {
        if (scope.active) setOutbox(items);
      })
      .catch((error: unknown) => {
        if (!scope.active) return;
        scope.record("outbox.load", error);
        setStartupError("Could not load your unsent messages. Try reopening the workspace.");
      });
    void createMobileChatRuntime({ client })
      .then((result) => {
        if (!scope.active) {
          result.session.dispose();
          return;
        }
        runtimeRef.current = result;
        const { listMessages, listThreadMessages } = result.port;
        if (listMessages !== undefined && listThreadMessages !== undefined) {
          backfillRef.current = new ArchiveBackfill(searchIndex, {
            listMessages,
            listThreadMessages,
          });
        }
        setRuntime(result);
        setReady(true);
      })
      .catch((error: unknown) => {
        if (!scope.active) return;
        scope.record("chat.start", error);
        // A failed session start must not leave the shell spinning forever.
        const message = error instanceof Error ? error.message : String(error);
        console.warn(`[aulora] chat runtime failed to start: ${message}`);
        setStartupError("Could not open this workspace. Check your connection and try again.");
        setReady(true);
      });
    return () => {
      scope.close();
      if (scopeRef.current === scope) {
        scopeRef.current = undefined;
      }
      runtimeRef.current?.session.dispose();
      runtimeRef.current = undefined;
      outboxRef.current = undefined;
      searchRef.current = undefined;
      backfillRef.current = undefined;
    };
  }, [client, userId, startupAttempt]);

  useEffect(() => {
    const subs = convexSubscriptions(client);
    const offChannels = subs.watchChannels(setSummaries);
    return () => {
      offChannels();
    };
  }, [client]);

  // Presence is scoped to the people the UI renders, so it is served by the
  // runtime's shared `presence.getMany` controller (the screen reports the
  // scope); the whole-table `presence.list` is never requested.
  useEffect(() => {
    if (runtime === undefined) {
      return;
    }
    return runtime.subscriptions.watchPresence(setPresence);
  }, [runtime]);

  useEffect(() => {
    if (runtime === undefined) {
      return;
    }
    // `onDecrypted` re-emits the whole loaded list on every change, so track the
    // text already indexed per id and only (re-)index what is new or edited —
    // and drop deleted messages — instead of walking every message each time.
    const indexed = new Map<string, string>();
    return runtime.session.onDecrypted((messages) => {
      const index = searchRef.current;
      if (index === undefined) {
        return;
      }
      for (const message of messages) {
        const previous = indexed.get(message.id);
        if (message.deletedAt !== null) {
          if (previous !== undefined) {
            indexed.delete(message.id);
            void index.remove(message.id);
          }
          continue;
        }
        const text = runtime.session.decryptedText(message.id);
        if (text.length === 0) {
          continue;
        }
        if (previous === text) {
          continue;
        }
        indexed.set(message.id, text);
        void index.index({ ...searchDocumentFor(message), text });
      }
    });
  }, [runtime]);

  const refreshOutbox = useCallback(async () => {
    const active = outboxRef.current;
    if (active === undefined) {
      return;
    }
    const items = await active.list();
    // `list()` always returns a fresh sorted array; keep the previous reference
    // when nothing queued actually changed so the context value stays stable.
    setOutbox((current) => (sameOutbox(current, items) ? current : items));
  }, []);
  const flush = useCallback(async () => {
    const active = outboxRef.current;
    const chat = runtimeRef.current;
    const scope = scopeRef.current;
    if (scope === undefined) return;
    if (active === undefined || chat === undefined || AppState.currentState !== "active") return;
    try {
      // Nothing is due once the queue is empty or every item has permanently
      // failed; skip the flush and the refresh so an idle provider never churns.
      if ((await active.pendingCount()) === 0) return;
      await flushOutboxInScope(active, (item) => sendOutboxItem(chat.session, item), scope);
      await refreshOutbox();
    } catch (error) {
      // Listing or refreshing can fail after the account changed; the captured
      // scope keeps that failure out of the next account's report.
      scope.record("outbox.flush", error);
    }
  }, [refreshOutbox]);
  useEffect(() => {
    if (runtime === undefined) return;
    let timer: ReturnType<typeof setInterval> | undefined;
    const retry = () => {
      if (AppState.currentState !== "active") return;
      // The in-memory list answers "is anything queued?" without a store read.
      if (!outboxItemsRef.current.some((item) => item.status !== "failed")) return;
      void flush();
    };
    const start = () => {
      if (timer === undefined) timer = setInterval(retry, 5000);
    };
    const stop = () => {
      if (timer !== undefined) {
        clearInterval(timer);
        timer = undefined;
      }
    };
    retry();
    start();
    const off = AppState.addEventListener("change", (state) => {
      if (state === "active") {
        retry();
        start();
      } else {
        // Pause the ticker while backgrounded; queued items retry on resume.
        stop();
      }
    });
    return () => {
      stop();
      off.remove();
    };
  }, [runtime, flush]);
  const retrySend = useCallback(
    async (id: string) => {
      await outboxRef.current?.retry(id);
      await refreshOutbox();
      await flush();
    },
    [refreshOutbox, flush],
  );
  const discardSend = useCallback(
    async (id: string) => {
      await outboxRef.current?.remove(id);
      await refreshOutbox();
    },
    [refreshOutbox],
  );

  const sendMessage = useCallback(
    async (
      channelId: string,
      text: string,
      options: ChatSendOptions = {},
    ): Promise<ChatSendResult> => {
      const chat = runtimeRef.current;
      const active = outboxRef.current;
      if (chat === undefined || active === undefined) {
        throw new Error("Chat is not ready yet.");
      }
      const hasPayload = text.trim().length > 0 || (options.attachments?.length ?? 0) > 0;
      if (!hasPayload) {
        return { queued: false };
      }
      const attachmentIds = (options.attachments ?? []).map((attachment) => attachment.fileId);
      const channelMentions = options.mentionChannelIds ?? [];
      const categoryMentions = options.mentionCategoryIds ?? [];
      try {
        const messageId = await chat.session.sendMessage(channelId, text, {
          ...(options.mentionEveryone !== undefined
            ? { mentionEveryone: options.mentionEveryone }
            : {}),
          ...(options.mentionHere !== undefined ? { mentionHere: options.mentionHere } : {}),
          ...(options.mentionUserIds !== undefined
            ? { mentionUserIds: options.mentionUserIds }
            : {}),
          ...(channelMentions.length > 0 ? { mentionChannelIds: channelMentions } : {}),
          ...(categoryMentions.length > 0 ? { mentionCategoryIds: categoryMentions } : {}),
          ...(options.mentionRoleIds !== undefined
            ? { mentionRoleIds: options.mentionRoleIds }
            : {}),
          ...(options.threadRootId !== undefined ? { threadRootId: options.threadRootId } : {}),
          ...(options.replyToId !== undefined ? { replyToId: options.replyToId } : {}),
          ...(attachmentIds.length > 0 ? { attachmentIds } : {}),
        });
        return { queued: false, messageId };
      } catch (cause) {
        if (!isConnectivityError(cause)) throw cause;
        await active.enqueue(
          {
            channelId,
            text,
            ...(options.mentionEveryone !== undefined
              ? { mentionEveryone: options.mentionEveryone }
              : {}),
            ...(options.mentionHere !== undefined ? { mentionHere: options.mentionHere } : {}),
            ...(options.mentionUserIds !== undefined
              ? { mentionUserIds: options.mentionUserIds }
              : {}),
            ...(options.mentionChannelIds !== undefined
              ? { mentionChannelIds: options.mentionChannelIds }
              : {}),
            ...(options.mentionCategoryIds !== undefined
              ? { mentionCategoryIds: options.mentionCategoryIds }
              : {}),
            ...(options.mentionRoleIds !== undefined
              ? { mentionRoleIds: options.mentionRoleIds }
              : {}),
            ...(options.threadRootId !== undefined ? { threadRootId: options.threadRootId } : {}),
            ...(options.replyToId !== undefined ? { replyToId: options.replyToId } : {}),
            ...(options.attachments !== undefined ? { attachments: options.attachments } : {}),
          },
          Date.now(),
        );
        await refreshOutbox();
        return { queued: true };
      }
    },
    [refreshOutbox],
  );

  const search = useCallback((query: string): Promise<readonly SearchHit[]> => {
    const index = searchRef.current;
    if (index === undefined) {
      return Promise.resolve([]);
    }
    return Promise.resolve(index.query(query, { limit: 50 }));
  }, []);

  const loadSearchHistory = useCallback(async (): Promise<boolean> => {
    const backfill = backfillRef.current;
    if (backfill === undefined) {
      return true;
    }
    return await backfill.step(summariesRef.current.map((channel) => channel.id));
  }, []);

  const membersResult = useQuery(api.members.list, {});
  const rolesResult = useQuery(api.roles.list, {});
  const meResult = useQuery(api.members.me, {});
  const categoriesResult = useQuery(api.categories.list, {});

  const roleViews = useMemo<readonly RoleView[]>(
    () => (rolesResult ?? []) as readonly RoleView[],
    [rolesResult],
  );

  // Roles the members pane can render as their own sections. Members store a
  // role's stable key when it has one, so match on that ref.
  const memberRoleGroups = useMemo<readonly MembersGroupingRole[]>(
    () =>
      roleViews.map((role) => ({
        id: roleRef(role),
        name: role.name,
        color: role.color,
        position: role.position,
        hoisted: role.hoisted,
        isEveryone: role.isEveryone,
      })),
    [roleViews],
  );

  const memberViews = useMemo<readonly MemberView[]>(
    () => (membersResult ?? []) as readonly MemberView[],
    [membersResult],
  );

  const avatarUrls = useMemo(() => {
    const map = new Map<string, string>();
    for (const member of memberViews) {
      if (
        member.avatarUrl !== undefined &&
        member.avatarUrl !== null &&
        member.avatarUrl.length > 0
      ) {
        map.set(member.userId, member.avatarUrl);
      }
    }
    return map;
  }, [memberViews]);

  const viewerUserId = meResult?.userId;
  const ownerIds = meResult?.ownerIds ?? (meResult?.ownerId ? [meResult.ownerId] : []);
  const ownerId = ownerIds[0] ?? null;
  const isOwner = meResult?.isOwner ?? false;
  const viewerMember = meResult?.member ?? null;

  const viewerPermissions = useMemo<bigint>(() => {
    if (viewerUserId === undefined) {
      return 0n;
    }
    return resolveViewerPermissions({
      viewer: { userId: viewerUserId, isOwner },
      member: viewerMember,
      roles: roleViews,
    });
  }, [viewerUserId, isOwner, viewerMember, roleViews]);

  const viewerTopPosition = useMemo<number>(() => {
    if (isOwner) {
      return Number.POSITIVE_INFINITY;
    }
    const held = new Set(viewerMember?.roleIds ?? []);
    let top = -1;
    for (const role of roleViews) {
      if (held.has(roleRef(role))) {
        top = Math.max(top, role.position);
      }
    }
    return top;
  }, [isOwner, viewerMember, roleViews]);

  const members = useMemo<readonly MobileMemberEntry[]>(
    () =>
      memberViews.map((member) =>
        memberViewToEntry(
          member,
          roleViews,
          ownerIds,
          member.userId === viewerUserId ? "You" : "Member",
        ),
      ),
    [memberViews, roleViews, ownerIds, viewerUserId],
  );

  const mentionRoles = useMemo<readonly RoleMentionTarget[]>(
    () =>
      roleViews.map((role) => {
        const ref = roleRef(role);
        return {
          roleId: ref,
          name: role.name,
          mentionable: role.mentionable && !role.isEveryone,
          memberUserIds: memberViews
            .filter((member) => member.roleIds.includes(ref))
            .map((member) => member.userId),
        };
      }),
    [roleViews, memberViews],
  );

  const canManageChannelsForViewer = canManageChannels(isOwner, viewerPermissions);

  const permissionsFor = useCallback(
    (channel: ChannelView): bigint => {
      if (viewerUserId === undefined) return 0n;
      return resolveViewerPermissions({
        viewer: { userId: viewerUserId, isOwner },
        member: viewerMember,
        roles: roleViews,
        categoryOverrides:
          categoriesResult?.find((category) => category.id === channel.categoryId)?.overrides ?? [],
        channelOverrides: channel.overrides ?? [],
      });
    },
    [viewerUserId, isOwner, viewerMember, roleViews, categoriesResult],
  );

  const categories = useMemo<readonly CategoryView[]>(
    () =>
      (categoriesResult ?? []).map((category) => ({
        id: category.id,
        name: category.name,
        position: category.position,
      })),
    [categoriesResult],
  );

  const canKick = isOwner || hasPermission(viewerPermissions, Permission.Kick);
  const canBan = isOwner || hasPermission(viewerPermissions, Permission.Ban);
  const canTimeout = isOwner || hasPermission(viewerPermissions, Permission.Timeout);
  const canModerateMembers = canKick || canBan || canTimeout;

  const views = useMemo<readonly ChannelView[]>(
    () =>
      summaries.map((channel) => ({
        ...channel,
        name: channel.name ?? placeholder(channel),
      })),
    [summaries],
  );

  const draftScope = useMemo(() => ({ server: client.url, userId }), [client.url, userId]);
  const value = useMemo<MobileChatContextValue>(
    () => ({
      runtime,
      ready,
      startupError,
      retryStartup,
      channels: views,
      categories,
      presence,
      outbox,
      members,
      memberRoleGroups,
      avatarUrls,
      roles: mentionRoles,
      roleViews,
      viewerPermissions,
      viewerTopPosition,
      isOwner,
      ownerIds,
      ownerUserId: ownerId,
      canManageChannels: canManageChannelsForViewer,
      canKick,
      canBan,
      canTimeout,
      canModerateMembers,
      sendMessage,
      search,
      loadSearchHistory,
      permissionsFor,
      retrySend,
      discardSend,
    }),
    [
      runtime,
      ready,
      startupError,
      retryStartup,
      views,
      categories,
      presence,
      outbox,
      members,
      memberRoleGroups,
      avatarUrls,
      mentionRoles,
      roleViews,
      viewerPermissions,
      viewerTopPosition,
      isOwner,
      ownerIds,
      ownerId,
      canManageChannelsForViewer,
      canKick,
      canBan,
      canTimeout,
      canModerateMembers,
      sendMessage,
      search,
      loadSearchHistory,
      permissionsFor,
      retrySend,
      discardSend,
    ],
  );

  return (
    <AvatarProvider urls={avatarUrls}>
      <DraftScopeContext.Provider value={draftScope}>
        <ChatContext.Provider value={value}>{children}</ChatContext.Provider>
      </DraftScopeContext.Provider>
    </AvatarProvider>
  );
}

function placeholder(channel: ChannelSummary): string {
  if (channel.kind === "dm") {
    return "Direct message";
  }
  if (channel.kind === "group_dm") {
    return "Group message";
  }
  return channel.archived ? "archived" : "channel";
}

/**
 * Whether two outbox snapshots are equivalent, so a refresh that changed
 * nothing can keep the previous array reference (and the context value stable).
 */
function sameOutbox(a: readonly OutboxItem[], b: readonly OutboxItem[]): boolean {
  if (a === b) {
    return true;
  }
  if (a.length !== b.length) {
    return false;
  }
  for (let index = 0; index < a.length; index += 1) {
    const previous = a.at(index);
    const next = b.at(index);
    if (previous === undefined || next === undefined) {
      return false;
    }
    if (
      previous.id !== next.id ||
      previous.status !== next.status ||
      previous.attempts !== next.attempts ||
      previous.lastAttemptAt !== next.lastAttemptAt ||
      previous.nextAttemptAt !== next.nextAttemptAt
    ) {
      return false;
    }
  }
  return true;
}

/**
 * Reads the chat context, or `null` outside a {@link ChatProvider} (the offline
 * review demo renders settings without one).
 */
export function useOptionalChat(): MobileChatContextValue | null {
  return useContext(ChatContext);
}

/** Reads the chat context; throws outside a {@link ChatProvider}. */
export function useChat(): MobileChatContextValue {
  const value = useContext(ChatContext);
  if (value === null) {
    throw new Error("useChat must be used within a ChatProvider.");
  }
  return value;
}
