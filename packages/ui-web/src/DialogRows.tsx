/* eslint-disable no-unused-vars -- the base rule reports parameter names in type signatures; Biome checks real unused code */
import type { IconName } from "@aulora/tokens";
import type { ReactNode } from "react";
import { cn } from "./cn";
import { Icon } from "./Icon";
import { Switch } from "./Switch";

export interface DialogSectionProps {
  readonly title: string;
  /** One line under the title, for what the section changes. */
  readonly hint?: string;
  /** Right side of the title row, e.g. a count or a small action. */
  readonly trailing?: ReactNode;
  readonly children: ReactNode;
  readonly className?: string;
}

/**
 * A titled group inside a dialog body. No box: sections are separated by space
 * and a hairline above, so a dialog reads as one sheet instead of nested cards.
 */
export function DialogSection(props: DialogSectionProps) {
  const { title, hint, trailing, children, className } = props;
  return (
    <section
      className={cn(
        "flex flex-col gap-3 border-t border-border/60 pt-5 first:border-t-0 first:pt-0",
        className,
      )}
    >
      <div className="flex items-end justify-between gap-3">
        <div className="min-w-0">
          <h3 className="text-base font-semibold text-text">{title}</h3>
          {hint !== undefined && (
            <p className="mt-0.5 text-sm leading-normal text-text-muted">{hint}</p>
          )}
        </div>
        {trailing !== undefined && (
          <div className="flex shrink-0 items-center gap-2 text-[12px] text-text-muted">
            {trailing}
          </div>
        )}
      </div>
      {children}
    </section>
  );
}

export interface DialogToggleRowProps {
  readonly icon: IconName;
  readonly title: string;
  readonly description: string;
  readonly checked: boolean;
  readonly onChange: (next: boolean) => void;
  readonly disabled?: boolean;
  /** Use danger for an enabled destructive mode. */
  readonly tone?: "accent" | "danger";
}

export function DialogToggleRow(props: DialogToggleRowProps) {
  const { icon, title, description, checked, onChange, disabled = false, tone = "accent" } = props;
  return (
    <div className="flex items-center gap-3">
      <Icon
        name={icon}
        size={16}
        className={cn(
          "shrink-0",
          checked && tone === "danger" ? "text-danger-text" : "text-text-muted",
        )}
      />
      <span className="min-w-0 flex-1">
        <span className="block text-base font-medium text-text">{title}</span>
        <span className="mt-0.5 block text-xs leading-normal text-text-muted">{description}</span>
      </span>
      <Switch bare label={title} checked={checked} disabled={disabled} onChange={onChange} />
    </div>
  );
}
