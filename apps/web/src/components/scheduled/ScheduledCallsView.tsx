import {
  type ChannelSummary,
  callRefusalMessage,
  canCreateGuestLinks,
  canEditScheduledCall,
  canScheduleCalls,
  formatLocalTime,
  formatOpensIn,
  formatZoneName,
  groupByLocalDay,
  SCHEDULED_CALL_LIST_LIMIT,
  type ScheduledCallStatus,
  type ScheduledJoinState,
  scheduledJoinState,
  splitScheduledCalls,
  viewerTimeZone,
} from "@aulora/core";
import {
  Badge,
  Button,
  ConfirmDialog,
  EmptyState,
  Icon,
  IconButton,
  Spinner,
  Text,
} from "@aulora/ui-web";
import { useMutation, useQuery } from "convex/react";
import { useState } from "react";
import { api } from "../../../../../packages/convex/convex/_generated/api";
import {
  type MyWaiting,
  type RowMode,
  rowMode,
  WAITING_WATCH_WINDOW_MS,
  waitingByCall,
} from "../../lib/scheduled/waiting";
import type { RoleView } from "../../lib/workspace-admin";
import { useVoice } from "../../providers/VoiceProvider";
import { AddonBoundary } from "../addons/AddonBoundary";
import type { MemberEntry } from "../chat/MembersPanel";
import { GuestLinkDialog } from "../voice/InviteGuestDialog";
import { type EditableScheduledCall, ScheduleCallDialog } from "./ScheduleCallDialog";
import { RowWaitingControls } from "./ScheduledWaiting";
import { useNow } from "./use-now";

export interface ScheduledCallsViewProps {
  readonly ownUserId: string;
  readonly permissions: bigint;
  readonly members: readonly MemberEntry[];
  readonly roles: readonly RoleView[];
  readonly channels: readonly ChannelSummary[];
  readonly titles: ReadonlyMap<string, string>;
  readonly guestCallsEnabled: boolean;
  readonly onBack: () => void;
}

interface ScheduledCall {
  readonly id: string;
  readonly title: string;
  readonly description: string;
  readonly startsAt: number;
  readonly durationMinutes: number | null;
  readonly openLeadMinutes: number;
  readonly opensAt: number;
  readonly channelId: string | null;
  readonly inviteeUserIds: readonly string[];
  readonly inviteeRoleIds: readonly string[];
  readonly createdBy: string;
  readonly status: ScheduledCallStatus;
  readonly callId: string | null;
  readonly canManage: boolean;
  readonly canJoin: boolean;
  /** Administrators may join before the open window; absent on older servers. */
  readonly canJoinEarly?: boolean;
  /** Waiting-room fields; absent on a server from before the waiting room. */
  readonly inviteOnly?: boolean;
  readonly invited?: boolean;
  readonly canManageWaiting?: boolean;
}

/** The Scheduled tab: upcoming and past calls, in the viewer’s own time zone. */
export function ScheduledCallsView(props: ScheduledCallsViewProps) {
  return (
    <AddonBoundary title="Scheduled calls" onBack={props.onBack}>
      <ScheduledCallsBody {...props} />
    </AddonBoundary>
  );
}

type Dialog =
  | { readonly kind: "create" }
  | { readonly kind: "edit"; readonly call: ScheduledCall }
  | { readonly kind: "cancel"; readonly call: ScheduledCall }
  | { readonly kind: "guest"; readonly call: ScheduledCall };

function ScheduledCallsBody(props: ScheduledCallsViewProps) {
  const { permissions, guestCallsEnabled } = props;
  const calls = useQuery(api.scheduledCalls.list, { limit: SCHEDULED_CALL_LIST_LIMIT }) as
    | readonly ScheduledCall[]
    | undefined;
  const mine = useQuery(api.scheduledCalls.mine, {}) as readonly MyWaiting[] | undefined;
  const waiting = waitingByCall(mine);
  const cancel = useMutation(api.scheduledCalls.cancel);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const [showPast, setShowPast] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const now = useNow(20_000);
  const zone = viewerTimeZone().replace(/_/gu, " ");
  const canSchedule = canScheduleCalls(permissions, true);

  const { upcoming, past } = splitScheduledCalls(calls ?? [], now);
  const upcomingGroups = groupByLocalDay(upcoming, (call) => call.startsAt, now, "asc");
  const pastGroups = groupByLocalDay(past, (call) => call.startsAt, now, "desc");

  return (
    <section className="pane addon-pane" aria-label="Scheduled calls">
      <header className="pane-header relative z-30">
        <IconButton label="Back to chat" size="sm" onClick={props.onBack}>
          <Icon name="chevron-left" size={18} />
        </IconButton>
        <Icon name="calendar" size={18} className="text-text-muted" />
        <h1 className="min-w-0 pane-title">Scheduled calls</h1>
        <span className="flex-1" />
        <span className="text-sm text-text-muted addon-compact:hidden" data-testid="scheduled-zone">
          Times in {zone} ({formatZoneName(now)})
        </span>
        {canSchedule && (
          <Button
            size="sm"
            leading={<Icon name="plus" size={14} />}
            onClick={() => {
              setDialog({ kind: "create" });
            }}
          >
            Schedule
          </Button>
        )}
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[960px] flex-col gap-7 px-6 py-8 addon-compact:gap-4 addon-compact:px-3 addon-compact:py-4">
          <p className="hidden px-1 text-xs text-text-muted addon-compact:block">
            Times in {zone} ({formatZoneName(now)})
          </p>
          {error !== null && (
            <Text tone="danger" size="sm" role="alert">
              {error}
            </Text>
          )}
          {calls === undefined ? (
            <div className="flex justify-center py-16">
              <Spinner label="Loading scheduled calls" />
            </div>
          ) : upcoming.length === 0 && past.length === 0 ? (
            <EmptyState
              icon="calendar"
              title="No scheduled calls"
              description={
                canSchedule
                  ? "Schedule a call and invite people. It opens for joining a little before it starts."
                  : "Calls you are invited to will show up here."
              }
              {...(canSchedule
                ? {
                    action: (
                      <Button
                        onClick={() => {
                          setDialog({ kind: "create" });
                        }}
                      >
                        Schedule a call
                      </Button>
                    ),
                  }
                : {})}
            />
          ) : (
            <>
              <CallSection
                title="Upcoming"
                emptyText="Nothing coming up."
                groups={upcomingGroups}
                waiting={waiting}
                now={now}
                guestLinks={canCreateGuestLinks(permissions, guestCallsEnabled)}
                titles={props.titles}
                onEdit={(call) => {
                  setDialog({ kind: "edit", call });
                }}
                onCancel={(call) => {
                  setDialog({ kind: "cancel", call });
                }}
                onGuest={(call) => {
                  setDialog({ kind: "guest", call });
                }}
              />
              {past.length > 0 && (
                <section className="flex flex-col gap-3">
                  <button
                    type="button"
                    aria-expanded={showPast}
                    onClick={() => {
                      setShowPast((open) => !open);
                    }}
                    className="flex w-fit items-center gap-1 rounded-[6px] text-[13px] font-semibold text-text-muted transition hover:text-text focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    <Icon name={showPast ? "chevron-down" : "chevron-right"} size={14} />
                    Past ({past.length})
                  </button>
                  {showPast && (
                    <CallSection
                      groups={pastGroups}
                      waiting={waiting}
                      now={now}
                      guestLinks={false}
                      titles={props.titles}
                      onEdit={() => undefined}
                      onCancel={() => undefined}
                      onGuest={() => undefined}
                    />
                  )}
                </section>
              )}
            </>
          )}
        </div>
      </div>

      {dialog?.kind === "create" && (
        <ScheduleCallDialog
          editing={null}
          ownUserId={props.ownUserId}
          permissions={permissions}
          guestCallsEnabled={guestCallsEnabled}
          members={props.members}
          roles={props.roles}
          channels={props.channels}
          titles={props.titles}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
      {dialog?.kind === "edit" && (
        <ScheduleCallDialog
          editing={dialog.call satisfies EditableScheduledCall}
          ownUserId={props.ownUserId}
          permissions={permissions}
          guestCallsEnabled={guestCallsEnabled}
          members={props.members}
          roles={props.roles}
          channels={props.channels}
          titles={props.titles}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
      {dialog?.kind === "guest" && (
        <GuestLinkDialog
          target={{ scheduledCallId: dialog.call.id }}
          callId={dialog.call.callId}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
      <ConfirmDialog
        open={dialog?.kind === "cancel"}
        onClose={() => {
          setDialog(null);
        }}
        title="Cancel this call?"
        description={
          dialog?.kind === "cancel"
            ? `“${dialog.call.title}” will be cancelled and its room closed if it is open. Invitees will see it as cancelled.`
            : ""
        }
        confirmLabel="Cancel call"
        cancelLabel="Keep it"
        variant="danger"
        onConfirm={() => {
          const target = dialog;
          setDialog(null);
          if (target?.kind !== "cancel") {
            return;
          }
          setError(null);
          void cancel({ scheduledCallId: target.call.id as never }).catch((cause: unknown) => {
            setError(
              cause instanceof Error && cause.message.length > 0
                ? cause.message
                : "Could not cancel the call. Try again.",
            );
          });
        }}
      />
    </section>
  );
}

function CallSection(props: {
  readonly title?: string;
  readonly emptyText?: string;
  readonly groups: ReturnType<typeof groupByLocalDay<ScheduledCall>>;
  readonly waiting: ReadonlyMap<string, MyWaiting>;
  readonly now: number;
  readonly guestLinks: boolean;
  readonly titles: ReadonlyMap<string, string>;
  readonly onEdit: (call: ScheduledCall) => void;
  readonly onCancel: (call: ScheduledCall) => void;
  readonly onGuest: (call: ScheduledCall) => void;
}) {
  const { title, groups } = props;
  return (
    <section className="flex flex-col gap-5">
      {title !== undefined && (
        <h2 className="text-xl font-semibold tracking-heading text-text">{title}</h2>
      )}
      {groups.length === 0 && props.emptyText !== undefined && (
        <Text tone="muted" size="sm">
          {props.emptyText}
        </Text>
      )}
      {groups.map((group) => (
        <div key={group.key} className="flex flex-col gap-2">
          <h3 className="flex items-center gap-2 text-base font-semibold text-text">
            {group.label}
            <span aria-hidden="true" className="text-xs font-medium tabular-nums text-text-muted">
              {group.items.length}
            </span>
          </h3>
          <ul className="divide-y divide-border/75 rounded-card border border-border bg-surface-2">
            {group.items.map((call) => (
              <CallRow key={call.id} call={call} {...props} waiting={props.waiting.get(call.id)} />
            ))}
          </ul>
        </div>
      ))}
    </section>
  );
}

function CallRow({
  call,
  now,
  waiting,
  guestLinks,
  titles,
  onEdit,
  onCancel,
  onGuest,
}: {
  readonly call: ScheduledCall;
  readonly now: number;
  readonly waiting: MyWaiting | undefined;
  readonly guestLinks: boolean;
  readonly titles: ReadonlyMap<string, string>;
  readonly onEdit: (call: ScheduledCall) => void;
  readonly onCancel: (call: ScheduledCall) => void;
  readonly onGuest: (call: ScheduledCall) => void;
}) {
  const voice = useVoice();
  const enter = useMutation(api.scheduledCalls.enter);
  const leave = useMutation(api.scheduledCalls.leave);
  const [joining, setJoining] = useState(false);
  const [joinError, setJoinError] = useState<string | null>(null);
  const state = scheduledJoinState(call, now);
  const mode = rowMode(call, waiting, now);
  const actions = canEditScheduledCall(call);
  const where =
    call.channelId !== null
      ? (titles.get(call.channelId) ?? "A channel")
      : `${call.inviteeUserIds.length + call.inviteeRoleIds.length} invited`;
  const hintId = `scheduled-hint-${call.id}`;
  const watchWaiting =
    call.canManageWaiting === true &&
    (call.status === "open" || call.opensAt - now <= WAITING_WATCH_WINDOW_MS) &&
    (call.status === "open" || call.status === "scheduled");

  const fail = (cause: unknown, fallback: string) => {
    setJoinError(
      callRefusalMessage(cause) ??
        (cause instanceof Error && cause.message.length > 0 ? cause.message : fallback),
    );
  };

  const join = () => {
    setJoining(true);
    setJoinError(null);
    void voice
      .joinScheduledCall(call.id, call.title)
      .then((result) => {
        if (!result.ok) {
          setJoinError(result.message);
        }
      })
      .finally(() => {
        setJoining(false);
      });
  };

  /** Wait in (or ask into) the waiting room; joins straight away when allowed. */
  const knock = () => {
    setJoining(true);
    setJoinError(null);
    void enter({ scheduledCallId: call.id as never })
      .then((result) => {
        if (result.state === "join") {
          join();
        } else if (result.state === "declined") {
          setJoinError("A host declined your request. You can ask again in a minute.");
        }
      })
      .catch((cause: unknown) => {
        fail(cause, "Could not ask to join. Try again.");
      })
      .finally(() => {
        setJoining(false);
      });
  };

  const stopWaiting = () => {
    setJoinError(null);
    void leave({ scheduledCallId: call.id as never }).catch((cause: unknown) => {
      fail(cause, "Could not leave the waiting room. Try again.");
    });
  };

  return (
    <li
      className="grid grid-cols-[124px_minmax(0,1fr)] items-start gap-x-5 gap-y-2 p-5 addon-compact:grid-cols-1 addon-compact:p-4"
      data-testid={`scheduled-call-${call.id}`}
    >
      <div className="flex flex-col gap-1 text-sm tabular-nums text-text-muted addon-compact:flex-row addon-compact:items-baseline">
        <span className="text-base font-semibold text-text">{formatLocalTime(call.startsAt)}</span>
        {call.durationMinutes !== null && (
          <span>to {formatLocalTime(call.startsAt + call.durationMinutes * 60_000)}</span>
        )}
      </div>
      <div className="min-w-0 space-y-2">
        <div className="flex flex-wrap items-start gap-x-3 gap-y-3">
          <div className="min-w-0 flex-1 basis-[188px]">
            <div className="flex items-center gap-2">
              <h4 className="min-w-0 text-lg font-semibold leading-snug tracking-heading text-text">
                {call.title}
              </h4>
              {call.status === "open" && <Badge tone="success">Open now</Badge>}
              {call.status === "cancelled" && <Badge tone="danger">Cancelled</Badge>}
              {call.status === "ended" && <Badge>Ended</Badge>}
              {call.inviteOnly === true && call.channelId !== null && <Badge>Invite only</Badge>}
            </div>
            <p className="mt-1 flex min-w-0 items-center gap-1.5 text-sm text-text-muted">
              <Icon name={call.channelId === null ? "users" : "hash"} size={14} />
              <span className="truncate">{where}</span>
            </p>
            {call.description.length > 0 && (
              <p className="mt-2 line-clamp-2 text-sm text-text-muted">{call.description}</p>
            )}
          </div>
          <div className="flex max-w-full flex-wrap items-center gap-1.5 addon-compact:w-full">
            {guestLinks && (call.status === "scheduled" || call.status === "open") && (
              <IconButton
                label={`Invite a guest to ${call.title}`}
                size="sm"
                onClick={() => {
                  onGuest(call);
                }}
              >
                <Icon name="link" size={15} />
              </IconButton>
            )}
            {actions.edit && (
              <IconButton
                label={`Edit ${call.title}`}
                size="sm"
                onClick={() => {
                  onEdit(call);
                }}
              >
                <Icon name="pencil" size={15} />
              </IconButton>
            )}
            {actions.cancel && (
              <IconButton
                label={`Cancel ${call.title}`}
                size="sm"
                variant="danger"
                onClick={() => {
                  onCancel(call);
                }}
              >
                <Icon name="x" size={15} />
              </IconButton>
            )}
            <JoinButtons
              mode={mode}
              joining={joining}
              canConnect={voice.canConnect}
              hintId={state.kind === "not-open" ? hintId : undefined}
              onJoin={join}
              onKnock={knock}
              onLeave={stopWaiting}
            />
          </div>
        </div>
        <RowNotices mode={mode} state={state} hintId={hintId} voice={voice} joinError={joinError} />
        {call.canManageWaiting === true && (
          <RowWaitingControls scheduledCallId={call.id} enabled={watchWaiting} />
        )}
      </div>
    </li>
  );
}

/** The row's join, wait, ask and leave buttons for the viewer's current mode. */
function JoinButtons({
  mode,
  joining,
  canConnect,
  hintId,
  onJoin,
  onKnock,
  onLeave,
}: {
  readonly mode: RowMode;
  readonly joining: boolean;
  readonly canConnect: boolean;
  readonly hintId: string | undefined;
  readonly onJoin: () => void;
  readonly onKnock: () => void;
  readonly onLeave: () => void;
}) {
  const joinsEarly = mode.kind === "join-early";
  const canJoinNow = mode.kind === "join" || joinsEarly || mode.kind === "not-open";
  const stalled = mode.kind === "not-open" || joining || !canConnect;
  return (
    <>
      {canJoinNow && (
        <Button
          className="addon-compact:ml-auto"
          size="sm"
          // Primary's disabled style is neutral gray; green only when pressable.
          variant={stalled && !joining ? "primary" : "success"}
          loading={joining}
          disabled={stalled}
          aria-describedby={hintId}
          leading={<Icon name="phone" size={14} />}
          onClick={onJoin}
        >
          {joinsEarly ? "Join early" : "Join"}
        </Button>
      )}
      {(mode.kind === "wait" || mode.kind === "ask" || mode.kind === "declined") && (
        <Button
          className="addon-compact:ml-auto"
          size="sm"
          variant={mode.kind === "wait" ? "success" : "secondary"}
          loading={joining}
          disabled={joining || !canConnect}
          aria-describedby={hintId}
          leading={<Icon name={mode.kind === "wait" ? "phone" : "users"} size={14} />}
          onClick={onKnock}
        >
          {mode.kind === "wait"
            ? "Wait to join"
            : mode.kind === "declined"
              ? "Ask again"
              : "Ask to join"}
        </Button>
      )}
      {mode.kind === "waiting" && (
        <Button className="addon-compact:ml-auto" size="sm" variant="secondary" onClick={onLeave}>
          Leave
        </Button>
      )}
    </>
  );
}

/** The hint under a call that has not opened yet, worded for the viewer's mode. */
function notOpenHint(
  mode: RowMode,
  state: { readonly opensAt: number; readonly opensInMs: number },
): string {
  const at = formatLocalTime(state.opensAt);
  const inTime = formatOpensIn(state.opensInMs);
  if (mode.kind === "join-early") {
    return `Opens to everyone at ${at} (${inTime}). As an administrator, you can join now.`;
  }
  if (mode.kind === "wait") {
    return `Opens at ${at} (${inTime}). Wait here and you’ll join automatically.`;
  }
  return `This call hasn’t started yet. It opens at ${at} (${inTime})`;
}

/** The viewer's own waiting-room status line, when they are waiting or were declined. */
function WaitingStatus({ mode }: { readonly mode: RowMode }) {
  if (mode.kind === "declined") {
    return (
      <p role="status" className="text-[12px] text-danger" data-testid="scheduled-waiting-status">
        A host declined your request
      </p>
    );
  }
  if (mode.kind !== "waiting") {
    return null;
  }
  const text =
    mode.waitingKind === "knock"
      ? "Waiting for a host to let you in"
      : `You’ll join automatically when it opens at ${formatLocalTime(mode.opensAt)}`;
  return (
    <p role="status" className="text-[12px] text-text-muted" data-testid="scheduled-waiting-status">
      {text}
    </p>
  );
}

/** Status lines under a row: waiting, declined, not-open hints and join errors. */
function RowNotices({
  mode,
  state,
  hintId,
  voice,
  joinError,
}: {
  readonly mode: RowMode;
  readonly state: ScheduledJoinState;
  readonly hintId: string;
  readonly voice: { readonly canConnect: boolean; readonly policy: { readonly enabled: boolean } };
  readonly joinError: string | null;
}) {
  return (
    <>
      <WaitingStatus mode={mode} />
      {state.kind === "not-open" && mode.kind !== "waiting" && (
        <p id={hintId} className="text-[12px] text-text-muted" data-testid="scheduled-not-open">
          {notOpenHint(mode, state)}
        </p>
      )}
      {!voice.canConnect && state.kind !== "cancelled" && state.kind !== "ended" && (
        <p className="text-[12px] text-text-muted">
          {voice.policy.enabled
            ? "You do not have permission to join calls."
            : "Voice and video calls are disabled in this workspace."}
        </p>
      )}
      {joinError !== null && (
        <p role="alert" className="text-[12px] text-danger">
          {joinError}
        </p>
      )}
    </>
  );
}
