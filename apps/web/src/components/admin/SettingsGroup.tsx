import { cn, SettingsRow } from "@aulora/ui-web";
import type { ReactNode } from "react";
import { SettingsSection, type SettingsSectionProps } from "./SettingsSection";

export interface SettingsGroupProps {
  readonly title?: string;
  readonly description?: string;
  readonly trailing?: ReactNode;
  readonly children: ReactNode;
  readonly className?: string;
}

/** A grouped inset list: one elevation, hairline separators, tight rows. */
export function SettingsGroup(props: SettingsGroupProps) {
  const { title, description, trailing, children, className } = props;
  const list = (
    <div className="divide-y divide-border/60 border-y border-border/60">{children}</div>
  );
  if (title === undefined && trailing === undefined) {
    return <div className={className}>{list}</div>;
  }
  const section: SettingsSectionProps = {
    title: title ?? "",
    ...(description === undefined ? {} : { description }),
    ...(trailing === undefined ? {} : { trailing }),
    ...(className === undefined ? {} : { className }),
  };
  return <SettingsSection {...section}>{list}</SettingsSection>;
}

export interface SettingsGroupRowProps {
  readonly label: string;
  readonly description?: string;
  readonly children?: ReactNode;
  readonly align?: "center" | "start";
  readonly className?: string;
}

/** One row of a {@link SettingsGroup}: label and description left, control right. */
export function SettingsGroupRow(props: SettingsGroupRowProps) {
  return <SettingsRow {...props} className={cn("px-1", props.className)} />;
}
