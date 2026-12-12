import { Icon, type IconProps, Spinner, Switch, Text } from "@aulora/ui-web";
import { useMutation, useQuery } from "convex/react";
import { useState } from "react";
import { api } from "../../../../../packages/convex/convex/_generated/api";
import { AdminPageHeader } from "./AdminPageHeader";
import { SettingsGroup } from "./SettingsGroup";
import { TranscriptionSettings } from "./TranscriptionSettings";

interface AddonToggleProps {
  icon: IconProps["name"];
  label: string;
  description: string;
  checked: boolean;
  disabled?: boolean;
  // eslint-disable-next-line no-unused-vars -- base rule treats TypeScript callback parameters as variables
  onToggle: (enabled: boolean) => Promise<unknown>;
  failureMessage: string;
}

/** One addon switch, with its own in-flight and error state. */
function AddonToggle({
  icon,
  label,
  description,
  checked,
  disabled = false,
  onToggle,
  failureMessage,
}: AddonToggleProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <div className="grid grid-cols-[auto_minmax(0,1fr)_auto] items-start gap-x-3 gap-y-1.5 py-4">
      <Icon name={icon} size={18} className="mt-0.5 text-text-muted" />
      <div>
        <h3 className="text-base font-semibold text-text">{label}</h3>
        <p className="mt-1 max-w-[64ch] text-sm leading-5 text-text-muted">{description}</p>
      </div>
      <Switch
        bare
        checked={checked}
        disabled={busy || disabled}
        label={label}
        onChange={(enabled) => {
          setBusy(true);
          setError(null);
          void onToggle(enabled)
            .catch((cause: unknown) => {
              setError(cause instanceof Error ? cause.message : failureMessage);
            })
            .finally(() => {
              setBusy(false);
            });
        }}
      />
      {error !== null && (
        <Text role="alert" tone="danger" size="sm" className="col-start-2 col-end-4">
          {error}
        </Text>
      )}
    </div>
  );
}

/** What enabling an addon does to permissions and data, under the toggles. */
function AddonNotes() {
  return (
    <div className="flex flex-col gap-3 text-sm leading-5 text-text-muted">
      <p>
        All addons are off by default. Turning one off keeps its data. Turning off Kanban also stops
        work timers.
      </p>
      <details>
        <summary className="w-fit cursor-pointer rounded-sm font-medium text-text">
          Permissions and roles
        </summary>
        <div className="mt-3 flex flex-col gap-3 border-l-2 border-border pl-4">
          <p>
            Grant View Kanban, Edit Kanban, Comment on Kanban and Manage Kanban permissions in
            Roles. Existing roles keep their permissions. Board managers can access all private
            boards.
          </p>
          <p>
            Grant View Notes, Create Notes, Edit Notes, Delete Notes and Manage Notes permissions in
            Roles. Existing roles keep their permissions.
          </p>
          <p>
            Calls addons add permissions under Calls in Roles: Start transcription, View
            transcripts, Manage transcription, Create guest links, Manage guest access, Schedule
            calls, Manage scheduled calls and View scheduled calls. Only View scheduled calls is
            granted to everyone, once, when Scheduled calls first exists. Owners and administrators
            hold all of them.
          </p>
        </div>
      </details>
    </div>
  );
}

export function AddonsSettings({
  canManageWorkspace,
  canManageTranscription = false,
}: {
  canManageWorkspace: boolean;
  canManageTranscription?: boolean;
}) {
  const config = useQuery(api.server.settings, canManageWorkspace ? {} : "skip");
  const addons = useQuery(api.addons.status, {});
  const setKanbanEnabled = useMutation(api.kanban.setEnabled);
  const setNotesEnabled = useMutation(api.workspaceNotes.setEnabled);
  const setAddonEnabled = useMutation(api.addons.setEnabled);
  if (!canManageWorkspace && !canManageTranscription) {
    return (
      <div data-testid="settings-addons">
        <AdminPageHeader
          title="Addons"
          description="Choose which optional tools are available in this workspace."
        />
        <Text tone="muted">You need Manage workspace permission to change addons.</Text>
      </div>
    );
  }
  if (canManageWorkspace && !config) {
    return <Spinner label="Loading addons" />;
  }
  // The calls switches stay disabled until their state arrives, so the page never flickers.
  const loaded = addons !== undefined;
  const flags = {
    transcription: addons?.transcription ?? false,
    guestCalls: addons?.guestCalls ?? false,
    scheduledCalls: addons?.scheduledCalls ?? false,
  };
  return (
    <div className="flex flex-col gap-8" data-testid="settings-addons">
      <AdminPageHeader
        title="Addons"
        description="Choose which optional tools are available in this workspace."
      />

      {canManageWorkspace && config && (
        <div className="flex flex-col gap-6">
          <SettingsGroup title="Tools">
            <AddonToggle
              icon="kanban"
              label="Kanban"
              description="Track tasks, checklists and work timers on shared or private boards."
              checked={config.settings.kanbanEnabled ?? false}
              onToggle={(enabled) => setKanbanEnabled({ enabled })}
              failureMessage="Could not change Kanban. Try again."
            />
            <AddonToggle
              icon="note"
              label="Notes"
              description="Write and organize shared Markdown notes with folders, tags and version history."
              checked={config.settings.notesEnabled ?? false}
              onToggle={(enabled) => setNotesEnabled({ enabled })}
              failureMessage="Could not change Notes. Try again."
            />
          </SettingsGroup>
          <SettingsGroup title="Calls">
            <AddonToggle
              icon="message"
              label="Transcription"
              description="Transcribe calls and generate summaries. Everyone sees a notice and can opt out of sharing audio. Requires the transcriber service and a downloaded model."
              checked={flags.transcription}
              disabled={!loaded}
              onToggle={(enabled) => setAddonEnabled({ addon: "transcription", enabled })}
              failureMessage="Could not change Transcription. Try again."
            />
            <AddonToggle
              icon="link"
              label="Guest calls"
              description="Invite guests by link. They wait for admission and can only access the call."
              checked={flags.guestCalls}
              disabled={!loaded}
              onToggle={(enabled) => setAddonEnabled({ addon: "guestCalls", enabled })}
              failureMessage="Could not change Guest calls. Try again."
            />
            <AddonToggle
              icon="calendar"
              label="Scheduled calls"
              description="Plan calls in the Scheduled tab. Participants can join shortly before the start time."
              checked={flags.scheduledCalls}
              disabled={!loaded}
              onToggle={(enabled) => setAddonEnabled({ addon: "scheduledCalls", enabled })}
              failureMessage="Could not change Scheduled calls. Try again."
            />
          </SettingsGroup>
          <AddonNotes />
        </div>
      )}

      {canManageTranscription && flags.transcription && <TranscriptionSettings />}
      {canManageTranscription && loaded && !flags.transcription && !canManageWorkspace && (
        <Text tone="muted">
          Transcription is switched off. Someone with Manage workspace permission can turn it on.
        </Text>
      )}
    </div>
  );
}
