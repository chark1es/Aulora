/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import { forwardRef } from "react";
import { cn } from "./cn";
import { Icon } from "./Icon";

export type SearchInputSize = "sm" | "md";

export interface SearchInputProps {
  readonly value: string;
  readonly onChange: (value: string) => void;
  /** Accessible name (and the visible placeholder when one is not given). */
  readonly label: string;
  readonly placeholder?: string;
  readonly size?: SearchInputSize;
  readonly disabled?: boolean;
  readonly autoFocus?: boolean;
  readonly className?: string;
  readonly inputClassName?: string;
  readonly onKeyDown?: (event: React.KeyboardEvent<HTMLInputElement>) => void;
}

/**
 * `md` takes 1px of bottom padding for the same whole-pixel baseline as Input.
 * text-centering-ok: a native input centres its own value box (measured 0.00).
 */
const SIZE_CLASSES = new Map<SearchInputSize, string>([
  ["sm", "h-8 pl-8 pr-2.5 text-[13px]"],
  ["md", "h-10 pb-px pl-9 pr-3 text-[14px]"],
]);

function SearchGlyph({ size }: { readonly size: SearchInputSize }) {
  return (
    <Icon
      name="search"
      size={size === "sm" ? 14 : 15}
      className={cn(
        "pointer-events-none absolute top-1/2 -translate-y-1/2 text-text-muted",
        size === "sm" ? "left-2.5" : "left-3",
      )}
    />
  );
}

function ClearButton(props: { readonly label: string; readonly onClear: () => void }) {
  return (
    <button
      type="button"
      aria-label={`Clear ${props.label}`}
      onClick={props.onClear}
      className="absolute right-1.5 top-1/2 flex h-6 w-6 -translate-y-1/2 items-center justify-center rounded-[6px] text-text-muted transition hover:bg-surface-3 hover:text-text"
    >
      <Icon name="x" size={13} />
    </button>
  );
}

/**
 * The shared toolbar search field: a magnifier, a quiet placeholder and a
 * clear button once there is a value. Always labelled for assistive tech even
 * though the label is not drawn.
 */
export const SearchInput = forwardRef<HTMLInputElement, SearchInputProps>(
  function SearchInput(props, ref) {
    const { value, onChange, label, size = "sm", disabled = false, className } = props;
    const clear = () => {
      onChange("");
    };
    return (
      <div className={cn("relative w-full", className)}>
        <SearchGlyph size={size} />
        <input
          ref={ref}
          type="text"
          aria-label={label}
          placeholder={props.placeholder ?? label}
          value={value}
          disabled={disabled}
          // biome-ignore lint/a11y/noAutofocus: the field opens on request and is ready to type in
          autoFocus={props.autoFocus ?? false}
          onChange={(event) => {
            onChange(event.currentTarget.value);
          }}
          onKeyDown={props.onKeyDown}
          className={cn(
            "w-full rounded-input border border-border bg-surface-2 text-text placeholder:text-text-muted",
            "transition-colors hover:border-text-muted/60 focus-visible:border-accent focus-visible:bg-surface-2 focus-visible:outline-none focus-visible:ring-[3px] focus-visible:ring-accent-soft aria-[invalid=true]:border-danger aria-[invalid=true]:ring-danger/15",
            "disabled:pointer-events-none disabled:opacity-50",
            SIZE_CLASSES.get(size),
            value.length > 0 && "pr-8",
            props.inputClassName,
          )}
        />
        {value.length > 0 && !disabled && <ClearButton label={label} onClear={clear} />}
      </div>
    );
  },
);
