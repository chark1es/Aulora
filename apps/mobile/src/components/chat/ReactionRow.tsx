import { Icon, Text, usePalette } from "@aulora/ui-native";
import { useEffect, useState } from "react";
import { Alert, Pressable, View } from "react-native";
import type { ChatSurfaceRuntime } from "../../lib/chat-surface";
import { selectionFeedback } from "../../lib/haptics";
import { groupReactions, type ReactionGroup } from "../../lib/message-rows";

interface ReactionChipProps {
  readonly group: ReactionGroup;
  readonly disabled: boolean;
  readonly onPress: () => void;
}

function ReactionChip({ group, disabled, onPress }: ReactionChipProps) {
  return (
    <Pressable
      accessibilityRole="button"
      disabled={disabled}
      accessibilityLabel={`${group.emoji} ${group.count}`}
      accessibilityState={{ selected: group.mine }}
      hitSlop={{ top: 8, bottom: 8, left: 2, right: 2 }}
      className={`min-h-11 flex-row items-center gap-1.5 rounded-input border px-2.5 active:opacity-70 ${
        group.mine ? "border-accent bg-accent-soft" : "border-transparent bg-surface-2"
      }`}
      onPress={onPress}
    >
      <Text size="sm" maxFontSizeMultiplier={1.4}>
        {group.emoji}
      </Text>
      <Text
        size="xs"
        tone={group.mine ? "accent" : "muted"}
        className="font-semibold"
        maxFontSizeMultiplier={1.4}
      >
        {group.count}
      </Text>
    </Pressable>
  );
}

export interface ReactionRowProps {
  readonly runtime: ChatSurfaceRuntime;
  readonly channelId: string;
  readonly messageId: string;
  readonly ownUserId: string;
  /** Opens the message’s actions, where any emoji can be chosen. */
  readonly onAdd: () => void;
  readonly pending: boolean;
  readonly canReact: boolean;
  /**
   * Reaction groups supplied by the timeline’s batched subscription. When
   * omitted, this row opens its own live subscription (the fallback for
   * adapters with no batch support).
   */
  readonly groups?: readonly ReactionGroup[] | undefined;
}

/** The reactions on one message, kept live; hidden until there is at least one. */
export function ReactionRow(props: ReactionRowProps) {
  const { runtime, channelId, messageId, ownUserId, pending, canReact } = props;
  const palette = usePalette();
  const [ownGroups, setOwnGroups] = useState<readonly ReactionGroup[]>([]);

  // Only subscribe per-row when the timeline did not hand us batched groups.
  const batched = props.groups !== undefined;
  useEffect(() => {
    if (batched) {
      return;
    }
    const off = runtime.subscriptions.watchReactions(messageId, (rows) => {
      void runtime.session.loadReactions(channelId, messageId, rows).then((resolved) => {
        setOwnGroups(groupReactions(resolved, ownUserId));
      });
    });
    return () => {
      off();
    };
  }, [batched, runtime, channelId, messageId, ownUserId]);

  const groups = batched ? (props.groups ?? []) : ownGroups;

  function toggle(emoji: string) {
    selectionFeedback();
    void runtime.session.toggleReaction(channelId, messageId, emoji).catch(() => {
      Alert.alert("Couldn’t update reaction", "Try again when you are connected.");
    });
  }

  if (groups.length === 0) return null;
  return (
    <View className="flex-row flex-wrap gap-1.5 pt-0.5">
      {groups.map((group) => (
        <ReactionChip
          key={group.emoji}
          group={group}
          disabled={pending || !canReact}
          onPress={() => {
            toggle(group.emoji);
          }}
        />
      ))}
      {canReact && (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Add reaction"
          disabled={pending}
          hitSlop={8}
          className="min-h-11 min-w-11 items-center justify-center rounded-input bg-surface-2 active:opacity-70"
          onPress={props.onAdd}
        >
          <Icon name="smile" size={16} color={palette["text-muted"]} />
        </Pressable>
      )}
    </View>
  );
}
