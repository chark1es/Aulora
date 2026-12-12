import type { ChannelView, MemberView, MessagePayload } from "@aulora/core";
import { useConvex, useQuery } from "convex/react";
import { useLayoutEffect, useMemo } from "react";
import { api } from "../../../../packages/convex/convex/_generated/api";

/** Shared budget for the sidebar and timeline, matching members.brief. */
const MEMBER_DIRECTORY_MAX = 300;

/**
 * Keep the sidebar live independently of the conversation. For changing sets
 * of authors, use cached rows only for requested ids while Convex is loading.
 * A defined answer is authoritative, including ids omitted after a removal.
 */
export function useMemberDirectory(
  ownUserId: string,
  channels: readonly ChannelView[],
  profileId: string | undefined,
  messages: readonly MessagePayload[],
): readonly MemberView[] {
  const client = useConvex();
  // biome-ignore lint/correctness/useExhaustiveDependencies: never share profiles across clients or accounts
  const cache = useMemo(() => new Map<string, MemberView>(), [client, ownUserId]);
  const sidebar = useMemo(() => {
    const ids = new Set([ownUserId]);
    for (const channel of channels) {
      if (channel.kind !== "dm" && channel.kind !== "group_dm") continue;
      for (const id of channel.memberIds ?? []) ids.add(id);
    }
    return [...ids].slice(0, MEMBER_DIRECTORY_MAX).sort();
  }, [ownUserId, channels]);
  const timeline = useMemo(() => {
    const ids = new Set(sidebar);
    if (profileId !== undefined) ids.add(profileId);
    // Give recent messages priority before sorting for a stable query key.
    for (const message of messages.slice().reverse()) {
      if (ids.size >= MEMBER_DIRECTORY_MAX) break;
      ids.add(message.authorId);
      for (const id of message.mentionUserIds) ids.add(id);
    }
    return [...ids].slice(sidebar.length, MEMBER_DIRECTORY_MAX).sort();
  }, [sidebar, profileId, messages]);

  const people = useQuery(api.members.brief, { userIds: sidebar });
  const authors = useQuery(api.members.brief, timeline.length ? { userIds: timeline } : "skip");
  useLayoutEffect(() => {
    function remember(ids: string[], rows: readonly MemberView[] | undefined) {
      if (rows === undefined) return;
      for (const id of ids) cache.delete(id);
      for (const row of rows) cache.set(row.userId, row);
    }
    remember(sidebar, people);
    remember(timeline, authors);
    for (const id of cache.keys()) {
      if (cache.size <= MEMBER_DIRECTORY_MAX) break;
      cache.delete(id);
    }
  }, [cache, sidebar, people, timeline, authors]);

  return useMemo(() => {
    const cached = (ids: string[]) => ids.flatMap((id) => cache.get(id) ?? []);
    return [...(people ?? cached(sidebar)), ...(authors ?? cached(timeline))];
  }, [cache, sidebar, people, timeline, authors]);
}
