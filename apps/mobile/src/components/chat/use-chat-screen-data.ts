/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import {
  type AttachmentDescriptor,
  buildPresenceScope,
  type CallView,
  type ChannelView,
  canUseMassMentions,
  conversationTitle,
  dmPartnerId,
  hasPermission,
  type MessagePayload,
  Permission,
  resolveServerCapabilities,
} from "@aulora/core";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Platform } from "react-native";
import { api } from "../../../../../packages/convex/convex/_generated/api";
import { useLastDefined } from "../../lib/last-defined";
import { useIncomingCallNotification, useLocalNotifications } from "../../lib/notifications";
import type { NotificationSummary } from "../../lib/notifications-format";
import { presenceLabel, typingLabel } from "../../lib/presence";
import { recentSearchKey } from "../../lib/search-ui";
import { threadInboxQueryArgs } from "../../lib/thread-inbox-query";
import { useChannelSession } from "../../lib/use-channel";
import { usePushRegistration } from "../../lib/use-push-registration";
import { useWebhookNames } from "../../lib/use-webhook-names";
import { threadsInboxVisible, useRetainedTabs } from "../../lib/visited-tabs";
import {
  rememberAndPersistWorkspaceServerId,
  subscribeWorkspaceNotificationTargets,
  takeWorkspaceNotificationTarget,
  workspaceServerIdFromConfig,
} from "../../lib/workspace-identity";
import { useChat } from "../../providers/ChatProvider";
import { useProfiles } from "../../providers/ProfileProvider";
import { useSound } from "../../providers/SoundProvider";
import { useVoice } from "../../providers/VoiceProvider";
import { type ChatScreenSession, useChatScreenSessionValue } from "./chat-screen-session";
import type { ChatScreenProps } from "./chat-screen-types";
import type { HubTab } from "./HubPane";
import { type ChatScreenUiState, useChatScreenUiState } from "./use-chat-screen-ui-state";

export function useConvexChatScreenSession(
  workspaceName: string,
  ownUserId: string,
  ownDisplayName: string,
) {
  const chat = useChat();
  const generateAvatarUploadUrl = useMutation(api.members.generateAvatarUploadUrl);
  const setAvatar = useMutation(api.members.setAvatar);
  const { activeProfile } = useProfiles();
  const voice = useVoice();
  const sound = useSound();
  const { state: pushState, unregister: unregisterPush } = usePushRegistration(
    chat.runtime?.client,
    Platform.OS === "ios" ? "ios" : "android",
  );
  const publicConfig = useQuery(api.server.publicConfig, {});
  // Persist the id this workspace stamps on mobile wakes while it is open, so
  // a later cold-launch notification can be routed even when the id is an
  // operator-chosen opaque value rather than the workspace address.
  const profileId = activeProfile?.id;
  const serverId = workspaceServerIdFromConfig(publicConfig);
  useEffect(() => {
    if (profileId !== undefined && serverId !== null) {
      rememberAndPersistWorkspaceServerId(profileId, serverId);
    }
  }, [profileId, serverId]);
  const showKanban =
    publicConfig?.addons?.kanban === true &&
    hasPermission(chat.viewerPermissions, Permission.ViewKanban);
  const showNotes =
    publicConfig?.addons?.notes === true &&
    hasPermission(chat.viewerPermissions, Permission.ViewNotes);
  const threadMentionCount = useQuery(api.messages.threadMentionCount, {}) ?? 0;
  // One bounded subscription serves every conversation row in the sidebar,
  // matching the web sidebar; the open channel keeps its own live read state.
  const channelIds = useMemo(() => chat.channels.map((channel) => channel.id), [chat.channels]);
  // A changed channel list gives the summary a new query key. Keep badges
  // for channels still present while that query connects.
  const unreadRows = useLastDefined(
    useQuery(
      api.readStates.summary,
      channelIds.length > 0 ? { channelIds: channelIds as never[] } : "skip",
    ),
  );
  const unreadByChannel = useMemo(() => {
    const map = new Map<string, NotificationSummary>();
    const visible = new Set(channelIds);
    for (const row of unreadRows ?? []) {
      if (visible.has(row.channelId)) map.set(row.channelId, row);
    }
    return map;
  }, [unreadRows, channelIds]);
  return {
    ...chat,
    mentionMarkers: resolveServerCapabilities(publicConfig).mentionMarkers,
    workspaceName,
    ownUserId,
    ownDisplayName,
    generateAvatarUploadUrl,
    setAvatar,
    activeProfile,
    voice,
    sound,
    pushState,
    unregisterPush,
    showKanban,
    showNotes,
    threadMentionCount,
    unreadByChannel,
  };
}

export type {
  ChatScreenOfflineData,
  ChatScreenSession,
  MemberProfileData,
  ViewerProfileData,
} from "./chat-screen-session";

function useChatScreenMentions(session: ChatScreenSession) {
  const { channels, categories, members, presence, ownUserId, ownDisplayName, voice } = session;
  const channelNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const entry of channels) {
      map.set(entry.id, entry.name);
    }
    return map;
  }, [channels]);

  // Only text/announcement channels carry a `#name`; DMs are titled by member.
  const textChannelNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const entry of channels) {
      if (entry.kind === "text" || entry.kind === "announcement") {
        map.set(entry.id, entry.name);
      }
    }
    return map;
  }, [channels]);

  const mentionChannelTargets = useMemo(
    () =>
      channels
        .filter((entry) => entry.kind === "text" || entry.kind === "announcement")
        .map((entry) => ({ channelId: entry.id, name: entry.name })),
    [channels],
  );

  const mentionChannelOptions = useMemo(
    () => mentionChannelTargets.map((target) => ({ id: target.channelId, name: target.name })),
    [mentionChannelTargets],
  );

  const mentionCategoryTargets = useMemo(
    () => categories.map((category) => ({ categoryId: category.id, name: category.name })),
    [categories],
  );

  // Names `#` autocomplete and the message renderer should recognise: real
  // channels resolve to a destination, categories are highlighted only.
  const mentionNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const target of mentionChannelTargets) {
      map.set(target.channelId, target.name);
    }
    for (const target of mentionCategoryTargets) {
      map.set(`category:${target.categoryId}`, target.name);
    }
    return map;
  }, [mentionChannelTargets, mentionCategoryTargets]);

  const mentionUserTargets = useMemo(
    () => members.map((member) => ({ userId: member.userId, displayName: member.displayName })),
    [members],
  );
  const mentionMemberIds = useMemo(() => members.map((member) => member.userId), [members]);

  const webhookNames = useWebhookNames();
  const memberNames = useMemo(() => {
    const map = new Map<string, string>(webhookNames);
    map.set(ownUserId, ownDisplayName);
    for (const member of members) {
      map.set(member.userId, member.displayName);
    }
    for (const row of presence) {
      if (!map.has(row.userId)) {
        map.set(row.userId, row.userId);
      }
    }
    return map;
  }, [members, presence, ownUserId, ownDisplayName, webhookNames]);

  const memberColors = useMemo(() => {
    const map = new Map<string, string>();
    for (const member of members) {
      if (member.roleColor !== null) {
        map.set(member.userId, member.roleColor);
      }
    }
    return map;
  }, [members]);

  const callerName = useCallback(
    (call: CallView) => memberNames.get(call.initiatorId) ?? call.initiatorId,
    [memberNames],
  );

  useIncomingCallNotification(voice.incoming, callerName);

  return {
    channelNames,
    textChannelNames,
    mentionChannelTargets,
    mentionChannelOptions,
    mentionCategoryTargets,
    mentionNames,
    mentionUserTargets,
    mentionMemberIds,
    memberNames,
    memberColors,
  };
}

export type ChatScreenMentions = ReturnType<typeof useChatScreenMentions>;

function useChatScreenChannelList(
  session: ChatScreenSession,
  ui: ChatScreenUiState,
  mentions: ChatScreenMentions,
) {
  const { channels, runtime, ownUserId, sound, activeProfile } = session;
  const {
    showHidden,
    activeChannelId,
    setActiveChannelId,
    setHubTab,
    setPane,
    setJumpToMessageId,
    setQuote,
    setThreadRoot,
  } = ui;
  const { channelNames, memberNames } = mentions;
  const profileId = activeProfile?.id;

  const visibleChannels = useMemo(() => {
    if (showHidden) {
      return channels;
    }
    return channels.filter((entry) => entry.hidden !== true || entry.id === activeChannelId);
  }, [channels, showHidden, activeChannelId]);

  const hiddenCount = useMemo(
    () => channels.filter((entry) => entry.hidden === true).length,
    [channels],
  );

  const mutedChannelIds = useMemo(
    () => new Set(channels.filter((entry) => entry.muted === true).map((entry) => entry.id)),
    [channels],
  );

  useLocalNotifications(runtime, ownUserId, channelNames, {
    unreadByChannel: session.unreadByChannel,
    mutedChannelIds,
    activeChannelId,
    onCue: (event) => sound?.play(event),
  });

  useEffect(() => {
    if (activeChannelId !== undefined) {
      return;
    }
    // A tapped notification names its conversation; otherwise open the first
    // readable text channel as before.
    const target = profileId === undefined ? undefined : takeWorkspaceNotificationTarget(profileId);
    const firstText = channels.find((entry) => entry.kind !== "voice" && entry.hidden !== true);
    const next = target?.channelId ?? firstText?.id;
    if (next !== undefined) {
      setActiveChannelId(next);
      if (target?.kind === "message" && target.messageId !== null) {
        setJumpToMessageId(target.messageId);
      }
    }
  }, [channels, activeChannelId, profileId, setActiveChannelId, setJumpToMessageId]);

  // A notification tapped (or a wake auto-switched) while this workspace is
  // already open should move to its conversation without a workspace switch.
  // Clear a previous thread/quote/jump first so an older selection cannot leak
  // into the new message.
  useEffect(() => {
    if (profileId === undefined) {
      return;
    }
    const applyTarget = () => {
      const target = takeWorkspaceNotificationTarget(profileId);
      if (target === undefined) {
        return;
      }
      setThreadRoot(null);
      setQuote(null);
      setJumpToMessageId(null);
      setActiveChannelId(target.channelId);
      setHubTab("chats");
      setPane(1);
      if (target.kind === "message" && target.messageId !== null) {
        setJumpToMessageId(target.messageId);
      }
    };
    return subscribeWorkspaceNotificationTargets(applyTarget);
  }, [
    profileId,
    setActiveChannelId,
    setHubTab,
    setJumpToMessageId,
    setPane,
    setQuote,
    setThreadRoot,
  ]);

  const titles = useMemo(() => {
    const map = new Map<string, string>();
    for (const entry of channels) {
      map.set(
        entry.id,
        conversationTitle(entry, ownUserId, (userId) => memberNames.get(userId)),
      );
    }
    return map;
  }, [channels, ownUserId, memberNames]);

  return { visibleChannels, hiddenCount, titles };
}

export type ChatScreenChannelList = ReturnType<typeof useChatScreenChannelList>;

function useChatScreenCallCues(
  voice: ChatScreenSession["voice"],
  sound: ChatScreenSession["sound"],
) {
  const callParticipantCount = voice.call?.participants.length ?? 0;
  const connectedRef = useRef(false);
  const participantCountRef = useRef(0);
  const soundRef = useRef(sound);
  soundRef.current = sound;
  useEffect(() => {
    if (callParticipantCount === 0) {
      connectedRef.current = false;
      participantCountRef.current = 0;
      return;
    }
    if (!connectedRef.current) {
      connectedRef.current = true;
      participantCountRef.current = callParticipantCount;
      soundRef.current?.play("call-connect");
      return;
    }
    const previous = participantCountRef.current;
    participantCountRef.current = callParticipantCount;
    if (callParticipantCount > previous) {
      soundRef.current?.play("call-join");
    } else if (callParticipantCount < previous) {
      soundRef.current?.play("call-leave");
    }
  }, [callParticipantCount]);

  const incomingCount = voice.incoming.length;
  useEffect(() => {
    if (incomingCount > 0) {
      soundRef.current?.play("call-ring");
    }
  }, [incomingCount]);
}

function useChatScreenConversation(
  session: ChatScreenSession,
  ui: ChatScreenUiState,
  mentions: ChatScreenMentions,
  list: ChatScreenChannelList,
) {
  const {
    channels,
    presence,
    runtime,
    viewerPermissions,
    permissionsFor,
    ownUserId,
    voice,
    sound,
  } = session;
  const { activeChannelId, jumpToMessageId, setThreadRoot } = ui;
  const { memberNames } = mentions;
  const { titles } = list;

  const channel = channels.find((entry) => entry.id === activeChannelId);
  const channelPermissions = channel === undefined ? viewerPermissions : permissionsFor(channel);
  const explicitMembers =
    channel?.kind === "dm" || channel?.kind === "group_dm" || channel?.isPrivate
      ? channel.memberIds
      : undefined;
  const canMentionEveryone = canUseMassMentions(channel, undefined, channelPermissions);
  const audience = useQuery(
    api.channels.visibleMemberIds,
    channel === undefined || explicitMembers !== undefined || !canMentionEveryone
      ? "skip"
      : { channelId: channel.id as never },
  );
  const sessionState = useChannelSession(
    runtime,
    hasPermission(channelPermissions, Permission.ReadHistory) ? activeChannelId : undefined,
    ownUserId,
  );
  const messageContext = useQuery(
    api.messages.context,
    jumpToMessageId === null ? "skip" : { messageId: jumpToMessageId as never },
  );
  useEffect(() => {
    if (messageContext !== undefined && messageContext !== null)
      void runtime?.session.receiveMessages(
        messageContext.history,
        `mobile:message-context:${jumpToMessageId}`,
      );
    if (messageContext?.message.threadRootId != null) setThreadRoot(messageContext.root);
  }, [messageContext, runtime, setThreadRoot, jumpToMessageId]);

  useChatScreenCallCues(voice, sound);

  const meta = useChatScreenConversationMeta({
    activeProfile: session.activeProfile,
    workspaceName: session.workspaceName,
    presence,
    titles,
    ...(channel !== undefined ? { channel } : {}),
    typers: sessionState.typers,
    ownUserId,
    memberNames,
  });

  return {
    channel,
    channelPermissions,
    canMentionEveryone,
    mentionMemberIds: explicitMembers ?? audience ?? [],
    sessionState,
    messageContext,
    ...meta,
  };
}

function useChatScreenConversationMeta(input: {
  readonly activeProfile: ChatScreenSession["activeProfile"];
  readonly workspaceName: string;
  readonly presence: ChatScreenSession["presence"];
  readonly titles: ChatScreenChannelList["titles"];
  readonly channel?: ChannelView;
  readonly typers: ReturnType<typeof useChannelSession>["typers"];
  readonly ownUserId: string;
  readonly memberNames: Map<string, string>;
}) {
  const {
    activeProfile,
    workspaceName,
    presence,
    titles,
    channel,
    typers,
    ownUserId,
    memberNames,
  } = input;
  const typing = typingLabel(typers, ownUserId, (userId) => memberNames.get(userId) ?? userId);

  const recentKey = recentSearchKey(activeProfile?.baseUrl ?? workspaceName, ownUserId);

  const workspaceHost = useMemo(() => {
    const baseUrl = activeProfile?.baseUrl ?? "";
    try {
      return new URL(baseUrl).host;
    } catch {
      return baseUrl;
    }
  }, [activeProfile?.baseUrl]);
  // A private channel or direct message lists only its own people.
  const conversationMemberIds =
    channel !== undefined &&
    (channel.kind === "dm" || channel.kind === "group_dm" || channel.isPrivate === true)
      ? (channel.memberIds ?? [])
      : undefined;

  const channelTitle =
    channel === undefined ? workspaceName : (titles.get(channel.id) ?? channel.name);
  const isDirect = channel !== undefined && (channel.kind === "dm" || channel.kind === "group_dm");
  const partnerId = channel === undefined ? undefined : dmPartnerId(channel, ownUserId);
  const partnerPresence = presence.find((row) => row.userId === partnerId);
  const channelSubtitle = channelSubtitleFor(partnerId, channel, partnerPresence);

  return {
    typing,
    recentKey,
    workspaceHost,
    conversationMemberIds,
    channelTitle,
    isDirect,
    partnerId,
    partnerPresence,
    channelSubtitle,
  };
}

function channelSubtitleFor(
  partnerId: string | undefined,
  channel?: ChannelView,
  partnerPresence?: ChatScreenSession["presence"][number],
): string | undefined {
  if (channel === undefined) {
    return undefined;
  }
  if (partnerId !== undefined) {
    return partnerPresence?.customStatus || presenceLabel(partnerPresence?.status ?? "offline");
  }
  if (channel.kind === "group_dm") {
    return `${(channel.memberIds ?? []).length} people`;
  }
  return channel.topic ?? (channel.kind === "announcement" ? "Announcements" : undefined);
}

export type ChatScreenConversation = ReturnType<typeof useChatScreenConversation>;

/**
 * Reports the bounded set of user ids whose presence the UI is rendering — the
 * open timeline's authors, the members pane and DM partners in the list — to the
 * runtime, which serves `presence.getMany` for exactly that set. Keeps the whole
 * `presence` table off the wire and updates as the set changes.
 */
function useChatScreenPresenceScope(
  session: ChatScreenSession,
  ui: ChatScreenUiState,
  conversation: ChatScreenConversation,
) {
  const { runtime, ownUserId, channels, members } = session;
  const { pane, newMessageOpen } = ui;
  const { sessionState, conversationMemberIds } = conversation;
  const presenceScope = useMemo(
    () =>
      buildPresenceScope({
        ownUserId,
        timelineAuthorIds: sessionState.messages.map((message) => message.authorId),
        displayedMemberIds: [
          ...(conversationMemberIds ?? []),
          // The members pane (right pane) and the new-conversation picker render
          // the directory; only count it while it is actually on screen so a
          // large workspace stays bounded while reading chat.
          ...(pane === 0 || pane === 2 || newMessageOpen
            ? members.map((member) => member.userId)
            : []),
        ],
        channels,
      }),
    [
      ownUserId,
      sessionState.messages,
      conversationMemberIds,
      pane,
      newMessageOpen,
      members,
      channels,
    ],
  );
  useEffect(() => {
    runtime?.setPresenceScope?.(presenceScope);
  }, [runtime, presenceScope]);
}

function useChatScreenMessages(
  session: ChatScreenSession,
  ui: ChatScreenUiState,
  conversation: ChatScreenConversation,
) {
  const { runtime, outbox, ownUserId } = session;
  const { activeChannelId } = ui;
  const { sessionState, messageContext } = conversation;

  const history = messageContext?.history;
  const liveMessages = sessionState.messages;
  // `sessionState.decrypted` doubles as the hydration signal: `receiveMessages`
  // resolves attachment descriptors and then notifies decrypted listeners, so a
  // new identity is what makes freshly hydrated attachments visible.
  const attachmentsRevision = sessionState.decrypted;
  const attachmentsByMessage = useMemo(() => {
    void attachmentsRevision;
    const map = new Map<string, readonly AttachmentDescriptor[]>();
    if (runtime !== undefined) {
      for (const message of [...(history ?? []), ...liveMessages]) {
        const list = runtime.session.attachmentsFor(message.id);
        if (list.length > 0) {
          map.set(message.id, list);
        }
      }
    }
    return map;
  }, [runtime, history, liveMessages, attachmentsRevision]);

  const pendingItems = useMemo(
    () => outbox.filter((item) => item.channelId === activeChannelId),
    [outbox, activeChannelId],
  );

  const pendingMessages = useMemo<readonly MessagePayload[]>(
    () =>
      pendingItems.map((item) => ({
        id: `pending:${item.id}`,
        channelId: item.channelId,
        authorId: ownUserId,
        body: item.text,
        threadRootId: item.threadRootId ?? null,
        attachmentIds: (item.attachments ?? []).map((file) => file.fileId),
        replyToId: item.replyToId ?? null,
        mentionUserIds: [...item.mentionUserIds],
        mentionEveryone: item.mentionEveryone ?? false,
        mentionHere: item.mentionHere ?? false,
        editedAt: null,
        deletedAt: null,
        pinnedAt: null,
        createdAt: item.createdAt,
      })),
    [pendingItems, ownUserId],
  );

  const mergedMessages = useMemo(() => {
    const all = new Map(
      (messageContext?.history ?? []).map((message) => [
        message.id as string,
        message as MessagePayload,
      ]),
    );
    for (const message of sessionState.messages) all.set(message.id, message);
    return [
      ...all.values(),
      ...pendingMessages.filter((message) => message.threadRootId === null),
    ].sort((a, b) => a.createdAt - b.createdAt);
  }, [sessionState.messages, pendingMessages, messageContext]);

  const mergedDecrypted = useMemo(() => {
    const next = new Map(
      (messageContext?.history ?? []).map((message) => [message.id as string, message.body]),
    );
    for (const [id, text] of sessionState.decrypted) next.set(id, text);
    for (const item of pendingItems) {
      next.set(`pending:${item.id}`, item.text);
    }
    return next;
  }, [sessionState.decrypted, pendingItems, messageContext]);

  const pendingIds = useMemo(
    () => new Set(pendingItems.map((item) => `pending:${item.id}`)),
    [pendingItems],
  );

  return {
    attachmentsByMessage,
    pendingItems,
    mergedMessages,
    mergedDecrypted,
    pendingIds,
  };
}

export function useChatScreenData({ onSignOut, onDeleteAccount }: ChatScreenProps) {
  const session = useChatScreenSessionValue();
  const ui = useChatScreenUiState({
    boards: session.showKanban,
    notes: session.showNotes,
  });
  const pagingConfig = useQuery(api.server.publicConfig, {});
  const pagedThreads = pagingConfig?.capabilities?.threadInboxPaging === true;
  const [notesDirty, setNotesDirty] = useState(false);
  // The hub renderer and this parent share one MRU retention set. Threads is
  // only subscribed while its tab is retained; eviction or the hidden lifetime
  // unmounts it here too, so the query releases its pages instead of keeping
  // them loaded behind another tab.
  const hubTabs = useMemo<readonly HubTab[]>(
    () => [
      "chats",
      "dms",
      ...(session.showKanban || session.showNotes ? (["addons"] as const) : []),
      ...(session.showKanban ? (["boards"] as const) : []),
      ...(session.showNotes ? (["notes"] as const) : []),
      "threads",
      "search",
      "you",
    ],
    [session.showKanban, session.showNotes],
  );
  const activeHubTab: HubTab = hubTabs.includes(ui.hubTab) ? ui.hubTab : "you";
  const retainedHubTabs = useRetainedTabs(hubTabs, activeHubTab, {
    holdTab: notesDirty ? "notes" : undefined,
  });
  const threadsRetained = retainedHubTabs.includes("threads");
  const threadQuery = threadInboxQueryArgs(
    session.runtime !== undefined,
    threadsRetained,
    pagedThreads,
  );
  const legacyThreadRows = useQuery(api.messages.threadInbox, threadQuery.legacy);
  const threadPages = usePaginatedQuery(api.messages.threadInboxPage, threadQuery.page, {
    initialNumItems: 50,
  });
  const threadRows = pagedThreads
    ? threadPages.status === "LoadingFirstPage"
      ? undefined
      : threadPages.results
    : legacyThreadRows;
  useEffect(() => {
    // The hub keeps Threads selected while a conversation pane covers it, so
    // acknowledge only while the inbox itself is the surface on screen.
    if (threadsInboxVisible(ui.hubTab, ui.pane))
      void session.runtime?.client
        .mutation(api.messages.markThreadMentionsSeen, {})
        .catch(() => undefined);
  }, [ui.hubTab, ui.pane, session.runtime]);
  const mentions = useChatScreenMentions(session);
  const list = useChatScreenChannelList(session, ui, mentions);
  const conversation = useChatScreenConversation(session, ui, mentions, list);
  const messages = useChatScreenMessages(session, ui, conversation);

  // Presence is fetched only for the people on screen (bounded), not the whole
  // workspace table; the scope is reported to the runtime on every change.
  useChatScreenPresenceScope(session, ui, conversation);

  // The offline capture opens one thread; live surfaces never set this, and the
  // guard keeps closing the thread from reopening it.
  const initialThreadRoot = session.initialThreadRoot;
  const openedInitialThread = useRef(false);
  const setThreadRoot = ui.setThreadRoot;
  useEffect(() => {
    if (openedInitialThread.current || initialThreadRoot === undefined) {
      return;
    }
    openedInitialThread.current = true;
    setThreadRoot(initialThreadRoot);
  }, [initialThreadRoot, setThreadRoot]);

  const ownPresence = session.presence.find((row) => row.userId === session.ownUserId);
  const ownStatus = ownPresence?.status ?? "offline";
  const ownCustomStatus = ownPresence?.customStatus ?? "";

  return {
    onSignOut,
    onDeleteAccount,
    ...session,
    hubTabs,
    activeHubTab,
    retainedHubTabs,
    notesDirty,
    setNotesDirty,
    threadRows: session.threadRows ?? threadRows,
    loadMoreThreads:
      pagedThreads && threadPages.status === "CanLoadMore"
        ? () => threadPages.loadMore(50)
        : undefined,
    ...ui,
    ...mentions,
    ...list,
    ...conversation,
    ...messages,
    ownStatus,
    ownCustomStatus,
  };
}

export type ChatScreenData = ReturnType<typeof useChatScreenData>;
