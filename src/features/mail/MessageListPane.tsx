import { MessageDragSource } from "./mail-drag";
import { formatCommandError } from "@/app/commandErrors";
import {
  Archive,
  Copy,
  ExternalLink,
  FilePenLine,
  FolderInput,
  Forward,
  Inbox,
  Mail,
  MailOpen,
  Paperclip,
  Reply,
  ReplyAll,
  Save,
  Star,
  Trash2,
} from "lucide-react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type HTMLAttributes,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type UIEvent,
} from "react";
import { pruneMessageMeasurements } from "./message-virtualizer-cache";
import { useTranslation } from "react-i18next";

import { api, normalizeCommandError } from "@/app/api";
import { isDemoMode } from "@/app/demo/session";
import type { MailboxSummary, MessageListItem } from "@/app/types";
import { Alert } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { EmptyState } from "@/components/ui/empty-state";
import { Inline, Stack } from "@/components/ui/layout";
import { OverlayScrollArea } from "@/components/ui/overlay-scroll-area";
import { SearchField } from "@/components/ui/search-field";
import { Spinner } from "@/components/ui/spinner";
import { Heading, Text } from "@/components/ui/typography";
import { useListSelection } from "@/components/ui/use-list-selection";
import { ContactIdentity } from "@/features/contacts/ContactIdentity";
import { cn } from "@/lib/utils";
import { formatMessageListTimestamp } from "./messageDate";
import {
  mailQueryKeys,
  messageQueryKeys,
  STARRED_MAILBOX_ID,
  UNREAD_MAILBOX_ID,
} from "./mail-query-keys";

const EMPTY_ITEMS: MessageListItem[] = [];

interface MessageListPaneProps {
  accountId: string;
  mailboxId: string;
  mailbox?: MailboxSummary;
  mailboxes: MailboxSummary[];
  selectedMessageId: string;
  onSelect: (messageId: string, mailboxId: string) => void;
  onVisibleMessageIdsChange: (messageIds: string[]) => void;
  onMessagesRemoved: (messageIds: string[]) => void;
  onOpenContact?: (contactId: string) => void;
  onEditContact?: (contactId: string) => void;
  searchQuery: string;
  submittedSearchQuery: string;
  onSearchChange: (value: string) => void;
  onSearchSubmit: (value: string) => void;
}

function MessageListPaneBase({
  accountId,
  mailboxId,
  mailbox,
  mailboxes,
  selectedMessageId,
  onSelect,
  onVisibleMessageIdsChange,
  onMessagesRemoved,
  onOpenContact,
  onEditContact,
  searchQuery,
  submittedSearchQuery,
  onSearchChange,
  onSearchSubmit,
}: MessageListPaneProps) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const unreadView = mailboxId === UNREAD_MAILBOX_ID;
  const starredView = mailboxId === STARRED_MAILBOX_ID;
  const activeSearch = submittedSearchQuery.trim();
  const [searchScope, setSearchScope] = useState<"mailbox" | "account">("mailbox");
  const globalSearch = Boolean(activeSearch && searchScope === "account");
  const [retainedUnreadItems, setRetainedUnreadItems] = useState<Array<{
    index: number;
    message: MessageListItem;
  }>>([]);
  const [contextMenuTarget, setContextMenuTarget] = useState<MessageListItem | null>(null);

  const readingPreferences = useQuery({
    queryKey: ["reading-preferences"],
    queryFn: api.getReadingPreferences,
  });
  const query = useInfiniteQuery({
    queryKey: unreadView
      ? mailQueryKeys.unreadMessages(accountId)
      : starredView
      ? mailQueryKeys.starredMessages(accountId)
      : activeSearch
      ? mailQueryKeys.messageSearch(accountId, globalSearch ? null : mailboxId, activeSearch)
      : mailQueryKeys.messagesForMailbox(accountId, mailboxId),
    queryFn: ({ pageParam }) => unreadView
      ? api.listUnreadMessages(accountId, pageParam, 50)
      : starredView
      ? api.listStarredMessages(accountId, pageParam, 50)
      : activeSearch
      ? api.searchMessages(accountId, globalSearch ? null : mailboxId, activeSearch, pageParam, 50)
      : api.listMessages(accountId, mailboxId, pageParam, 50),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.nextCursor ?? undefined,
    enabled: Boolean(accountId && mailboxId),
  });

  const allItems = useMemo(
    () => query.data?.pages.flatMap((page) => page.items) ?? EMPTY_ITEMS,
    [query.data?.pages],
  );

  useEffect(() => {
    if (!isDemoMode() || !unreadView || !retainedUnreadItems.length) return;
    let disposed = false;
    void Promise.all(retainedUnreadItems.map(async ({ message }) => {
      try { return await api.getMessageDetail(accountId, message.id, message.mailboxId); }
      catch { return null; }
    })).then((messages) => {
      if (disposed) return;
      setRetainedUnreadItems((current) => current.map((retained) => {
        const detail = messages.find((message) => message?.id === retained.message.id && message.mailboxId === retained.message.mailboxId);
        return detail ? { ...retained, message: { ...retained.message, subject: detail.subject, from: detail.from, preview: detail.plainText ?? "" } } : retained;
      }));
    });
    return () => { disposed = true; };
  }, [accountId, unreadView, query.dataUpdatedAt]);

  const items = useMemo(() => {
    if (!unreadView || retainedUnreadItems.length === 0) return allItems;
    return retainedUnreadItems.reduce((current, retained) => {
      const existingIndex = current.findIndex((message) =>
        message.id === retained.message.id && message.mailboxId === retained.message.mailboxId,
      );
      const next = [...current];
      if (existingIndex >= 0) next[existingIndex] = retained.message;
      else next.splice(Math.max(0, Math.min(retained.index, next.length)), 0, retained.message);
      return next;
    }, allItems);
  }, [unreadView, retainedUnreadItems, allItems]);

  const { visibleMessageIds, itemIndexById, messageKeys, messageKeySet } = useMemo(() => {
    const ids = new Array<string>(items.length);
    const indexById = new Map<string, number>();
    const keys = new Array<string>(items.length);
    const keySet = new Set<string>();
    for (let i = 0; i < items.length; i += 1) {
      const message = items[i];
      ids[i] = message.id;
      if (!indexById.has(message.id)) indexById.set(message.id, i);
      const key = `${message.mailboxId}:${message.id}`;
      keys[i] = key;
      keySet.add(key);
    }
    return {
      visibleMessageIds: ids,
      itemIndexById: indexById,
      messageKeys: keys,
      messageKeySet: keySet,
    };
  }, [items]);

  const mailboxById = useMemo(() => {
    const map = new Map<string, MailboxSummary>();
    for (const item of mailboxes) map.set(item.id, item);
    return map;
  }, [mailboxes]);

  const itemsRef = useRef(items);
  itemsRef.current = items;
  const itemIndexByIdRef = useRef(itemIndexById);
  itemIndexByIdRef.current = itemIndexById;

  const viewportRef = useRef<HTMLDivElement>(null);
  const getMessageKey = useCallback((index: number) => {
    return messageKeys[index] ?? index;
  }, [messageKeys]);

  const virtualizationEnabled = typeof ResizeObserver !== "undefined";
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => viewportRef.current,
    getItemKey: getMessageKey,
    estimateSize: () => 88,
    overscan: 8,
    useFlushSync: false,
    initialRect: { width: 360, height: 720 },
    enabled: virtualizationEnabled,
  });

  useLayoutEffect(() => {
    pruneMessageMeasurements(virtualizer, messageKeySet);
  }, [virtualizer, messageKeySet]);

  const virtualRows = virtualizationEnabled
    ? virtualizer.getVirtualItems()
    : items.map((_, index) => ({ index, start: index * 88, key: getMessageKey(index) }));
  const virtualHeight = virtualizationEnabled ? virtualizer.getTotalSize() : items.length * 88;

  useEffect(() => {
    onVisibleMessageIdsChange(visibleMessageIds);
  }, [onVisibleMessageIdsChange, visibleMessageIds]);

  const handlePrimaryChange = useCallback((messageId: string) => {
    const idx = itemIndexByIdRef.current.get(messageId);
    const sourceMailboxId = idx !== undefined ? itemsRef.current[idx]?.mailboxId ?? "" : "";
    onSelect(messageId, sourceMailboxId);
  }, [onSelect]);

  const selection = useListSelection({
    itemIds: visibleMessageIds,
    itemIndexById,
    primaryId: selectedMessageId,
    resetKey: `${accountId}:${mailboxId}:${activeSearch}:${searchScope}`,
    onPrimaryChange: handlePrimaryChange,
  });

  const selectedMessageIdSet = useMemo(
    () => new Set(selection.orderedSelectedIds),
    [selection.orderedSelectedIds],
  );
  const selectedMessages = useMemo(() => {
    if (selection.orderedSelectedIds.length === 0) return EMPTY_ITEMS;
    const result: MessageListItem[] = [];
    for (const id of selection.orderedSelectedIds) {
      const idx = itemIndexById.get(id);
      if (idx !== undefined) result.push(items[idx]);
    }
    return result;
  }, [selection.orderedSelectedIds, itemIndexById, items]);

  const selectedMessageIdSetRef = useRef(selectedMessageIdSet);
  selectedMessageIdSetRef.current = selectedMessageIdSet;
  const selectedMessagesRef = useRef(selectedMessages);
  selectedMessagesRef.current = selectedMessages;

  const operation = useMutation({
    mutationFn: async (input: MessageListOperation) => {
      const { messages, reference, kind, destination } = input;
      const groups = new Map<string, MessageListItem[]>();
      for (const message of messages) {
        const list = groups.get(message.mailboxId);
        if (list) list.push(message);
        else groups.set(message.mailboxId, [message]);
      }
      const entries = [...groups];
      const results = await Promise.allSettled(entries.map(async ([sourceMailboxId, sourceMessages]) => {
        const messageIds = sourceMessages.map((message) => message.id);
        if (kind === "read") await api.setMessageRead(accountId, sourceMailboxId, messageIds, reference.unread);
        if (kind === "flag") await api.setMessageFlagged(accountId, sourceMailboxId, messageIds, !reference.flagged);
        if (kind === "move" && destination) await api.moveMessages(accountId, sourceMailboxId, destination, messageIds);
        if (kind === "copy" && destination) await api.copyMessages(accountId, sourceMailboxId, destination, messageIds);
        if (kind === "archive") await api.archiveMessages(accountId, sourceMailboxId, messageIds);
        if (kind === "delete") await api.deleteMessages(accountId, sourceMailboxId, messageIds);
      }));
      const failed = results.find((result) => result.status === "rejected");
      if (failed?.status === "rejected") {
        void queryClient.invalidateQueries({ queryKey: mailQueryKeys.mailboxes(accountId) });
        void queryClient.invalidateQueries({ queryKey: mailQueryKeys.messagesForAccount(accountId) });
        void queryClient.invalidateQueries({ queryKey: messageQueryKeys.account(accountId) });
        if (["move", "archive", "delete"].includes(kind)) {
          const removed = entries.flatMap(([, group], index) => results[index].status === "fulfilled" ? group.map((message) => message.id) : []);
          if (removed.length) {
            selection.clear();
            onMessagesRemoved(removed);
          }
        }
        throw failed.reason;
      }
      return input;
    },
    onSuccess: ({ kind, messages, reference }) => {
      if (unreadView && kind === "read") {
        setRetainedUnreadItems((current) => {
          const operated = new Set(messages.map((message) => `${message.mailboxId}\0${message.id}`));
          return [
            ...current.filter(({ message }) => !operated.has(`${message.mailboxId}\0${message.id}`)),
            ...messages.map((message) => ({
              index: itemsRef.current.findIndex((item) => item.id === message.id && item.mailboxId === message.mailboxId),
              message: { ...message, unread: !reference.unread },
            })),
          ].sort((left, right) => left.index - right.index);
        });
      }
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.mailboxes(accountId) });
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.messagesForAccount(accountId) });
      void queryClient.invalidateQueries({ queryKey: messageQueryKeys.account(accountId) });
      if (["move", "archive", "delete"].includes(kind)
        || starredView && kind === "flag") {
        selection.clear();
        onMessagesRemoved(messages.map((message) => message.id));
      }
    },
  });
  const composeOperation = useMutation({
    mutationFn: ({ message, action }: { message: MessageListItem; action: "reply" | "reply_all" | "forward" }) =>
      api.openMessageActionComposer(accountId, message.id, action),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: mailQueryKeys.drafts(accountId) }),
  });
  const editDraftOperation = useMutation({
    mutationFn: (message: MessageListItem) => api.openRemoteDraft(accountId, message.id, message.mailboxId),
  });
  const editSentOperation = useMutation({
    mutationFn: (message: MessageListItem) => api.editSentMessage(accountId, message.mailboxId, message.id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: mailQueryKeys.drafts(accountId) }),
  });
  const previewOperation = useMutation({
    mutationFn: (message: MessageListItem) => api.openMessagePreviewWindow(accountId, message.mailboxId, message.id),
  });
  const saveOperation = useMutation({
    mutationFn: (message: MessageListItem) => api.saveMessageAs(accountId, message.id),
  });

  const operationMutateRef = useRef(operation.mutate);
  operationMutateRef.current = operation.mutate;
  const previewMutateRef = useRef(previewOperation.mutate);
  previewMutateRef.current = previewOperation.mutate;

  const mailboxName = mailbox
    ? mailbox.role === "other" ? mailbox.name : t(`mailboxNames.${mailbox.role}`)
    : unreadView ? t("mailboxNames.unread")
    : starredView ? t("mailboxNames.starred")
    : t("mail.messages");
  const actionError = operation.error ?? composeOperation.error ?? editDraftOperation.error ?? editSentOperation.error ?? previewOperation.error ?? saveOperation.error;
  const autoLoadMore = readingPreferences.data?.autoLoadMoreMessages ?? true;
  const anyOperationPending = operation.isPending
    || composeOperation.isPending
    || editDraftOperation.isPending
    || editSentOperation.isPending
    || previewOperation.isPending
    || saveOperation.isPending;

  const loadNextPageNearEnd = useCallback((event: UIEvent<HTMLDivElement>) => {
    if (!autoLoadMore || !query.hasNextPage || query.isFetchingNextPage) return;
    const viewport = event.currentTarget;
    if (viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight <= 160) {
      void query.fetchNextPage();
    }
  }, [autoLoadMore, query.hasNextPage, query.isFetchingNextPage, query.fetchNextPage]);

  const handleMessageArrowKey = useCallback((event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const id = event.currentTarget.dataset.messageSelectionId ?? "";
    const currentIndex = itemIndexByIdRef.current.get(id) ?? -1;
    const nextIndex = currentIndex + (event.key === "ArrowDown" ? 1 : -1);
    const message = itemsRef.current[nextIndex];
    if (!message) return;
    selection.select(message.id, { ctrlKey: false, metaKey: false, shiftKey: false });
    if (message.unread) operationMutateRef.current({ messages: [message], reference: message, kind: "read" });
    virtualizer.scrollToIndex(nextIndex, { align: "auto" });
    const focusRow = () => {
      const rows = viewportRef.current?.querySelectorAll<HTMLElement>("[data-message-selection-id]");
      const nextRow = rows && [...rows].find((row) => row.dataset.messageSelectionId === message.id);
      nextRow?.querySelector<HTMLElement>("[data-message-select-button]")?.focus();
    };
    if (virtualizationEnabled) requestAnimationFrame(focusRow);
    else focusRow();
  }, [selection.select, virtualizer, virtualizationEnabled]);

  const handleRowClick = useCallback((message: MessageListItem, event: MouseEvent<HTMLButtonElement>) => {
    if (event.detail > 1) return;
    selection.select(message.id, event);
    if (message.unread) operationMutateRef.current({ messages: [message], reference: message, kind: "read" });
  }, [selection.select]);

  const handleRowContextMenu = useCallback((message: MessageListItem) => {
    selection.selectForContextMenu(message.id);
    setContextMenuTarget(message);
  }, [selection.selectForContextMenu]);

  const handleRowOpenInNewWindow = useCallback((message: MessageListItem) => {
    previewMutateRef.current(message);
  }, []);

  const handleRowToggleRead = useCallback((message: MessageListItem) => {
    operationMutateRef.current({ messages: [message], reference: message, kind: "read" });
  }, []);

  const handleRowToggleFlag = useCallback((message: MessageListItem) => {
    operationMutateRef.current({ messages: [message], reference: message, kind: "flag" });
  }, []);

  const handleRowMoveMessages = useCallback(
    (messagesToMove: MessageListItem[], reference: MessageListItem, destination: string) => {
      operationMutateRef.current({
        messages: messagesToMove,
        reference,
        kind: "move",
        destination,
      });
    },
    [],
  );

  const yesterdayLabel = t("mail.yesterday");
  const noSubjectLabel = t("mail.noSubject");
  const highPriorityLabel = t("mail.highPriority");
  const addStarLabel = t("mail.addStar");
  const removeStarLabel = t("mail.removeStar");
  const markReadLabel = t("mail.markRead");
  const markUnreadLabel = t("mail.markUnread");

  // Resolve the active context-menu target against latest items so optimistic
  // state stays fresh while only mounting one Radix ContextMenu for the list.
  const activeContextMessage = useMemo(() => {
    if (!contextMenuTarget) return null;
    const idx = itemIndexById.get(contextMenuTarget.id);
    return idx !== undefined ? items[idx] : contextMenuTarget;
  }, [contextMenuTarget, itemIndexById, items]);

  const contextOperationMessages = useMemo(() => {
    if (!activeContextMessage) return EMPTY_ITEMS;
    return selectedMessageIdSet.has(activeContextMessage.id)
      ? selectedMessages
      : [activeContextMessage];
  }, [activeContextMessage, selectedMessageIdSet, selectedMessages]);

  return (
    <Stack className="min-h-0 flex-1 bg-card" gap="none">
      <Stack className="px-5 pt-5 pb-4" gap="sm">
        <Stack gap="xs">
          <Heading level={2} className="text-lg">{mailboxName}</Heading>
          <Text className="text-xs">
            {selection.orderedSelectedIds.length > 1
              ? t("mail.selectedCount", { count: selection.orderedSelectedIds.length })
              : unreadView
                ? t("mail.unreadSummary", { unread: mailboxes.reduce((total, item) => total + item.unreadCount, 0) })
                : t("mail.folderSummary", { total: mailbox?.totalCount ?? allItems.length, unread: mailbox?.unreadCount ?? 0 })}
          </Text>
        </Stack>
        {unreadView || starredView ? null : (
          <Stack gap="xs">
            <SearchField
              className="h-10 w-full rounded-lg bg-muted px-3.5"
              value={searchQuery}
              placeholder={t("mail.searchPlaceholder")}
              clearLabel={t("mail.clearSearch")}
              submitLabel={t(globalSearch ? "mail.searchAllFolders" : "mail.searchCurrentFolder")}
              maxLength={256}
              aria-label={t(globalSearch ? "mail.searchAllFolders" : "mail.searchCurrentFolder")}
              onValueChange={(value) => {
                onSearchChange(value);
                if (!value.trim()) {
                  setSearchScope("mailbox");
                  onSearchSubmit("");
                }
              }}
              onSubmit={() => {
                const queryText = searchQuery.trim();
                onSearchChange(queryText);
                onSearchSubmit(queryText);
              }}
            />
            {activeSearch ? (
              <Inline className="gap-0 rounded-lg bg-muted/70 p-0.5" role="tablist" aria-label={t("mail.searchScope")}>
                {(["mailbox", "account"] as const).map((scope) => (
                  <Button
                    key={scope}
                    type="button"
                    role="tab"
                    size="sm"
                    variant="ghost"
                    aria-selected={searchScope === scope}
                    className={cn(
                      "h-7 min-w-0 flex-1 px-2 text-xs",
                      searchScope === scope && "bg-card text-foreground shadow-sm hover:bg-card",
                    )}
                    onClick={() => {
                      if (scope === searchScope) return;
                      onSelect("", "");
                      setSearchScope(scope);
                    }}
                  >
                    {t(scope === "mailbox" ? "mail.searchCurrentFolderTab" : "mail.searchAllFoldersTab")}
                  </Button>
                ))}
              </Inline>
            ) : null}
          </Stack>
        )}
      </Stack>
      {actionError ? <MessageListError error={actionError} /> : null}
      {editSentOperation.isPending || editDraftOperation.isPending ? (
        <Inline role="status" className="px-5 pb-3 text-xs text-muted-foreground"><Spinner size={14} />{t("mail.preparingEditor")}</Inline>
      ) : null}
      {items.length ? (
        <OverlayScrollArea
          key={`${accountId}:${mailboxId}`}
          className="min-h-0 flex-1"
          trackClassName="right-[7px] w-2"
          onViewportScroll={loadNextPageNearEnd}
          viewportRef={viewportRef}
          contentClassName="block min-h-0"
        >
          <MessageActionsContextMenu
            message={activeContextMessage}
            selectionCount={contextOperationMessages.length}
            currentMailbox={activeContextMessage
              ? (unreadView || starredView || globalSearch
                ? mailboxById.get(activeContextMessage.mailboxId)
                : mailbox)
              : mailbox}
            mailboxes={mailboxes}
            pending={anyOperationPending}
            onCompose={(action) => {
              if (activeContextMessage) composeOperation.mutate({ message: activeContextMessage, action });
            }}
            onOperate={(kind, destination) => {
              if (activeContextMessage) {
                operation.mutate({
                  messages: contextOperationMessages,
                  reference: activeContextMessage,
                  kind,
                  destination,
                });
              }
            }}
            onEditDraft={() => {
              if (activeContextMessage) editDraftOperation.mutate(activeContextMessage);
            }}
            onEditSent={() => {
              if (activeContextMessage) editSentOperation.mutate(activeContextMessage);
            }}
            onOpenInNewWindow={() => {
              if (activeContextMessage) previewOperation.mutate(activeContextMessage);
            }}
            onSaveAs={() => {
              if (activeContextMessage) saveOperation.mutate(activeContextMessage);
            }}
          >
            <div className="relative w-full" style={{ height: `${virtualHeight}px` }}>
              {virtualRows.map((virtualRow) => {
                const index = virtualRow.index;
                const message = items[index];
                if (!message) return null;
                const isSelectedRow = selectedMessageIdSet.has(message.id);
                const operationMessages = isSelectedRow ? selectedMessages : undefined;
                return (
                  <VirtualMessageRow
                    key={`${message.mailboxId}:${message.id}`}
                    index={index}
                    start={virtualRow.start}
                    message={message}
                    selected={isSelectedRow}
                    selectedMessages={operationMessages}
                    measureRef={virtualizationEnabled ? virtualizer.measureElement : undefined}
                    yesterdayLabel={yesterdayLabel}
                    noSubject={noSubjectLabel}
                    highPriorityLabel={highPriorityLabel}
                    starLabel={message.flagged ? removeStarLabel : addStarLabel}
                    readLabel={message.unread ? markReadLabel : markUnreadLabel}
                    pending={operation.isPending}
                    onRowContextMenu={handleRowContextMenu}
                    onRowKeyDown={handleMessageArrowKey}
                    onRowClick={handleRowClick}
                    onRowOpenInNewWindow={handleRowOpenInNewWindow}
                    onRowToggleRead={handleRowToggleRead}
                    onRowToggleFlag={handleRowToggleFlag}
                    onMoveMessages={handleRowMoveMessages}
                    onOpenContact={onOpenContact}
                    onEditContact={onEditContact}
                  />
                );
              })}
            </div>
          </MessageActionsContextMenu>
          {query.hasNextPage && !autoLoadMore ? (
            <Button variant="ghost" className="mx-auto my-3" loading={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
              {t("mail.loadMore")}
            </Button>
          ) : query.isFetchingNextPage ? (
            <span className="mx-auto my-3"><Spinner size={18} /></span>
          ) : null}
        </OverlayScrollArea>
      ) : query.isPending ? (
        <Stack className="m-auto items-center"><Spinner size={22} /></Stack>
      ) : query.isError ? (
        <MessageListError error={query.error} />
      ) : (
        <EmptyState
          icon={<Inbox size={24} />}
          title={activeSearch ? t("mail.noSearchResults") : t("mail.noMessages")}
          description={activeSearch ? t("mail.noSearchResultsDescription") : t("mail.noMessagesDescription")}
        />
      )}
    </Stack>
  );
}

// Memoized so MainShell state changes (e.g. dragging a splitter) don't
// re-render the message list.
export const MessageListPane = memo(MessageListPaneBase);

interface VirtualMessageRowProps {
  index: number;
  start: number;
  message: MessageListItem;
  selected: boolean;
  selectedMessages?: MessageListItem[];
  measureRef?: (node: HTMLElement | null) => void;
  yesterdayLabel: string;
  noSubject: string;
  highPriorityLabel: string;
  starLabel: string;
  readLabel: string;
  pending: boolean;
  onRowContextMenu: (message: MessageListItem) => void;
  onRowKeyDown: (event: ReactKeyboardEvent<HTMLDivElement>) => void;
  onRowClick: (message: MessageListItem, event: MouseEvent<HTMLButtonElement>) => void;
  onRowOpenInNewWindow: (message: MessageListItem) => void;
  onRowToggleRead: (message: MessageListItem) => void;
  onRowToggleFlag: (message: MessageListItem) => void;
  onMoveMessages: (messages: MessageListItem[], reference: MessageListItem, destination: string) => void;
  onOpenContact?: (contactId: string) => void;
  onEditContact?: (contactId: string) => void;
}

const VirtualMessageRow = memo(function VirtualMessageRow({
  index,
  start,
  message,
  selected,
  selectedMessages,
  measureRef,
  yesterdayLabel,
  noSubject,
  highPriorityLabel,
  starLabel,
  readLabel,
  pending,
  onRowContextMenu,
  onRowKeyDown,
  onRowClick,
  onRowOpenInNewWindow,
  onRowToggleRead,
  onRowToggleFlag,
  onMoveMessages,
  onOpenContact,
  onEditContact,
}: VirtualMessageRowProps) {
  const dragMessages = useMemo(() => {
    const source = selectedMessages ?? [message];
    return source.map(({ id, mailboxId }) => ({ id, mailboxId }));
  }, [selectedMessages, message]);
  const dragDisabled = pending || (selectedMessages ?? [message]).some((item) => item.pendingOperation);
  const handleMove = useCallback((destination: string) => {
    const source = selectedMessages ?? [message];
    const filtered = source.filter((item) => item.mailboxId !== destination);
    if (filtered.length) onMoveMessages(filtered, message, destination);
  }, [selectedMessages, message, onMoveMessages]);
  const rowStyle = useMemo(() => ({
    position: "absolute" as const,
    top: 0,
    left: 0,
    width: "100%",
    transform: `translateY(${start}px)`,
  }), [start]);

  return (
    <MessageDragSource
      source={message}
      messages={dragMessages}
      disabled={dragDisabled}
      move={handleMove}
    >
      <MessageRow
        ref={measureRef}
        message={message}
        selected={selected}
        yesterdayLabel={yesterdayLabel}
        noSubject={noSubject}
        highPriorityLabel={highPriorityLabel}
        starLabel={starLabel}
        readLabel={readLabel}
        pending={pending}
        onContextMenu={() => onRowContextMenu(message)}
        data-message-selection-id={message.id}
        onKeyDown={onRowKeyDown}
        onClick={(event) => onRowClick(message, event)}
        onOpenInNewWindow={() => onRowOpenInNewWindow(message)}
        onToggleRead={() => onRowToggleRead(message)}
        onToggleFlag={() => onRowToggleFlag(message)}
        onOpenContact={onOpenContact}
        onEditContact={onEditContact}
        data-index={index}
        style={rowStyle}
      />
    </MessageDragSource>
  );
});

interface MessageRowProps extends Omit<HTMLAttributes<HTMLDivElement>, "onClick"> {
  message: MessageListItem;
  selected: boolean;
  yesterdayLabel: string;
  noSubject: string;
  highPriorityLabel: string;
  starLabel: string;
  readLabel: string;
  pending: boolean;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  onOpenInNewWindow: () => void;
  onToggleRead: () => void;
  onToggleFlag: () => void;
  onOpenContact?: (contactId: string) => void;
  onEditContact?: (contactId: string) => void;
}

const MessageRow = forwardRef<HTMLDivElement, MessageRowProps>(function MessageRow({
  message,
  selected,
  yesterdayLabel,
  noSubject,
  highPriorityLabel,
  starLabel,
  readLabel,
  pending,
  onClick,
  onOpenInNewWindow,
  onToggleRead,
  onToggleFlag,
  onOpenContact,
  onEditContact,
  className,
  ...props
}, ref) {
  const sender = message.from[0];
  const date = formatMessageListTimestamp(message.receivedAt, yesterdayLabel);
  return (
    <Inline
      ref={ref}
      className={cn(
        "group relative gap-0",
        selected
          ? "bg-selection before:absolute before:inset-y-0 before:left-0 before:w-0.5 before:bg-primary"
          : message.unread
            ? "bg-primary/[0.035] transition-colors hover:bg-primary/[0.065]"
            : "bg-card transition-colors hover:bg-muted/65",
        className,
      )}
      {...props}
    >
      <Button
        variant="ghost"
        size="icon"
        className="group/read-state absolute top-3.5 left-3 z-10 size-5 rounded-full bg-transparent hover:bg-transparent"
        aria-label={readLabel}
        title={readLabel}
        aria-pressed={message.unread}
        disabled={pending}
        onClick={(event) => {
          event.stopPropagation();
          onToggleRead();
        }}
      >
        <span className={cn(
          "size-2 rounded-full",
          message.unread ? "bg-primary" : "border border-foreground/15",
        )} />
      </Button>
      <Button
        variant="ghost"
        aria-pressed={selected}
        data-message-select-button="true"
        className="h-auto min-w-0 flex-1 items-start rounded-none bg-transparent py-2.5 pr-12 pl-10 text-left hover:bg-transparent"
        onClick={onClick}
        onDoubleClick={(event) => {
          event.preventDefault();
          onOpenInNewWindow();
        }}
      >
        <Stack className="min-w-0 flex-1" gap="xs">
          <Inline className="w-full">
            {sender ? (
              <ContactIdentity address={sender} className="min-w-0 flex-1" onOpenContact={onOpenContact} onEditContact={onEditContact} focusable={false}>
                <span className={cn(
                  "block truncate text-sm text-foreground",
                  message.unread ? "font-semibold" : "font-medium text-foreground/80",
                )}>{sender.name || sender.email}</span>
              </ContactIdentity>
            ) : <Text className={cn("min-w-0 flex-1 truncate text-foreground", message.unread ? "font-semibold" : "font-medium text-foreground/80")}>—</Text>}
            <Text className={cn("shrink-0 text-[length:var(--ui-font-caption)]", message.unread && "font-medium text-foreground/75")}>{date}</Text>
          </Inline>
          <Inline className="w-full gap-1">
            {message.highPriority ? <span className="shrink-0 text-xs" role="img" aria-label={highPriorityLabel} title={highPriorityLabel}>❗</span> : null}
            <Text className={cn(
              "min-w-0 flex-1 truncate text-[length:var(--ui-font-control)] text-foreground",
              message.unread ? "font-semibold" : "font-normal text-foreground/85",
            )}>{message.subject || noSubject}</Text>
          </Inline>
          <Inline className="w-full text-muted-foreground">
            <Text className="min-w-0 flex-1 truncate text-xs">{message.preview}</Text>
            {message.hasAttachments ? <Paperclip size={13} /> : null}
          </Inline>
        </Stack>
      </Button>
      <Button
        variant="ghost"
        size="icon"
        className="absolute right-4 top-1/2 size-8 -translate-y-1/2 bg-transparent hover:bg-foreground/7"
        aria-label={starLabel}
        title={starLabel}
        onClick={onToggleFlag}
      >
        <Star size={16} className={message.flagged ? "fill-current text-[#f2b84b]" : undefined} />
      </Button>
    </Inline>
  );
});

type MessageListOperationKind = "read" | "flag" | "move" | "copy" | "archive" | "delete";

interface MessageListOperation {
  messages: MessageListItem[];
  reference: MessageListItem;
  kind: MessageListOperationKind;
  destination?: string;
}

function MessageActionsContextMenu({
  message,
  selectionCount,
  currentMailbox,
  mailboxes,
  pending,
  onCompose,
  onOperate,
  onEditDraft,
  onEditSent,
  onOpenInNewWindow,
  onSaveAs,
  children,
}: {
  message: MessageListItem | null;
  selectionCount: number;
  currentMailbox?: MailboxSummary;
  mailboxes: MailboxSummary[];
  pending: boolean;
  onCompose: (action: "reply" | "reply_all" | "forward") => void;
  onOperate: (kind: MessageListOperationKind, destination?: string) => void;
  onEditDraft: () => void;
  onEditSent: () => void;
  onOpenInNewWindow: () => void;
  onSaveAs: () => void;
  children: ReactElement;
}) {
  const { t } = useTranslation();
  const destinations = useMemo(
    () => (message ? mailboxes.filter((mailbox) => mailbox.selectable && mailbox.id !== message.mailboxId) : []),
    [mailboxes, message],
  );
  const canArchive = useMemo(
    () => Boolean(message && mailboxes.some((mailbox) => mailbox.role === "archive" && mailbox.id !== message.mailboxId)),
    [mailboxes, message],
  );
  const isDraft = currentMailbox?.role === "drafts";
  const single = selectionCount === 1;
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      {message ? (
        <ContextMenuContent>
          {single ? <ContextMenuItem disabled={pending} onSelect={onOpenInNewWindow}><ExternalLink size={16} />{t("mail.openInNewWindow")}</ContextMenuItem> : null}
          {single ? <ContextMenuItem disabled={pending} onSelect={onSaveAs}><Save size={16} />{t("mail.saveMessageAs")}</ContextMenuItem> : null}
          {single && !isDraft ? (
            <>
              <ContextMenuItem disabled={pending} onSelect={() => onCompose("reply")}><Reply size={16} />{t("mail.reply")}</ContextMenuItem>
              <ContextMenuItem disabled={pending} onSelect={() => onCompose("reply_all")}><ReplyAll size={16} />{t("mail.replyAll")}</ContextMenuItem>
              <ContextMenuItem disabled={pending} onSelect={() => onCompose("forward")}><Forward size={16} />{t("mail.forward")}</ContextMenuItem>
            </>
          ) : null}
          {single && isDraft ? <ContextMenuItem disabled={pending} onSelect={onEditDraft}><FilePenLine size={16} />{t("mail.editDraft")}</ContextMenuItem> : null}
          {single && currentMailbox?.role === "sent" ? <ContextMenuItem disabled={pending} onSelect={onEditSent}><FilePenLine size={16} />{t("mail.editAgain")}</ContextMenuItem> : null}
          {single ? <ContextMenuSeparator /> : null}
          <ContextMenuItem disabled={pending} onSelect={() => onOperate("read")}>
            {message.unread ? <MailOpen size={16} /> : <Mail size={16} />}
            {message.unread ? t("mail.markRead") : t("mail.markUnread")}
          </ContextMenuItem>
          <ContextMenuItem disabled={pending} onSelect={() => onOperate("flag")}>
            <Star size={16} className={message.flagged ? "fill-current text-[#f2b84b]" : undefined} />
            {message.flagged ? t("mail.removeStar") : t("mail.addStar")}
          </ContextMenuItem>
          <ContextMenuSeparator />
          {canArchive ? (
            <ContextMenuItem disabled={pending} onSelect={() => onOperate("archive")}><Archive size={16} />{t("mail.archive")}</ContextMenuItem>
          ) : null}
          <MailboxContextSubmenu
            icon={<FolderInput size={16} />}
            label={t("mail.moveTo")}
            mailboxes={destinations}
            disabled={pending}
            onSelect={(destination) => onOperate("move", destination)}
          />
          <MailboxContextSubmenu
            icon={<Copy size={16} />}
            label={t("mail.copyTo")}
            mailboxes={destinations}
            disabled={pending}
            onSelect={(destination) => onOperate("copy", destination)}
          />
          <ContextMenuItem className="text-destructive focus:bg-destructive/10 focus:text-destructive" disabled={pending} onSelect={() => onOperate("delete")}>
            <Trash2 size={16} />{t("mail.delete")}
          </ContextMenuItem>
        </ContextMenuContent>
      ) : null}
    </ContextMenu>
  );
}

function MailboxContextSubmenu({
  icon,
  label,
  mailboxes,
  disabled,
  onSelect,
}: {
  icon: ReactNode;
  label: string;
  mailboxes: MailboxSummary[];
  disabled: boolean;
  onSelect: (mailboxId: string) => void;
}) {
  const { t } = useTranslation();
  return (
    <ContextMenuSub>
      <ContextMenuSubTrigger disabled={disabled || !mailboxes.length}>{icon}{label}</ContextMenuSubTrigger>
      <ContextMenuSubContent>
        <OverlayScrollArea
          trackClassName="right-0"
          style={{ height: `${Math.min(276, mailboxes.length * 36)}px`, maxHeight: "calc(100vh - 32px)" }}
        >
          {mailboxes.map((mailbox) => (
            <ContextMenuItem key={mailbox.id} onSelect={() => onSelect(mailbox.id)}>
              {mailbox.role === "other" ? mailbox.name : t(`mailboxNames.${mailbox.role}`)}
            </ContextMenuItem>
          ))}
        </OverlayScrollArea>
      </ContextMenuSubContent>
    </ContextMenuSub>
  );
}

function MessageListError({ error }: { error: unknown }) {
  const { t } = useTranslation();
  const normalized = normalizeCommandError(error);
  return <Alert className="m-4" tone="danger" title={t("errors.title")}>{formatCommandError(t, normalized)}</Alert>;
}
