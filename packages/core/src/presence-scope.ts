import type { ChannelSummary, PresenceRow } from "./chat/port";
import { dmPartnerId } from "./chat/timeline";

/**
 * Client-side ceiling on the ids sent to `presence.getMany`. It matches the
 * server's own 300-id cap (see `packages/convex/convex/presence.ts`) so the
 * client never asks for more than the server will answer; ids past the cap are
 * simply left out and read as offline until they enter a rendered view.
 */
export const PRESENCE_SCOPE_MAX = 300;

export interface PresenceScopeInput {
  /** The signed-in user, whose own status the sidebar always shows. */
  readonly ownUserId: string;
  /** Authors of the messages currently loaded in the open timeline. */
  readonly timelineAuthorIds: readonly string[];
  /**
   * Members currently rendered by the member panel or a members modal. The
   * panel is paged, so this is bounded by what the user actually sees.
   */
  readonly displayedMemberIds: readonly string[];
  /** Channels the sidebar renders; each 1:1 DM's partner status is shown. */
  readonly channels: readonly Pick<ChannelSummary, "kind" | "memberIds">[];
  /**
   * Any other ids on screen, e.g. an open member/mention picker's filtered
   * results. Appended last so the core timeline/member set wins the cap.
   */
  readonly extraUserIds?: readonly string[];
}

/**
 * Builds the de-duplicated, capped set of user ids whose presence the client
 * should subscribe to: exactly the people the UI is rendering right now (the
 * open timeline, the displayed member page, the sidebar's DM partners and any
 * open picker), never the whole workspace.
 *
 * Order is a render priority, so when a workspace has more than
 * {@link PRESENCE_SCOPE_MAX} relevant users the ones the reader is most likely
 * looking at keep their live status; the tail reads as offline. The result is
 * referentially stable for a given set (same insertion order), so it is safe to
 * use as an effect dependency.
 */
export function buildPresenceScope(input: PresenceScopeInput): readonly string[] {
  const ids = new Set<string>();
  const add = (id: string | undefined) => {
    if (id !== undefined && id.length > 0) {
      ids.add(id);
    }
  };
  add(input.ownUserId);
  for (const id of input.timelineAuthorIds) {
    add(id);
  }
  for (const id of input.displayedMemberIds) {
    add(id);
  }
  for (const channel of input.channels) {
    add(dmPartnerId(channel, input.ownUserId));
  }
  for (const id of input.extraUserIds ?? []) {
    add(id);
  }
  const all = [...ids];
  return all.length <= PRESENCE_SCOPE_MAX ? all : all.slice(0, PRESENCE_SCOPE_MAX);
}

/* eslint-disable no-unused-vars -- The base rule treats TypeScript signature parameters as variables. */
type PresenceListener = (rows: readonly PresenceRow[]) => void;
type SubscribePresence = (ids: readonly string[], publish: PresenceListener) => () => void;

export interface ScopedPresence {
  watch(onChange: PresenceListener): () => void;
  setScope(userIds: readonly string[]): void;
}
/* eslint-enable no-unused-vars */

/** Share one live query and keep overlapping rows while its replacement loads. */
export function createPresenceScope(subscribe: SubscribePresence): ScopedPresence {
  const listeners = new Set<PresenceListener>();
  let ids: readonly string[] = [];
  let latest: readonly PresenceRow[] = [];
  let off: (() => void) | undefined;
  let generation = 0;

  function publish(rows: readonly PresenceRow[]) {
    latest = rows;
    for (const listener of listeners) listener(rows);
  }

  function stop() {
    generation++;
    off?.();
    off = undefined;
  }

  function start() {
    if (off !== undefined || listeners.size === 0 || ids.length === 0) return;
    const current = generation;
    off = subscribe(ids, (rows) => {
      if (current === generation) publish(rows);
    });
  }

  return {
    watch(listener) {
      listeners.add(listener);
      listener(latest);
      start();
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          stop();
          latest = [];
        }
      };
    },
    setScope(userIds) {
      const next = [...new Set(userIds.filter(Boolean))].slice(0, PRESENCE_SCOPE_MAX);
      const visible = new Set(next);
      // Apply priority before the cap, then ignore changes in display order.
      if (ids.length === next.length && ids.every((id) => visible.has(id))) return;
      stop();
      ids = next;
      const retained = latest.filter((row) => visible.has(row.userId));
      if (retained.length !== latest.length) publish(retained);
      start();
    },
  };
}
