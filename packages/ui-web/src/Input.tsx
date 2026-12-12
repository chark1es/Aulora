import {
  type CSSProperties,
  forwardRef,
  type InputHTMLAttributes,
  type ReactNode,
  useId,
} from "react";
import { cn } from "./cn";

export type InputSize = "md" | "lg";

export interface InputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, "size"> {
  /** Visible field label; wired to the input with `htmlFor`. */
  label: string;
  /** Optional helper text shown below the field. */
  hint?: string;
  /** Error message; switches the field to an error state. */
  error?: string;
  /** Control height and text size. `md` (default) is unchanged; `lg` is taller. */
  size?: InputSize;
  /** Decorative element rendered inside the field, at the start. */
  leading?: ReactNode;
  /** Element rendered inside the field, at the end (for example a paste button). */
  trailing?: ReactNode;
}

/**
 * Single-line inputs centre Inter's 17px (14px text) or 20px (17px text) font
 * box in the content box and ignore `line-height`. A 38px content box would
 * centre the 17px box on a half pixel, so `md` gives 1px of bottom padding;
 * the baseline then lands on a whole pixel with the cap band centred.
 * text-centering-ok: a native input centres its own value box (measured 0.00).
 */
const SIZE_CLASSES = new Map<InputSize, string>([
  ["md", "h-10 px-3 pb-px text-[14px]"],
  ["lg", "h-12 px-3.5 text-[17px]"],
]);

const LEADING_PADDING = "2.5rem";
const TRAILING_PADDING = "5rem";

/** Left and right padding that clears the leading and trailing slots. */
function insetFor(leading: ReactNode, trailing: ReactNode): CSSProperties | undefined {
  if (leading === undefined && trailing === undefined) {
    return undefined;
  }
  return {
    ...(leading !== undefined ? { paddingLeft: LEADING_PADDING } : {}),
    ...(trailing !== undefined ? { paddingRight: TRAILING_PADDING } : {}),
  };
}

/** The helper line and the error line under a field. */
function FieldMessages(props: {
  readonly hint?: string | undefined;
  readonly hintId?: string | undefined;
  readonly error?: string | undefined;
  readonly errorId?: string | undefined;
}) {
  return (
    <>
      {props.hint !== undefined && (
        <p id={props.hintId} className="text-xs text-text-muted">
          {props.hint}
        </p>
      )}
      {props.error !== undefined && (
        <p id={props.errorId} role="alert" className="text-xs text-danger-text">
          {props.error}
        </p>
      )}
    </>
  );
}

/** Text input with a 10px radius, hairline border and accent focus ring. */
export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(props, ref) {
  const {
    label,
    hint,
    error,
    size = "md",
    leading,
    trailing,
    className,
    id,
    style,
    ...rest
  } = props;
  const generatedId = useId();
  const inputId = id ?? generatedId;
  const hintId = hint !== undefined ? `${inputId}-hint` : undefined;
  const errorId = error !== undefined ? `${inputId}-error` : undefined;
  const describedBy = [hintId, errorId].filter((value): value is string => value !== undefined);

  return (
    <div className="flex w-full flex-col gap-1.5">
      <label htmlFor={inputId} className="text-sm font-medium text-text">
        {label}
      </label>
      <div className="relative w-full">
        {leading !== undefined && (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute inset-y-0 left-3 flex items-center text-text-muted"
          >
            {leading}
          </span>
        )}
        <input
          ref={ref}
          id={inputId}
          aria-invalid={error !== undefined || undefined}
          aria-describedby={describedBy.length > 0 ? describedBy.join(" ") : undefined}
          style={{ ...style, ...insetFor(leading, trailing) }}
          className={cn(
            "w-full rounded-input border bg-chat text-text placeholder:text-text-muted",
            SIZE_CLASSES.get(size),
            "transition-colors hover:border-text-muted/60 focus-visible:border-accent focus-visible:bg-surface-2 focus-visible:outline-none focus-visible:ring-[3px] focus-visible:ring-accent-soft aria-[invalid=true]:border-danger aria-[invalid=true]:ring-danger/15",
            "disabled:pointer-events-none disabled:opacity-50",
            error !== undefined ? "border-danger" : "border-border",
            className,
          )}
          {...rest}
        />
        {trailing !== undefined && (
          <span className="absolute inset-y-0 right-1.5 flex items-center">{trailing}</span>
        )}
      </div>
      <FieldMessages hint={hint} hintId={hintId} error={error} errorId={errorId} />
    </div>
  );
});
