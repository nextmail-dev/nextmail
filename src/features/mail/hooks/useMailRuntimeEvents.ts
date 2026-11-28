import { listen } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";

import { api } from "@/app/api";
import { isDemoMode } from "@/app/demo/session";
import { reportCaughtError } from "@/app/errorReporting";
import type {
  MessageListItem,
  NotificationNavigationTarget,
  SyncProgress,
} from "@/app/types";
import {
  mailQueryKeys,
  messageQueryKeys,
  STARRED_MAILBOX_ID,
  UNREAD_MAILBOX_ID,
} from "../mail-query-keys";
import {
  applyArrivedMessages,
  type MessageListData,
  spliceRefreshedFirstPage,
} from "../message-arrival-cache";

interface SentNotice {
  id: string;
  subject: string;
}

interface UseMailRuntimeEventsOptions {
  selectedAccountId: string;
  selectedMailboxId: string;
  onSent: (notice: SentNotice) => void;
  onNavigate: (target: NotificationNavigationTarget) => void;
}

interface MailboxRefreshQueue {
  dirty: boolean;
  running: boolean;
}

interface MessagesArrivedBatchPayload {
  accountId: string;
  items: MessageListItem[];
  dirtyMailboxes: Array<{ mailboxId: string; count: number }>;
}

interface MailboxReconciledPayload {
  accountId: string;
  mailboxId: string;
  revision: number;
  changed: boolean;
}

const MAX_ARRIVED_QUEUE = 512;

function pacingStepForBacklog(backlog: number): number {
  if (backlog <= 16) return 1;
  if (backlog <= 64) return 2;
  if (backlog <= 160) return 4;
  return 8;
}

function queryKeyForView(accountId: string, viewMailboxId: string) {
  if (viewMailboxId === UNREAD_MAILBOX_ID) return mailQueryKeys.unreadMessages(accountId);
  if (viewMailboxId === STARRED_MAILBOX_ID) return mailQueryKeys.starredMessages(accountId);
  return mailQueryKeys.messagesForMailbox(accountId, viewMailboxId);
}

function matchesSelectedView(selectedMailboxId: string, item: MessageListItem): boolean {
  if (selectedMailboxId === UNREAD_MAILBOX_ID) return item.unread;
  if (selectedMailboxId === STARRED_MAILBOX_ID) return item.flagged;
  return item.mailboxId === selectedMailboxId;
}

export function useMailRuntimeEvents({
  selectedAccountId,
  selectedMailboxId,
  onSent,
  onNavigate,
}: UseMailRuntimeEventsOptions) {
  const queryClient = useQueryClient();
  const selectedAccountIdRef = useRef(selectedAccountId);
  const selectedMailboxIdRef = useRef(selectedMailboxId);
  const mailboxRefreshQueuesRef = useRef(new Map<string, MailboxRefreshQueue>());
  const onSentRef = useRef(onSent);
  const onNavigateRef = useRef(onNavigate);
  selectedAccountIdRef.current = selectedAccountId;
  selectedMailboxIdRef.current = selectedMailboxId;
  onSentRef.current = onSent;
  onNavigateRef.current = onNavigate;

  useEffect(() => {
    if (isDemoMode()) return;
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const register = <T,>(eventName: string, handler: (payload: T) => void) => (
      listen<T>(eventName, (event) => { if (!disposed) handler(event.payload); })
        .then((unlisten) => {
          if (disposed) unlisten();
          else unlisteners.push(unlisten);
        })
        .catch((error) => reportCaughtError(`event.listen.${eventName}`, error))
    );

    const arrivedBuffer = new Map<string, MessageListItem[]>();
    const arrivedOverflow = new Set<string>();
    const staleMailboxes = new Set<string>();
    const dirtySidebarAccounts = new Set<string>();
    let arrivedFrame: number | null = null;
    let sidebarTimer: ReturnType<typeof setTimeout> | null = null;

    const scheduleFrame = (callback: FrameRequestCallback) => (
      typeof window.requestAnimationFrame === "function"
        ? window.requestAnimationFrame(callback)
        : window.setTimeout(() => callback(performance.now()), 16)
    );

    const scheduleSidebarInvalidation = (accountId: string) => {
      dirtySidebarAccounts.add(accountId);
      if (sidebarTimer !== null) return;
      sidebarTimer = setTimeout(() => {
        sidebarTimer = null;
        if (disposed) return;
        for (const id of dirtySidebarAccounts) {
          void queryClient.invalidateQueries({ queryKey: mailQueryKeys.mailboxes(id) });
        }
        dirtySidebarAccounts.clear();
      }, 250);
    };

    const refreshFirstPageOnly = async (accountId: string, viewMailboxId: string) => {
      const queryKey = queryKeyForView(accountId, viewMailboxId);
      const existing = queryClient.getQueryData<MessageListData>(queryKey);
      if (!existing || existing.pages.length <= 1) {
        await queryClient.refetchQueries({ queryKey, exact: true, type: "active" }, { cancelRefetch: false });
        return;
      }
      try {
        const freshFirstPage = viewMailboxId === UNREAD_MAILBOX_ID
          ? await api.listUnreadMessages(accountId, null, 50)
          : viewMailboxId === STARRED_MAILBOX_ID
          ? await api.listStarredMessages(accountId, null, 50)
          : await api.listMessages(accountId, viewMailboxId, null, 50);
        if (disposed) return;
        queryClient.setQueryData<MessageListData>(queryKey, (current) => (
          spliceRefreshedFirstPage(current, freshFirstPage)
        ));
      } catch (error) {
        reportCaughtError("mailbox.first-page-refresh", error);
      }
    };

    const enqueueActiveItems = (accountId: string, viewMailboxId: string, items: MessageListItem[]) => {
      if (items.length === 0) return;
      const key = `${accountId}\0${viewMailboxId}`;
      if (arrivedOverflow.has(key)) return;
      const queue = arrivedBuffer.get(key) ?? [];
      for (const item of items) {
        queue.push(item);
        if (queue.length > MAX_ARRIVED_QUEUE) {
          queue.length = 0;
          arrivedOverflow.add(key);
          break;
        }
      }
      arrivedBuffer.set(key, queue);
      if (arrivedFrame === null) arrivedFrame = scheduleFrame(flushArrived);
    };

    const flushArrived = () => {
      arrivedFrame = null;
      if (disposed) return;

      // Flush background mailbox stale markers in one batch without eager refetches.
      if (staleMailboxes.size > 0) {
        for (const key of staleMailboxes) {
          const [accountId, mailboxId] = key.split("\0");
          void queryClient.invalidateQueries({
            queryKey: mailQueryKeys.messagesForMailbox(accountId, mailboxId),
            refetchType: "none",
          });
        }
        staleMailboxes.clear();
      }

      if (arrivedBuffer.size === 0 && arrivedOverflow.size === 0) return;
      let remaining = false;
      const keys = new Set([...arrivedBuffer.keys(), ...arrivedOverflow.keys()]);
      for (const key of keys) {
        const [accountId, viewMailboxId] = key.split("\0");
        const queryKey = queryKeyForView(accountId, viewMailboxId);
        const selected = accountId === selectedAccountIdRef.current
          && viewMailboxId === selectedMailboxIdRef.current;

        if (arrivedOverflow.delete(key)) {
          arrivedBuffer.delete(key);
          if (selected) {
            void refreshFirstPageOnly(accountId, viewMailboxId);
          } else {
            void queryClient.invalidateQueries({ queryKey, refetchType: "none" });
          }
          continue;
        }

        const items = arrivedBuffer.get(key);
        if (!items || items.length === 0) {
          arrivedBuffer.delete(key);
          continue;
        }

        if (selected) {
          const step = pacingStepForBacklog(items.length);
          const batch = items.splice(0, step);
          queryClient.setQueryData<MessageListData>(queryKey, (old) => (
            applyArrivedMessages(old, batch)
          ));
          if (items.length === 0) arrivedBuffer.delete(key);
          else remaining = true;
        } else {
          arrivedBuffer.delete(key);
          void queryClient.invalidateQueries({ queryKey, refetchType: "none" });
        }
      }
      if (remaining || arrivedBuffer.size > 0 || arrivedOverflow.size > 0) {
        arrivedFrame = scheduleFrame(flushArrived);
      }
    };

    const queueActiveMailboxRefresh = (accountId: string, mailboxId: string) => {
      const queryKey = queryKeyForView(accountId, mailboxId);
      const queueId = `${accountId}\0${mailboxId}`;
      const queue = mailboxRefreshQueuesRef.current.get(queueId) ?? { dirty: false, running: false };
      queue.dirty = true;
      mailboxRefreshQueuesRef.current.set(queueId, queue);
      if (!queue.running) {
        queue.running = true;
        void (async () => {
          while (queue.dirty && !disposed) {
            queue.dirty = false;
            await queryClient
              .refetchQueries({ queryKey, exact: true, type: "active" }, { cancelRefetch: false })
              .catch((error) => reportCaughtError("mailbox.active-refetch", error));
          }
          queue.running = false;
          mailboxRefreshQueuesRef.current.delete(queueId);
        })();
      }
    };

    // Coalesce sync-progress per account at ~100ms while preserving revision monotonicity.
    const progressBuffer = new Map<string, SyncProgress>();
    let progressTimer: ReturnType<typeof setTimeout> | null = null;
    const flushProgress = () => {
      progressTimer = null;
      if (disposed) return;
      for (const [accountId, payload] of progressBuffer) {
        queryClient.setQueryData<SyncProgress>(
          mailQueryKeys.syncProgress(accountId),
          (current) => current && current.revision >= payload.revision ? current : payload,
        );
      }
      progressBuffer.clear();
    };

    // Local user mutations (mark all read, move, delete, drafts refresh).
    void register<{ accountId: string; mailboxId: string }>("mailbox-changed", (payload) => {
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.mailboxes(payload.accountId) });
      const queryKey = mailQueryKeys.messagesForMailbox(payload.accountId, payload.mailboxId);
      if (payload.accountId === selectedAccountIdRef.current
        && payload.mailboxId === selectedMailboxIdRef.current) {
        queueActiveMailboxRefresh(payload.accountId, payload.mailboxId);
      } else {
        void queryClient.invalidateQueries({ queryKey });
      }
    });

    // Sync folder discovery & count metadata updates: refresh sidebar only.
    void register<{ accountId: string; mailboxId: string }>("mailbox-metadata-changed", (payload) => {
      scheduleSidebarInvalidation(payload.accountId);
    });

    // End-of-folder reconciliation: refresh message list only when remote flags
    // or expunges actually modified local rows.
    void register<MailboxReconciledPayload>("mailbox-reconciled", (payload) => {
      scheduleSidebarInvalidation(payload.accountId);
      if (!payload.changed) return;
      const isSelectedAccount = payload.accountId === selectedAccountIdRef.current;
      const currentView = selectedMailboxIdRef.current;
      if (isSelectedAccount && (
        currentView === payload.mailboxId
        || currentView === UNREAD_MAILBOX_ID
        || currentView === STARRED_MAILBOX_ID
      )) {
        queueActiveMailboxRefresh(payload.accountId, currentView);
      } else {
        void queryClient.invalidateQueries({
          queryKey: mailQueryKeys.messagesForMailbox(payload.accountId, payload.mailboxId),
          refetchType: "none",
        });
      }
    });

    // Aggregated batch arrivals from the concurrent sync engine.
    void register<MessagesArrivedBatchPayload>("messages-arrived", (payload) => {
      if (payload.dirtyMailboxes.length > 0) {
        scheduleSidebarInvalidation(payload.accountId);
        for (const dirty of payload.dirtyMailboxes) {
          const isDirectSelected = payload.accountId === selectedAccountIdRef.current
            && dirty.mailboxId === selectedMailboxIdRef.current;
          if (!isDirectSelected) {
            staleMailboxes.add(`${payload.accountId}\0${dirty.mailboxId}`);
          }
        }
        if (staleMailboxes.size > 0 && arrivedFrame === null) {
          arrivedFrame = scheduleFrame(flushArrived);
        }
      }
      if (payload.accountId !== selectedAccountIdRef.current || payload.items.length === 0) return;
      const activeView = selectedMailboxIdRef.current;
      const matching = payload.items.filter((item) => matchesSelectedView(activeView, item));
      enqueueActiveItems(payload.accountId, activeView, matching);
    });

    // Backward-compatible single arrival event handler.
    void register<{ accountId: string; mailboxId: string; item: MessageListItem }>("message-arrived", (payload) => {
      const normalizedItem = payload.item.mailboxId
        ? payload.item
        : { ...payload.item, mailboxId: payload.mailboxId };
      const isSelectedAccount = payload.accountId === selectedAccountIdRef.current;
      const activeView = selectedMailboxIdRef.current;
      if (isSelectedAccount && matchesSelectedView(activeView, normalizedItem)) {
        enqueueActiveItems(payload.accountId, activeView, [normalizedItem]);
      } else {
        staleMailboxes.add(`${payload.accountId}\0${payload.mailboxId}`);
        if (arrivedFrame === null) arrivedFrame = scheduleFrame(flushArrived);
      }
    });

    void register<SyncProgress>("sync-progress", (payload) => {
      const buffered = progressBuffer.get(payload.accountId);
      if (!buffered || buffered.revision < payload.revision) progressBuffer.set(payload.accountId, payload);
      if (progressTimer === null) {
        progressTimer = setTimeout(flushProgress, 100);
      }
    });
    void register<{ accountId: string }>("account-runtime-status-changed", () => {
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.accountRuntimes });
    });
    void register<{ accountId: string; messageId: string }>("message-content-changed", (payload) => {
      void queryClient.invalidateQueries({
        queryKey: messageQueryKeys.account(payload.accountId),
        predicate: (query) => query.queryKey[3] === payload.messageId,
      }, { cancelRefetch: false });
    });
    const contactAccounts = new Set<string>();
    let contactsTimer: ReturnType<typeof setTimeout> | null = null;
    void register<{ accountId: string }>("contacts-changed", (payload) => {
      contactAccounts.add(payload.accountId);
      if (contactsTimer !== null) return;
      contactsTimer = setTimeout(() => {
        contactsTimer = null;
        for (const accountId of contactAccounts) {
          void queryClient.invalidateQueries({ queryKey: mailQueryKeys.contactsForAccount(accountId) });
          void queryClient.invalidateQueries({
            queryKey: mailQueryKeys.messagesForAccount(accountId),
            refetchType: "none",
          });
          void queryClient.invalidateQueries({
            queryKey: messageQueryKeys.account(accountId),
            refetchType: "none",
          });
        }
        contactAccounts.clear();
      }, 300);
    });
    void register<{ accountId: string; jobId: string; status: string; subject: string }>("send-job-changed", (payload) => {
      if (payload.accountId !== selectedAccountIdRef.current || payload.status !== "sent") return;
      onSentRef.current({ id: payload.jobId, subject: payload.subject });
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.drafts(payload.accountId) });
    });
    void register<{ accountId: string }>("pending-operation-changed", (payload) => {
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.mailboxes(payload.accountId) });
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.messagesForAccount(payload.accountId) });
      void queryClient.invalidateQueries({ queryKey: messageQueryKeys.account(payload.accountId) });
      void queryClient.invalidateQueries({ queryKey: mailQueryKeys.pendingOperations(payload.accountId) });
    });
    void register<NotificationNavigationTarget>("open-mail-location", (payload) => {
      onNavigateRef.current(payload);
    });

    return () => {
      disposed = true;
      if (arrivedFrame !== null) {
        if (typeof window.cancelAnimationFrame === "function") window.cancelAnimationFrame(arrivedFrame);
        else clearTimeout(arrivedFrame);
      }
      if (progressTimer !== null) clearTimeout(progressTimer);
      if (sidebarTimer !== null) clearTimeout(sidebarTimer);
      if (contactsTimer !== null) clearTimeout(contactsTimer);
      arrivedBuffer.clear();
      arrivedOverflow.clear();
      staleMailboxes.clear();
      dirtySidebarAccounts.clear();
      progressBuffer.clear();
      contactAccounts.clear();
      mailboxRefreshQueuesRef.current.clear();
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [queryClient]);
}
