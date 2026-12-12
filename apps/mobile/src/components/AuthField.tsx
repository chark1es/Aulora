import { Text, TextField, usePalette } from "@aulora/ui-native";
import { type ReactNode, useState } from "react";
import { type TextInputProps, View } from "react-native";

export interface AuthFieldProps extends TextInputProps {
  /** Visible field label. */
  readonly label: string;
  readonly error?: string;
  /** Decorative element before the text, e.g. an icon. */
  readonly leading?: ReactNode;
  /** Control after the text, e.g. a show-password button. */
  readonly trailing?: ReactNode;
}

/** Mirror the shared web field, keeping both controls inside the focus border. */
export function AuthField(props: AuthFieldProps) {
  const { label, error, leading, trailing, style, onFocus, onBlur, ...rest } = props;
  const palette = usePalette();
  const [focused, setFocused] = useState(false);
  const rule = error !== undefined ? palette.danger : focused ? palette.accent : palette.border;
  return (
    <View className="w-full gap-1.5">
      <Text size="sm" className="font-medium">
        {label}
      </Text>
      <View
        className="flex-row items-center gap-2.5 rounded-input bg-surface-2 px-3"
        style={{ borderWidth: 1, borderColor: rule }}
      >
        {leading}
        <TextField
          accessibilityLabel={label}
          placeholderTextColor={palette["text-muted"]}
          selectionColor={palette.accent}
          className="min-h-12 flex-1 text-[17px] text-text min-w-0"
          style={style}
          onFocus={(event) => {
            setFocused(true);
            onFocus?.(event);
          }}
          onBlur={(event) => {
            setFocused(false);
            onBlur?.(event);
          }}
          {...rest}
        />
        {trailing}
      </View>
      {error !== undefined && (
        <Text size="xs" tone="danger" accessibilityRole="alert">
          {error}
        </Text>
      )}
    </View>
  );
}
