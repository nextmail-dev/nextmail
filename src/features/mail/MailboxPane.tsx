import { formatCommandError } from "@/app/commandErrors";
import { isDemoMode } from "@/app/demo/session";
import {
  Archive,
  ChevronDown,
  ChevronRight,
  FilePenLine,
  Folder,
  FolderInput,
  FolderPlus,
  Inbox,
  Mail,
  MailCheck,
  MailPlus,
  Pencil,
  RefreshCw,
  Send,
  Settings,
  ShieldAlert,
  Star,
  Trash2,
  UsersRound,
} from "lucide-react";
import { useCallback, useEffect, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { useTranslation } from "react-i18next";

import { normalizeCommandError } from "@/app/api";
import { reportCaughtError } from "@/app/errorReporting";
import type { MailboxRole, MailboxSummary, SyncProgress } from "@/app/types";
import { Alert } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { EmptyState } from "@/components/ui/empty-state";
import { Inline, Stack } from "@/components/ui/layout";
import { OverlayScrollArea } from "@/components/ui/overlay-scroll-area";
import { Progress } from "@/components/ui/progress";
import { LabelText, Text } from "@/components/ui/typography";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  MailboxFolderDialog,
  type MailboxDialogAction,
} from "./MailboxFolderDialog";
import { MailDragBoundary, MailboxDragTarget, useMailDragState } from "./mail-drag";
import { reorderMailboxHierarchy } from "./mailbox-order";
import { STARRED_MAILBOX_ID, UNREAD_MAILBOX_ID } from "./mail-query-keys";

interface MailboxPaneProps {
  mailboxes: MailboxSummary[];
  selectedMailboxId: string;
  onSelect: (mailboxId: string) => void;
  progress?: SyncProgress;
  error?: unknown;
  onCompose: () => void;
  contactsSelected?: boolean;
  onSelectContacts?: () => void;
  onReceive: () => void;
  receiving: boolean;
  folderActionBusy?: boolean;
  onCreateFolder?: (parentMailboxId: string | null, name: string) => Promise<void>;
  onRenameFolder?: (mailboxId: string, name: string) => Promise<void>;
  onMoveFolder?: (
    mailboxId: string,
    destinationParentMailboxId: string | null,
  ) => Promise<void>;
  onDeleteFolder?: (mailboxId: string) => Promise<void>;
  onMarkFolderAllRead?: (mailboxId: string) => Promise<void>;
  onSetFavorite?: (mailboxId: string, favorite: boolean) => Promise<void>;
  onMarkAllUnreadRead?: () => Promise<void>;
  onReorderFolders?: (orderedMailboxIds: string[]) => Promise<void>;
  onOpenSettings: () => void;
  collapsed?: boolean;
  showProgress?: boolean;
}

export function MailboxPane(props: MailboxPaneProps) {
  return <MailDragBoundary><MailboxPaneContent {...props} /></MailDragBoundary>;
}

function MailboxPaneContent({
  mailboxes,
  selectedMailboxId,
  onSelect,
  progress,
  error,
  onCompose,
  contactsSelected = false,
  onSelectContacts = () => {},
  onReceive,
  receiving,
  folderActionBusy = false,
  onCreateFolder = async () => {},
  onRenameFolder = async () => {},
  onMoveFolder = async () => {},
  onDeleteFolder = async () => {},
  onMarkFolderAllRead = async () => {},
  onSetFavorite = async () => {},
  onMarkAllUnreadRead = async () => {},
  onReorderFolders = async () => {},
  onOpenSettings,
  collapsed = false,
  showProgress = false,
}: MailboxPaneProps) {
  const { t } = useTranslation();
  const [collapsedFolderIds, setCollapsedFolderIds] = useState<Set<string>>(() => new Set());
  const [folderDialogAction, setFolderDialogAction] = useState<MailboxDialogAction | null>(null);
  const [favoriteSelectionId, setFavoriteSelectionId] = useState<string | null>(null);
  const activeSync = showProgress && progress && !["idle", "complete", "failed"].includes(progress.phase);
  const percentage = progress?.phase === "summaries" && progress.total
    ? (progress.completed / progress.total) * 100
    : 8;
  const normalizedError = error ? normalizeCommandError(error) : null;
  const totalUnread = mailboxes.reduce((total, mailbox) => total + mailbox.unreadCount, 0);
  const favoriteMailboxes = mailboxes.filter((mailbox) => mailbox.isFavorite);
  const mailboxItems = flattenMailboxHierarchy(mailboxes);
  const visibleMailboxItems = mailboxItems.filter((item) =>
    item.ancestorIds.every((ancestorId) => !collapsedFolderIds.has(ancestorId)));
  useEffect(() => {
    setFavoriteSelectionId((current) => current === selectedMailboxId ? current : null);
  }, [selectedMailboxId]);
  const handleFolderDrop = useCallback((
    sourceId: string,
    targetId: string,
    position: "before" | "after",
  ) => {
    const orderedMailboxIds = reorderMailboxHierarchy(
      mailboxItems,
      sourceId,
      targetId,
      position,
    );
    if (!orderedMailboxIds) return;
    void onReorderFolders(orderedMailboxIds)
      .catch((error) => reportCaughtError("mailbox.reorder", error));
  }, [mailboxItems, onReorderFolders]);
  const dragState = useMailDragState();
  const draggingId = dragState?.active?.kind === "folder" ? dragState.active.id : null;
  const dropTarget = dragState?.marker;

  function toggleFolder(mailboxId: string) {
    setCollapsedFolderIds((current) => {
      const next = new Set(current);
      if (next.has(mailboxId)) next.delete(mailboxId);
      else next.add(mailboxId);
      return next;
    });
  }

  function openFolderDialog(action: MailboxDialogAction) {
    // Let Radix release the ContextMenu body lock before Dialog acquires it.
    setTimeout(() => setFolderDialogAction(action), 0);
  }

  function handleMailboxArrowKey(event: ReactKeyboardEvent<HTMLElement>) {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    let nextRow = event.key === "ArrowDown"
      ? event.currentTarget.nextElementSibling
      : event.currentTarget.previousElementSibling;
    while (nextRow instanceof HTMLElement && !nextRow.dataset.mailboxSelectionId) {
      nextRow = event.key === "ArrowDown"
        ? nextRow.nextElementSibling
        : nextRow.previousElementSibling;
    }
    if (!(nextRow instanceof HTMLElement)) return;
    const mailboxId = nextRow.dataset.mailboxSelectionId;
    if (!mailboxId) return;
    setFavoriteSelectionId(nextRow.dataset.mailboxFavorite === "true" ? mailboxId : null);
    onSelect(mailboxId);
    const button = nextRow.matches("[data-mailbox-select-button]")
      ? nextRow
      : nextRow.querySelector<HTMLElement>("[data-mailbox-select-button]");
    button?.focus();
  }

  return (
    <Stack className={collapsed ? "min-h-0 flex-1 items-center px-2 py-4" : "min-h-0 flex-1 px-4 py-4"} gap="sm">
      <Inline className={collapsed ? "w-full justify-center gap-0" : "w-full gap-1"}>
        <Button
          className={collapsed ? "mx-auto size-10 flex-none p-0" : "h-10 min-w-0 flex-1 justify-start px-3.5"}
          aria-label={collapsed ? t("mail.compose") : undefined}
          title={collapsed ? t("mail.compose") : undefined}
          onClick={onCompose}
        >
          <MailPlus className="size-[18px] shrink-0" />
          {collapsed ? null : t("mail.compose")}
        </Button>
      </Inline>
      <Button
        variant="ghost"
        className={collapsed
          ? contactsSelected
            ? "mx-auto size-10 flex-none justify-center bg-primary/10 p-0 text-primary hover:bg-primary/15"
            : "mx-auto size-10 flex-none justify-center p-0"
          : contactsSelected
            ? "h-9 w-full flex-none justify-start bg-primary/10 pr-3 pl-4 text-primary hover:bg-primary/15"
            : "h-9 w-full flex-none justify-start pr-3 pl-4"}
        aria-label={t("contacts.title")}
        title={collapsed ? t("contacts.title") : undefined}
        aria-current={contactsSelected ? "page" : undefined}
        onClick={onSelectContacts}
      >
        <UsersRound className="size-[18px] shrink-0" strokeWidth={1.8} />
        {collapsed ? null : <Text className="text-[length:var(--ui-font-control)] text-inherit">{t("contacts.title")}</Text>}
      </Button>
      {collapsed ? (
        <Inline className="w-full justify-center">
          <Button
            variant="ghost"
            size="icon"
            className="size-9"
            aria-label={t("mail.receive")}
            title={t("mail.receive")}
            disabled={receiving}
            onClick={onReceive}
          >
            <RefreshCw className={receiving ? "animate-spin" : undefined} size={15} />
          </Button>
        </Inline>
      ) : null}
      {activeSync && !collapsed ? (
        <Stack className="rounded-lg border border-border/60 bg-card/60 p-2.5" gap="sm">
          <Text className="text-xs">
            {(() => {
              const activeNames = progress.activeMailboxNames?.filter(Boolean) ?? [];
              if (activeNames.length > 1) {
                const folders = activeNames.join(", ");
                return progress.phase === "summaries" && progress.total > 0
                  ? t("sync.activeFoldersProgress", {
                    folders,
                    completed: progress.completed,
                    total: progress.total,
                  })
                  : t("sync.activeFolders", { folders });
              }
              const folder = activeNames[0] ?? progress.currentMailboxName;
              if (progress.phase === "summaries" && folder && progress.total > 0) {
                return t("sync.currentFolderProgress", {
                  folder,
                  completed: progress.completed,
                  total: progress.total,
                });
              }
              return folder
                ? t("sync.currentFolder", { folder })
                : t(`sync.${progress.phase}`);
            })()}
          </Text>
          <Progress value={percentage} />
        </Stack>
      ) : null}
      {normalizedError && !collapsed ? (
        <Alert tone="danger" title={t("errors.title")}>{formatCommandError(t, normalizedError)}</Alert>
      ) : null}
      <OverlayScrollArea
        className={collapsed ? "-mr-1 min-h-0 flex-1 self-stretch" : "-mr-3 min-h-0 flex-1"}
        // dnd-kit detects targets by geometry; suppress native row hover while sorting.
        contentClassName={`${collapsed ? "relative gap-0 pr-1" : "relative gap-0 pr-3"}${draggingId ? " pointer-events-none" : ""}`}
        viewportClassName={draggingId ? "cursor-grabbing" : undefined}
        trackClassName="right-px w-2"
      >
          {collapsed ? null : (
            <LabelText className="h-7 w-full px-4 pt-1 text-[length:var(--ui-font-caption)] tracking-[0.09em] text-muted-foreground uppercase">
              {t("mail.favorites")}
            </LabelText>
          )}
          {collapsed ? null : favoriteMailboxes.map((mailbox) => {
            const label = mailbox.role === "other" ? mailbox.name : t(`mailboxNames.${mailbox.role}`);
            const selected = mailbox.id === selectedMailboxId && favoriteSelectionId === mailbox.id;
            return (
              <ContextMenu key={`favorite-${mailbox.id}`}>
                <MailboxDragTarget mailbox={mailbox} label={label} disabled={folderActionBusy}>
                <ContextMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    className={selected
                      ? "h-9 w-full flex-none justify-start bg-primary/10 pr-3 pl-4 text-primary hover:bg-primary/15"
                      : "h-9 w-full flex-none justify-start pr-3 pl-4 text-muted-foreground"}
                    aria-label={label}
                    data-mailbox-selection-id={mailbox.id}
                    data-mailbox-favorite="true"
                    data-mailbox-select-button="true"
                    onClick={() => {
                      setFavoriteSelectionId(mailbox.id);
                      onSelect(mailbox.id);
                    }}
                    onKeyDown={handleMailboxArrowKey}
                  >
                    <MailboxIcon role={mailbox.role} />
                    <Text className="min-w-0 flex-1 truncate text-left text-[length:var(--ui-font-control)] text-inherit">{label}</Text>
                    {mailbox.unreadCount ? <Text className="min-w-5 text-right text-[11px] leading-none font-semibold text-primary">{mailbox.unreadCount}</Text> : null}
                  </Button>
                </ContextMenuTrigger>
                </MailboxDragTarget>
                <ContextMenuContent>
                  <ContextMenuItem
                    disabled={folderActionBusy}
                    onSelect={() => void onSetFavorite(mailbox.id, false)
                      .catch((error) => reportCaughtError("mailbox.favorite", error))}
                  >
                    <Star size={15} />
                    {t("mail.removeFromFavorites")}
                  </ContextMenuItem>
                  <ContextMenuItem
                    disabled={folderActionBusy || !mailbox.selectable || mailbox.unreadCount === 0}
                    onSelect={() => void onMarkFolderAllRead(mailbox.id)
                      .catch((error) => reportCaughtError("mailbox.mark-all-read", error))}
                  >
                    <MailCheck size={15} />
                    {t("mail.markFolderAllRead")}
                  </ContextMenuItem>
                </ContextMenuContent>
              </ContextMenu>
            );
          })}
          <Button
            variant="ghost"
            className={collapsed
              ? selectedMailboxId === STARRED_MAILBOX_ID
                ? "mx-auto size-10 flex-none justify-center bg-primary/10 p-0 text-primary hover:bg-primary/15"
                : "mx-auto size-10 flex-none justify-center p-0"
              : selectedMailboxId === STARRED_MAILBOX_ID
                ? "h-9 w-full flex-none justify-start bg-primary/10 pr-3 pl-4 text-primary hover:bg-primary/15"
                : "h-9 w-full flex-none justify-start pr-3 pl-4 text-muted-foreground"}
            aria-label={t("mailboxNames.starred")}
            title={collapsed ? t("mailboxNames.starred") : undefined}
            data-mailbox-selection-id={STARRED_MAILBOX_ID}
            data-mailbox-select-button="true"
            onClick={() => {
              setFavoriteSelectionId(null);
              onSelect(STARRED_MAILBOX_ID);
            }}
            onKeyDown={handleMailboxArrowKey}
          >
            <Star className="size-[18px] shrink-0" strokeWidth={1.8} />
            {collapsed ? null : (
              <Text className="min-w-0 flex-1 truncate text-left text-[length:var(--ui-font-control)] text-inherit">
                {t("mailboxNames.starred")}
              </Text>
            )}
          </Button>
          <ContextMenu>
            <ContextMenuTrigger asChild>
              <Button
                variant="ghost"
                className={collapsed
                  ? selectedMailboxId === UNREAD_MAILBOX_ID
                    ? "mx-auto size-10 flex-none justify-center bg-primary/10 p-0 text-primary hover:bg-primary/15"
                    : "mx-auto size-10 flex-none justify-center p-0"
                  : selectedMailboxId === UNREAD_MAILBOX_ID
                    ? "h-9 w-full flex-none justify-start bg-primary/10 pr-3 pl-4 text-primary hover:bg-primary/15"
                    : "h-9 w-full flex-none justify-start pr-3 pl-4 text-muted-foreground"}
                aria-label={t("mailboxNames.unread")}
                title={collapsed ? t("mailboxNames.unread") : undefined}
                data-mailbox-selection-id={UNREAD_MAILBOX_ID}
                data-mailbox-select-button="true"
                onClick={() => {
                  setFavoriteSelectionId(null);
                  onSelect(UNREAD_MAILBOX_ID);
                }}
                onKeyDown={handleMailboxArrowKey}
              >
                <Mail className="size-[18px] shrink-0" strokeWidth={1.8} />
                {collapsed ? null : (
                  <>
                    <Text className="min-w-0 flex-1 truncate text-left text-[length:var(--ui-font-control)] text-inherit">{t("mailboxNames.unread")}</Text>
                    {totalUnread ? <Text className="min-w-5 text-right text-[11px] leading-none font-semibold text-primary">{totalUnread}</Text> : null}
                  </>
                )}
              </Button>
            </ContextMenuTrigger>
            <ContextMenuContent>
              <ContextMenuItem
                disabled={folderActionBusy || totalUnread === 0}
                onSelect={() => void onMarkAllUnreadRead()
                  .catch((error) => reportCaughtError("mailbox.mark-all-unread-read", error))}
              >
                <MailCheck size={15} />
                {t("mail.markFolderAllRead")}
              </ContextMenuItem>
            </ContextMenuContent>
          </ContextMenu>
          {collapsed ? null : (
            <ContextMenu>
              <ContextMenuTrigger asChild>
                <Inline className="mt-2 h-7 w-full pr-2 pl-4">
                  <LabelText className="min-w-0 flex-1 text-[length:var(--ui-font-caption)] tracking-[0.09em] text-muted-foreground uppercase">
                    {t("mail.folders")}
                  </LabelText>
                  <Button
                    variant="ghost"
                    size="icon"
                    className="size-7"
                    aria-label={t("mail.receive")}
                    title={t("mail.receive")}
                    disabled={receiving}
                    onClick={onReceive}
                  >
                    <RefreshCw className={receiving ? "animate-spin" : undefined} size={15} />
                  </Button>
                </Inline>
              </ContextMenuTrigger>
              <ContextMenuContent>
                <ContextMenuItem
                  disabled={folderActionBusy}
                  onSelect={() => openFolderDialog({ kind: "create", parent: null })}
                >
                  <FolderPlus size={15} />
                  {t("mail.createRootFolder")}
                </ContextMenuItem>
              </ContextMenuContent>
            </ContextMenu>
          )}
          {visibleMailboxItems.map(({ mailbox, depth, displayName, hasChildren, ancestorIds }) => {
            const selected = mailbox.id === selectedMailboxId
              && (collapsed || favoriteSelectionId !== mailbox.id);
            const label = mailbox.role === "other" ? displayName : t(`mailboxNames.${mailbox.role}`);
            const folderCollapsed = collapsedFolderIds.has(mailbox.id);
            const structureMutable = mailbox.role !== "inbox";
            const actions = (
              <ContextMenuContent>
                <ContextMenuItem
                  disabled={folderActionBusy || !mailbox.delimiter}
                  onSelect={() => openFolderDialog({ kind: "create", parent: mailbox })}
                >
                  <FolderPlus size={15} />
                  {t("mail.createSubfolder")}
                </ContextMenuItem>
                <ContextMenuItem
                  disabled={folderActionBusy || !structureMutable}
                  onSelect={() => openFolderDialog({
                    kind: "rename",
                    mailbox,
                    displayName,
                  })}
                >
                  <Pencil size={15} />
                  {t("mail.renameFolder")}
                </ContextMenuItem>
                <ContextMenuItem
                  disabled={folderActionBusy || !structureMutable}
                  onSelect={() => openFolderDialog({
                    kind: "move",
                    mailbox,
                    displayName,
                  })}
                >
                  <FolderInput size={15} />
                  {t("mail.moveFolder")}
                </ContextMenuItem>
                <ContextMenuSeparator />
                <ContextMenuItem
                  disabled={folderActionBusy}
                  onSelect={() => void onSetFavorite(mailbox.id, !mailbox.isFavorite)
                    .catch((error) => reportCaughtError("mailbox.favorite", error))}
                >
                  <Star size={15} />
                  {t(mailbox.isFavorite ? "mail.removeFromFavorites" : "mail.addToFavorites")}
                </ContextMenuItem>
                <ContextMenuItem
                  disabled={folderActionBusy || !mailbox.selectable || mailbox.unreadCount === 0}
                  onSelect={() => void onMarkFolderAllRead(mailbox.id)
                    .catch((error) => reportCaughtError("mailbox.mark-all-read", error))}
                >
                  <MailCheck size={15} />
                  {t("mail.markFolderAllRead")}
                </ContextMenuItem>
                <ContextMenuSeparator />
                <ContextMenuItem
                  className="text-destructive focus:text-destructive"
                  disabled={folderActionBusy || !structureMutable}
                  onSelect={() => openFolderDialog({
                    kind: "delete",
                    mailbox,
                    displayName,
                  })}
                >
                  <Trash2 size={15} />
                  {t("mail.deleteFolder")}
                </ContextMenuItem>
              </ContextMenuContent>
            );
            if (!collapsed) {
              return (
                <ContextMenu key={mailbox.id}>
                  <MailboxDragTarget mailbox={mailbox} label={label} tree parentId={ancestorIds[ancestorIds.length - 1] ?? null} disabled={folderActionBusy} reorder={(targetId, position) => handleFolderDrop(mailbox.id, targetId, position)}>
                  <ContextMenuTrigger asChild>
                    <Inline
                      data-mailbox-reorder-id={mailbox.id}
                      className={`${selected
                        ? "relative h-9 w-full gap-0 rounded-md bg-primary/10 pr-2 text-primary"
                        : "relative h-9 w-full gap-0 rounded-md pr-2 text-muted-foreground transition-colors hover:bg-foreground/5 hover:text-foreground"} ${draggingId === mailbox.id ? "cursor-grabbing opacity-55" : "cursor-default"}`}
                      style={{ paddingInlineStart: `${depth * 16}px` }}
                      data-mailbox-depth={depth}
                      aria-grabbed={draggingId === mailbox.id}
                      data-mailbox-selection-id={mailbox.id}
                      onClick={() => {
                        setFavoriteSelectionId(null);
                        onSelect(mailbox.id);
                      }}
                      onKeyDown={handleMailboxArrowKey}
                    >
                      {hasChildren ? (
                        <Button
                          variant="ghost"
                          size="icon"
                          className="h-6 w-3 shrink-0 rounded-none bg-transparent p-0 hover:bg-transparent hover:text-foreground"
                          aria-label={t(folderCollapsed ? "mail.expandFolder" : "mail.collapseFolder", { folder: label })}
                          aria-expanded={!folderCollapsed}
                          onClick={(event) => {
                            event.stopPropagation();
                            toggleFolder(mailbox.id);
                          }}
                        >
                          {folderCollapsed ? <ChevronRight size={12} /> : <ChevronDown size={12} />}
                        </Button>
                      ) : (
                        <Inline className="h-6 w-3 shrink-0" aria-hidden="true" />
                      )}
                      <Button
                        variant="ghost"
                        className="h-9 min-w-0 flex-1 justify-start rounded-md bg-transparent px-1 text-inherit hover:bg-transparent hover:text-foreground"
                        aria-label={label}
                        data-mailbox-select-button="true"
                      >
                        <MailboxIcon role={mailbox.role} />
                        <Text className="min-w-0 flex-1 truncate text-left text-[length:var(--ui-font-control)] text-inherit">{label}</Text>
                        {mailbox.unreadCount ? (
                          <Text className="min-w-5 text-right text-[11px] leading-none font-semibold text-primary">{mailbox.unreadCount}</Text>
                        ) : null}
                      </Button>
                    </Inline>
                  </ContextMenuTrigger>
                  </MailboxDragTarget>
                  {actions}
                </ContextMenu>
              );
            }
            return (
              <ContextMenu key={mailbox.id}>
                <MailboxDragTarget mailbox={mailbox} label={label} disabled={folderActionBusy}>
                <ContextMenuTrigger asChild>
                  <Button
                    variant="ghost"
                    className={selected
                      ? "mx-auto size-10 flex-none justify-center bg-primary/10 p-0 text-primary hover:bg-primary/15"
                      : "mx-auto size-10 flex-none justify-center p-0"}
                    aria-label={label}
                    title={label}
                    data-mailbox-selection-id={mailbox.id}
                    data-mailbox-select-button="true"
                    onClick={() => {
                      setFavoriteSelectionId(null);
                      onSelect(mailbox.id);
                    }}
                    onKeyDown={handleMailboxArrowKey}
                  >
                    <MailboxIcon role={mailbox.role} />
                  </Button>
                </ContextMenuTrigger>
                </MailboxDragTarget>
                {actions}
              </ContextMenu>
            );
          })}
          {dropTarget && !collapsed ? (
            <span
              aria-hidden="true"
              data-mailbox-drop-indicator={dropTarget.position}
              className="pointer-events-none absolute right-4 left-1 z-20 flex h-2 -translate-y-1/2 items-center"
              style={{ top: dropTarget.indicatorTop }}
            >
              <span className="size-2 shrink-0 rounded-full border-2 border-primary bg-card" />
              <span className="h-0.5 flex-1 bg-primary" />
            </span>
          ) : null}
          {mailboxes.length ? null : (
            <EmptyState className="mt-6 flex-1 items-center p-4 text-center" icon={<Inbox size={21} />} title={t("mail.noFolders")} />
          )}
      </OverlayScrollArea>
      <Button
        variant="ghost"
        className={collapsed
          ? "mx-auto mt-auto size-10 flex-none justify-center p-0"
          : "mt-auto h-9 w-full flex-none justify-start px-3"}
        aria-label={t("mail.settings")}
        title={collapsed ? t("mail.settings") : undefined}
        disabled={isDemoMode()}
        onClick={onOpenSettings}
      >
        <Settings className="size-[18px] shrink-0" strokeWidth={1.8} />
        {collapsed ? null : <Text className="text-[length:var(--ui-font-control)] text-inherit">{t("mail.settings")}</Text>}
      </Button>
      <MailboxFolderDialog
        action={folderDialogAction}
        hierarchy={mailboxItems}
        busy={folderActionBusy}
        onClose={() => setFolderDialogAction(null)}
        onCreate={onCreateFolder}
        onRename={onRenameFolder}
        onMove={onMoveFolder}
        onDelete={onDeleteFolder}
      />
    </Stack>
  );
}

export interface MailboxHierarchyItem {
  mailbox: MailboxSummary;
  depth: number;
  displayName: string;
  ancestorIds: string[];
  hasChildren: boolean;
}

export function flattenMailboxHierarchy(mailboxes: MailboxSummary[]): MailboxHierarchyItem[] {
  const nodes = mailboxes.map((mailbox, index) => ({ mailbox, index, children: [] as number[] }));
  const byPath = new Map<string, number>();
  const keyFor = (mailbox: MailboxSummary, name = mailbox.name) => `${mailbox.delimiter ?? ""}\u0000${name}`;
  nodes.forEach((node, index) => byPath.set(keyFor(node.mailbox), index));

  const roots: number[] = [];
  nodes.forEach((node, index) => {
    const delimiter = node.mailbox.delimiter;
    const boundary = delimiter ? node.mailbox.name.lastIndexOf(delimiter) : -1;
    const parentIndex = boundary > 0
      ? byPath.get(keyFor(node.mailbox, node.mailbox.name.slice(0, boundary)))
      : undefined;
    if (parentIndex === undefined || parentIndex === index) roots.push(index);
    else nodes[parentIndex].children.push(index);
  });

  const result: MailboxHierarchyItem[] = [];
  const visit = (index: number, depth: number, ancestorIds: string[]) => {
    const node = nodes[index];
    const delimiter = node.mailbox.delimiter;
    const boundary = depth > 0 && delimiter ? node.mailbox.name.lastIndexOf(delimiter) : -1;
    result.push({
      mailbox: node.mailbox,
      depth,
      displayName: boundary >= 0 ? node.mailbox.name.slice(boundary + delimiter!.length) : node.mailbox.name,
      ancestorIds,
      hasChildren: node.children.length > 0,
    });
    node.children.sort((left, right) => nodes[left].index - nodes[right].index);
    node.children.forEach((child) => visit(child, depth + 1, [...ancestorIds, node.mailbox.id]));
  };
  roots.sort((left, right) => nodes[left].index - nodes[right].index);
  roots.forEach((root) => visit(root, 0, []));
  return result;
}

function MailboxIcon({ role }: { role: MailboxRole }) {
  const props = { className: "size-[18px] shrink-0", strokeWidth: 1.8, "aria-hidden": true } as const;
  if (role === "inbox") return <Inbox {...props} />;
  if (role === "sent") return <Send {...props} />;
  if (role === "drafts") return <FilePenLine {...props} />;
  if (role === "archive") return <Archive {...props} />;
  if (role === "junk") return <ShieldAlert {...props} />;
  if (role === "trash") return <Trash2 {...props} />;
  return <Folder {...props} />;
}
