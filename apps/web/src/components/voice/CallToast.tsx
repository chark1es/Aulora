import type { IconName } from "@aulora/tokens";
import { Icon, IconButton } from "@aulora/ui-web";
import type { HTMLAttributes, ReactNode } from "react";

/** Keep simultaneous notices in flow, including when the message wraps on a phone. */
export function CallNoticeStack({ children }: { readonly children: ReactNode }) {
  return (
    <div className="desktop-titlebar-offset pointer-events-none fixed inset-x-0 z-[95] flex flex-col items-center gap-2 px-3 empty:hidden">
      {children}
    </div>
  );
}

interface CallToastProps extends HTMLAttributes<HTMLDivElement> {
  readonly icon: IconName;
  readonly onDismiss: () => void;
  readonly action?: ReactNode;
}

export function CallToast({ icon, onDismiss, action, children, ...events }: CallToastProps) {
  return (
    <div
      {...events}
      role="status"
      aria-live="polite"
      className="pointer-events-auto flex w-full max-w-[420px] items-center gap-2 rounded-card bg-surface-2 py-3 pl-4 pr-2 text-sm text-text shadow-popup motion-safe:animate-pop-in"
    >
      <Icon name={icon} size={20} className="mr-1 shrink-0 text-text-muted" />
      <span className="min-w-0 flex-1 break-words leading-5">{children}</span>
      {action}
      <IconButton size="sm" label="Dismiss" onClick={onDismiss}>
        <Icon name="x" size={16} />
      </IconButton>
    </div>
  );
}
