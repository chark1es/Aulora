import { highlightMatches } from "@aulora/core";
import { Badge, Button, cn, EmptyState, Icon, IconButton, SearchInput } from "@aulora/ui-web";
import { type ReactNode, useRef, useState } from "react";
import { FolderRow, Menu, TagMenu } from "./NotesLibraryMenus";
import {
  folderPath,
  type NoteFolder,
  type NoteSummary,
  ROOT,
  relativeTime,
  UNFILED,
} from "./types";
import type { NotesController } from "./use-notes";

/** The query terms highlighted inside a row’s snippet. */
function HighlightedText({ text, query }: { text: string; query: string }) {
  const trimmed = query.trim();
  if (trimmed === "") return <>{text}</>;
  return (
    <>
      {highlightMatches(text, trimmed).map((segment, index) =>
        segment.match ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: segments are positional text runs
          <mark key={index} className="rounded-[3px] bg-accent-soft px-px text-accent-text">
            {segment.text}
          </mark>
        ) : (
          // biome-ignore lint/suspicious/noArrayIndexKey: segments are positional text runs
          <span key={index}>{segment.text}</span>
        ),
      )}
    </>
  );
}

/** The folder path label shown on a flat search result row. */
function NoteFolderPath({ ctl, note }: { ctl: NotesController; note: NoteSummary }) {
  if (!ctl.searching && !ctl.showAllNotes) return null;
  const names = folderPath(ctl.folders, note.folderId ?? UNFILED).map((folder) => folder.name);
  return (
    <span className="flex items-center gap-1 truncate text-xs text-text-muted">
      <Icon name="grid" size={11} />
      {names.length > 0 ? names.join(" › ") : "Unfiled"}
    </span>
  );
}

function NoteRow({ ctl, note, now }: { ctl: NotesController; note: NoteSummary; now: number }) {
  const active = ctl.noteId === note.id;
  const snippet = ctl.hitById.get(note.id)?.snippet ?? note.preview;
  const tags = note.tagIds
    .map((id) => ctl.tags.find((tag) => tag.id === id))
    .filter((tag): tag is NonNullable<typeof tag> => tag !== undefined);
  return (
    <li>
      <button
        type="button"
        aria-current={active ? "page" : undefined}
        aria-label={`Open note ${note.title}`}
        onClick={() => {
          ctl.openNote(note.id);
        }}
        className={cn(
          "flex w-full items-start gap-3 rounded-lg px-3 py-3 text-left transition-colors",
          active ? "bg-accent-soft" : "hover:bg-surface-3",
        )}
      >
        <Icon
          name="note"
          size={16}
          className={cn("mt-0.5 shrink-0", active ? "text-accent-text" : "text-text-muted")}
        />
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="flex items-center gap-2">
            <span
              className={cn(
                "min-w-0 flex-1 truncate text-base font-medium",
                active ? "text-accent-text" : "text-text",
              )}
            >
              {note.title.trim().length > 0 ? note.title : "Untitled note"}
            </span>
            {note.archived && (
              <Badge size="sm" tone="neutral" className="uppercase tracking-wide">
                Archived
              </Badge>
            )}
          </span>
          {snippet !== undefined && snippet.length > 0 && (
            <span
              className={cn(
                "text-sm leading-5 text-text-muted",
                ctl.searching ? "line-clamp-2" : "truncate",
              )}
            >
              <HighlightedText text={snippet} query={ctl.query} />
            </span>
          )}
          <NoteFolderPath ctl={ctl} note={note} />
          {tags.length > 0 && (
            <span className="flex flex-wrap items-center gap-1.5">
              {tags.slice(0, 3).map((tag) => (
                <span
                  key={tag.id}
                  className="inline-flex min-w-0 max-w-[110px] items-center gap-1.5 text-xs text-text-muted"
                >
                  <span
                    className="h-1.5 w-1.5 shrink-0 rounded-full"
                    style={{ backgroundColor: tag.color }}
                  />
                  <span className="truncate">{tag.name}</span>
                </span>
              ))}
            </span>
          )}
        </span>
        <span className="shrink-0 text-xs leading-5 tabular-nums text-text-muted">
          {relativeTime(note.updatedAt, now)}
        </span>
      </button>
    </li>
  );
}

function countNotes(ctl: NotesController) {
  const tagCounts = new Map<string, number>();
  for (const note of ctl.notes) {
    if (note.archived !== ctl.showArchived) continue;
    for (const id of note.tagIds) tagCounts.set(id, (tagCounts.get(id) ?? 0) + 1);
  }
  return { tagCounts };
}

interface LibraryMenuProps {
  readonly ctl: NotesController;
  readonly onClose: () => void;
}

interface LibraryMenuItemProps {
  icon: ReactNode;
  label: string;
  onSelect: () => void;
}

function LibraryMenuItem({ icon, label, onSelect }: LibraryMenuItemProps) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onSelect}
      className="flex w-full items-center gap-2 rounded-[7px] px-2.5 py-1.5 text-left text-[13px] text-text transition hover:bg-surface-3"
    >
      {icon}
      {label}
    </button>
  );
}

/** What the split button’s chevron offers: a note, a folder, a subfolder of the open one. */
function NewNoteMenu({ ctl, onClose }: LibraryMenuProps) {
  const folder = ctl.currentFolder;
  const then = (action: () => void) => () => {
    onClose();
    action();
  };
  return (
    <Menu open onClose={onClose} className="right-0 top-[calc(100%+2px)] w-44 p-1">
      <LibraryMenuItem
        icon={<Icon name="note" size={14} />}
        label="New note"
        onSelect={then(() => void ctl.createNote())}
      />
      <LibraryMenuItem
        icon={<Icon name="plus" size={14} />}
        label="New folder"
        onSelect={then(() => {
          ctl.newFolderInView();
        })}
      />
      {folder !== undefined && (
        <LibraryMenuItem
          icon={<Icon name="plus" size={14} />}
          label="New subfolder"
          onSelect={then(() => {
            ctl.setFolderDialog({ mode: "new", parentId: folder.id });
          })}
        />
      )}
    </Menu>
  );
}

/** The 'New note' split button: a primary click plus a small creation menu. */
export function NewNoteButton({ ctl }: { ctl: NotesController }) {
  const [open, setOpen] = useState(false);
  const variant = ctl.noteId === undefined ? "primary" : "secondary";
  return (
    <div className="relative flex items-center">
      <Button
        size="sm"
        variant={variant}
        className="rounded-r-none"
        leading={<Icon name="plus" size={14} />}
        loading={ctl.busy}
        onClick={() => void ctl.createNote()}
      >
        New note
      </Button>
      <Button
        size="sm"
        variant={variant}
        className={cn(
          "rounded-l-none px-1.5",
          variant === "primary" ? "border-l border-current/25" : "border-l-0",
        )}
        aria-label="New note options"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => {
          setOpen((value) => !value);
        }}
      >
        <Icon name="chevron-down" size={14} />
      </Button>
      {open && (
        <NewNoteMenu
          ctl={ctl}
          onClose={() => {
            setOpen(false);
          }}
        />
      )}
    </div>
  );
}

function LibrarySearch({ ctl }: { ctl: NotesController }) {
  return (
    <SearchInput
      label="Search notes"
      placeholder="Search notes"
      value={ctl.query}
      onChange={ctl.setQuery}
      size={ctl.noteId === undefined ? "md" : "sm"}
    />
  );
}

function LibraryBreadcrumbs({ ctl }: { ctl: NotesController }) {
  const path = folderPath(ctl.folders, ctl.folderId);
  const crumb =
    "min-w-0 truncate rounded-[6px] px-1.5 py-0.5 transition hover:bg-surface-3 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent";
  return (
    <nav className="flex min-w-0 items-center gap-1 text-[12px]" aria-label="Current folder">
      <div className="flex min-w-0 flex-1 items-center">
        {path.length > 0 && (
          <IconButton
            label="Up one folder"
            size="sm"
            onClick={() => {
              ctl.openFolder(path.at(-2)?.id ?? ROOT);
            }}
          >
            <Icon name="chevron-left" size={14} />
          </IconButton>
        )}
        <button
          type="button"
          onClick={() => {
            ctl.openFolder(ROOT);
          }}
          className={cn(crumb, path.length === 0 ? "font-semibold text-text" : "text-text-muted")}
        >
          Notes
        </button>
        {path.map((folder, index) => (
          <span key={folder.id} className="flex min-w-0 items-center gap-1">
            <span className="shrink-0 text-text-muted">›</span>
            <button
              type="button"
              onClick={() => {
                ctl.openFolder(folder.id);
              }}
              className={cn(
                crumb,
                index === path.length - 1 ? "text-text" : "text-text-muted hover:text-text",
              )}
            >
              {folder.name}
            </button>
          </span>
        ))}
      </div>
    </nav>
  );
}

function ScopeMenu({ ctl, onClose }: LibraryMenuProps) {
  return (
    <Menu open onClose={onClose} className="left-0 top-full w-44">
      <LibraryMenuItem
        label="Library"
        icon={<Icon name="folder" size={15} />}
        onSelect={() => {
          onClose();
          ctl.openFolder(ROOT);
        }}
      />
      <LibraryMenuItem
        label="Unfiled"
        icon={<Icon name="file" size={15} />}
        onSelect={() => {
          onClose();
          ctl.openFolder(UNFILED);
        }}
      />
      <LibraryMenuItem
        label="All notes"
        icon={<Icon name="grid" size={15} />}
        onSelect={() => {
          onClose();
          ctl.setShowAllNotes(true);
        }}
      />
    </Menu>
  );
}

function LibraryActions({
  ctl,
  onClose,
  onManage,
}: LibraryMenuProps & { readonly onManage: () => void }) {
  return (
    <Menu open onClose={onClose} className="right-0 top-full w-48">
      <LibraryMenuItem
        label={ctl.showArchived ? "Show active notes" : "Archived"}
        icon={<Icon name="archive" size={15} />}
        onSelect={() => {
          onClose();
          ctl.setShowArchived(!ctl.showArchived);
        }}
      />
      {ctl.canEdit && (
        <LibraryMenuItem
          label="Add tag"
          icon={<Icon name="plus" size={15} />}
          onSelect={() => {
            onClose();
            ctl.setTagDialog({ mode: "new" });
          }}
        />
      )}
      {(ctl.canEdit || ctl.canDelete) && (
        <LibraryMenuItem
          label="Manage tags"
          icon={<Icon name="label" size={15} />}
          onSelect={onManage}
        />
      )}
    </Menu>
  );
}

function TagFilterButton({
  ctl,
  open,
  onClick,
}: {
  readonly ctl: NotesController;
  readonly open: boolean;
  readonly onClick: () => void;
}) {
  const selectedTag = ctl.tags.find((tag) => tag.id === ctl.tagId);
  return (
    <Button
      size="sm"
      variant="ghost"
      className="min-w-0 gap-1 px-2"
      aria-haspopup="menu"
      aria-expanded={open}
      onClick={onClick}
    >
      {selectedTag && (
        <span
          className="size-2 shrink-0 rounded-full"
          style={{ backgroundColor: selectedTag.color }}
        />
      )}
      <span className="truncate">{selectedTag?.name ?? "Tags"}</span>
      <Icon name="chevron-down" size={13} className="shrink-0" />
    </Button>
  );
}

/** Keep the same filter row in the full library and beside an open note. */
function LibraryFilters({ ctl, countLabel }: { ctl: NotesController; countLabel: string }) {
  const [menu, setMenu] = useState<"scope" | "tags" | "actions" | "manage" | null>(null);
  const options = useRef<HTMLButtonElement>(null);
  const close = () => {
    setMenu(null);
  };
  const scope = ctl.showAllNotes ? "All notes" : ctl.folderId === UNFILED ? "Unfiled" : "Library";
  return (
    <div className="relative mb-3 flex min-w-0 items-center gap-1 border-b border-border pb-2">
      <Button
        size="sm"
        variant="ghost"
        aria-haspopup="menu"
        aria-expanded={menu === "scope"}
        onClick={() => {
          setMenu("scope");
        }}
      >
        {scope} <Icon name="chevron-down" size={13} />
      </Button>
      {ctl.tags.length > 0 && (
        <TagFilterButton
          ctl={ctl}
          open={menu === "tags"}
          onClick={() => {
            setMenu("tags");
          }}
        />
      )}
      <span className="ml-auto shrink-0 text-xs tabular-nums text-text-muted">
        {ctl.showArchived ? "Archived" : countLabel}
      </span>
      <IconButton
        size="sm"
        ref={options}
        label="Library options"
        aria-haspopup="menu"
        aria-expanded={menu === "actions" || menu === "manage"}
        onClick={() => {
          setMenu("actions");
        }}
      >
        <Icon name="more-horizontal" size={16} />
      </IconButton>
      {menu === "scope" && <ScopeMenu ctl={ctl} onClose={close} />}
      {menu === "actions" && (
        <LibraryActions
          ctl={ctl}
          onClose={close}
          onManage={() => {
            options.current?.focus();
            setMenu("manage");
          }}
        />
      )}
      {(menu === "tags" || menu === "manage") && (
        <Menu
          open
          onClose={close}
          className={cn("top-full w-60 max-w-full", menu === "tags" ? "left-0" : "right-0")}
        >
          <TagMenu ctl={ctl} manage={menu === "manage"} counts={countNotes(ctl)} onClose={close} />
        </Menu>
      )}
    </div>
  );
}

function LibraryBody({ ctl, now }: { ctl: NotesController; now: number }) {
  const total = ctl.visible.length;
  const showFolders = ctl.visibleFolders.length > 0;
  if (total === 0 && !showFolders) {
    return (
      <EmptyState
        size="sm"
        className="px-3 py-12"
        title={
          ctl.searching
            ? "No notes match your search"
            : ctl.showArchived
              ? "No archived notes"
              : "No notes here yet"
        }
        description={
          ctl.searching
            ? "Try a different search or clear the filters."
            : ctl.showArchived
              ? "Notes you archive are kept here until you restore or delete them."
              : "Notes are written in Markdown and can be filed into folders and tagged."
        }
      />
    );
  }
  const emptyLabel = ctl.searching
    ? "No notes match your search."
    : ctl.showArchived
      ? "No archived notes here."
      : "This folder is empty.";
  return (
    <>
      {showFolders && (
        <ul
          aria-label="Folders"
          className="mb-4 grid grid-cols-[repeat(auto-fill,minmax(min(100%,210px),1fr))] gap-2"
        >
          {ctl.visibleFolders.map((folder: NoteFolder) => (
            <FolderRow key={folder.id} ctl={ctl} folder={folder} now={now} />
          ))}
        </ul>
      )}
      <ul aria-label="Notes" className="divide-y divide-border/60">
        {total > 0 ? (
          ctl.visible.map((note) => <NoteRow key={note.id} ctl={ctl} note={note} now={now} />)
        ) : (
          <li className="px-3 py-6 text-center text-[12px] text-text-muted">{emptyLabel}</li>
        )}
      </ul>
    </>
  );
}

export function NotesLibrary({ ctl }: { ctl: NotesController }) {
  const now = Date.now();
  const total = ctl.visible.length;
  const countLabel = `${total} ${total === 1 ? "note" : "notes"}`;
  // The roomy, scannable list is the default; it narrows to a column only once
  // a note is open beside it.
  const open = ctl.noteId !== undefined;

  return (
    <aside
      className={cn(
        "min-h-0 shrink-0 flex-col border-border",
        open
          ? "hidden w-[304px] border-r addon-split:flex"
          : "mx-auto flex w-full max-w-[960px] addon-split:px-3 addon-split:pt-5",
      )}
      aria-label="Notes"
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-4">
        <div className="sticky top-0 z-10 bg-surface-1 py-3">
          <LibrarySearch ctl={ctl} />
        </div>
        <LibraryFilters ctl={ctl} countLabel={countLabel} />
        {ctl.currentFolder && !ctl.showAllNotes && !ctl.searching && (
          <div className="mb-2">
            <LibraryBreadcrumbs ctl={ctl} />
          </div>
        )}
        <LibraryBody ctl={ctl} now={now} />
      </div>
    </aside>
  );
}
