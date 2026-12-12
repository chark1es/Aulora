import type { CallView, MessagePayload, SoundEvent } from "@aulora/core";
import { messageMentionsUser, suppressesBroadcast } from "@aulora/core";
import * as Notifications from "expo-notifications";
import { useEffect, useRef } from "react";
import { AppState, Platform } from "react-native";
import { api } from "../../../../packages/convex/convex/_generated/api";
import type { MobileChatRuntime } from "./chat-runtime";
import {
  type NotificationSummary,
  notificationContent,
  shouldNotify,
  summaryCue,
} from "./notifications-format";
import { CALL_CHANNEL_ID } from "./push";

/**
 * Badge and local-notification calls are decoration: a denied permission or a
 * missing module rejects, and an unhandled rejection would fire on every
 * message. Nothing here reports a failure to the person.
 */
function bestEffort(task: Promise<unknown>): void {
  void task.catch(() => undefined);
}

export interface LocalNotificationOptions {
  readonly unreadByChannel?: ReadonlyMap<string, NotificationSummary>;
  /** Channels the viewer muted: never cue or notify for them. */
  readonly mutedChannelIds?: ReadonlySet<string>;
  /** Plays the device sound cue for a message or mention. */
  readonly onCue?: (event: SoundEvent) => void;
  /**
   * The conversation currently on screen. While the app is foregrounded a new
   * message in it is announced neither as a banner nor a cue (the reader can see
   * it), and opening a conversation clears the badge.
   */
  readonly activeChannelId?: string | undefined;
}

/**
 * Local display of incoming messages. The server holds message bodies only
 * sealed at rest and returns them to this device; opening the app does not
 * replay history. The body shown is the message text for this device.
 *
 * Messages in the conversation the reader is currently looking at (foreground)
 * are skipped so a banner never competes with the message already on screen;
 * every other channel still notifies, and calls keep their own path.
 */
export function useLocalNotifications(
  runtime: MobileChatRuntime | undefined,
  ownUserId: string,
  channelNames: ReadonlyMap<string, string>,
  options: LocalNotificationOptions = {},
): void {
  const namesRef = useRef(channelNames);
  namesRef.current = channelNames;
  const optionsRef = useRef(options);
  optionsRef.current = options;
  /** Badge count, shared so opening a conversation can clear it. */
  const unreadRef = useRef(0);
  const activeChannelId = options.activeChannelId;
  const prefs = useRef<Parameters<typeof suppressesBroadcast>[2]>(undefined);
  const previous = useRef<LocalNotificationOptions["unreadByChannel"]>(undefined);

  // Opening a conversation means the reader is reading it: the badge should no
  // longer count what is now on screen.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the channel id is the trigger; the body only resets the badge counter
  useEffect(() => {
    unreadRef.current = 0;
    bestEffort(Notifications.setBadgeCountAsync(0));
  }, [activeChannelId]);

  useEffect(() => {
    if (runtime === undefined) {
      return;
    }
    const prefWatch = runtime.client.watchQuery(api.notifications.getPrefs, {});
    prefs.current = undefined;
    const refreshPrefs = () => {
      try {
        prefs.current = prefWatch.localQueryResult();
      } catch {
        /* Older server: no preference value. */
      }
    };
    const offPrefs = prefWatch.onUpdate(refreshPrefs);
    refreshPrefs();
    const mountedAt = Date.now();
    const seen = new Set<string>();
    let seeded = false;

    const off = runtime.session.onDecrypted((messages: readonly MessagePayload[]) => {
      if (!seeded) {
        seeded = true;
        for (const message of messages) {
          seen.add(message.id);
        }
        return;
      }
      let added = 0;
      for (const message of messages) {
        if (seen.has(message.id)) {
          continue;
        }
        seen.add(message.id);
        // The reader is looking at this conversation in the foreground: no
        // banner, cue or badge for a message already on screen.
        const activeChannelId = optionsRef.current.activeChannelId;
        if (
          AppState.currentState === "active" &&
          activeChannelId !== undefined &&
          message.channelId === activeChannelId
        ) {
          continue;
        }
        if (suppressesBroadcast(message, ownUserId, prefs.current)) continue;
        const text = runtime.session.decryptedText(message.id);
        if (
          !shouldNotify(
            {
              id: message.id,
              authorId: message.authorId,
              createdAt: message.createdAt,
              text,
            },
            ownUserId,
            mountedAt,
          )
        ) {
          continue;
        }
        if (optionsRef.current.mutedChannelIds?.has(message.channelId) === true) {
          continue;
        }
        const mentioned = messageMentionsUser(message, ownUserId);
        // Foreground root cues come from the summary even while this tail is
        // warm. The full message still supplies the local notification text.
        if (
          AppState.currentState !== "active" ||
          message.threadRootId !== null ||
          !optionsRef.current.unreadByChannel?.has(message.channelId)
        ) {
          optionsRef.current.onCue?.(mentioned ? "mention" : "message");
          added += 1;
        }
        const content = notificationContent(namesRef.current.get(message.channelId), text, {
          mention: mentioned,
        });
        bestEffort(
          Notifications.scheduleNotificationAsync({
            // The channel id lets the OS group per-conversation notifications.
            content: {
              title: content.title,
              body: content.body,
              data: { channelId: message.channelId },
            },
            trigger: null,
          }),
        );
      }
      if (added > 0) {
        unreadRef.current += added;
        bestEffort(Notifications.setBadgeCountAsync(unreadRef.current));
      }
    });

    return () => {
      offPrefs();
      off();
      bestEffort(Notifications.setBadgeCountAsync(0));
    };
  }, [runtime, ownUserId]);

  // Use the sidebar subscription for foreground sounds and badges, including
  // conversations whose live message pages have expired.
  const current = options.unreadByChannel;
  useEffect(() => {
    const before = previous.current;
    previous.current = runtime ? current : undefined;
    if (!runtime || !before || !current || AppState.currentState !== "active") return;
    let added = 0;
    for (const [id, row] of current) {
      if (id === activeChannelId || optionsRef.current.mutedChannelIds?.has(id)) continue;
      const prior = before.get(id);
      if (!prior || row.lastActivityAt === prior.lastActivityAt) continue;
      const suppressed = suppressesBroadcast(
        { channelId: id, mentionEveryone: true },
        ownUserId,
        prefs.current,
      );
      const cue = summaryCue(prior, row, ownUserId, suppressed);
      if (!cue) continue;
      optionsRef.current.onCue?.(cue);
      added += Math.max(1, row.unreadCount - prior.unreadCount);
    }
    if (added > 0) {
      unreadRef.current += added;
      bestEffort(Notifications.setBadgeCountAsync(unreadRef.current));
    }
  }, [runtime, current, activeChannelId, ownUserId]);
}

/**
 * Raises a local notification for an incoming call when the app is not in the
 * foreground. In-app ringing is handled by {@link IncomingCallModal}; this is
 * the backgrounded-device path (push wakes are handled server-side).
 */
export function useIncomingCallNotification(
  incoming: readonly CallView[],
  callerName: (call: CallView) => string,
): void {
  const announced = useRef(new Set<string>());
  useEffect(() => {
    for (const call of incoming) {
      if (announced.current.has(call.id)) {
        continue;
      }
      announced.current.add(call.id);
      if (AppState.currentState === "active") {
        continue;
      }
      bestEffort(
        Notifications.scheduleNotificationAsync({
          content: {
            title: `Incoming call from ${callerName(call)}`,
            body: call.kind === "video" ? "Video call" : "Voice call",
            sound: "default",
            // Lets the notification handler ring for calls (and only calls).
            data: { kind: "call", callId: call.id },
            ...(Platform.OS === "android" ? { channelId: CALL_CHANNEL_ID } : {}),
            ...(Platform.OS === "android"
              ? { priority: Notifications.AndroidNotificationPriority.MAX }
              : {}),
          },
          trigger: null,
        }),
      );
    }
  }, [incoming, callerName]);
}
