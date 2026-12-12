import { Pressable, View } from "react-native";
import { Icon } from "./Icon";
import { Text } from "./Text";
import { usePalette } from "./theme";

export interface ErrorBannerProps {
  readonly message: string;
  /** Shows the dismiss affordance when given. */
  readonly onDismiss?: (() => void) | undefined;
}

/** A one-line failure strip in the danger tone, dismissable when asked. */
export function ErrorBanner({ message, onDismiss }: ErrorBannerProps) {
  const palette = usePalette();
  return (
    <View
      accessibilityRole="alert"
      className="min-h-12 flex-row items-center gap-3 border-b border-border px-4 py-2.5"
      style={{ backgroundColor: `${palette.danger}1F` }}
    >
      <Text
        size="sm"
        tone="danger"
        className="flex-1 min-w-0 leading-5"
        style={{ color: palette["danger-text"] }}
      >
        {message}
      </Text>
      {onDismiss !== undefined && (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Dismiss error"
          className="h-8 w-8 items-center justify-center rounded-input active:bg-surface-3"
          hitSlop={8}
          onPress={onDismiss}
        >
          <Icon name="x" size={18} color={palette.danger} />
        </Pressable>
      )}
    </View>
  );
}
