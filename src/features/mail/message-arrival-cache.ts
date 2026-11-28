import type { MessageListItem, MessageListPage } from "@/app/types";

export interface MessageListData {
  pages: MessageListPage[];
  pageParams: (string | null)[];
}

// Compares two messages in the exact server list order:
// receivedAt DESC, then id DESC.
// Returns < 0 when `a` comes before `b`, 0 when equal, > 0 when `a` comes after `b`.
export function compareMessageOrder(a: Pick<MessageListItem, "receivedAt" | "id">, b: Pick<MessageListItem, "receivedAt" | "id">): number {
  if (a.receivedAt !== b.receivedAt) return b.receivedAt - a.receivedAt;
  if (a.id === b.id) return 0;
  return a.id < b.id ? 1 : -1;
}

function binarySearchInsertIndex(items: MessageListItem[], target: MessageListItem): number {
  let low = 0;
  let high = items.length;
  while (low < high) {
    const mid = (low + high) >>> 1;
    if (compareMessageOrder(items[mid], target) < 0) low = mid + 1;
    else high = mid;
  }
  return low;
}

function messageCompositeKey(item: Pick<MessageListItem, "mailboxId" | "id">): string {
  return `${item.mailboxId}\0${item.id}`;
}

/**
 * Applies a batch of freshly synced messages into the infinite-query pages in
 * one pass, inserting each item into the exact page matching its timestamp
 * order via binary search.
 *
 * Unlike the previous fixed-50 page-0 truncation, existing page boundaries and
 * `nextCursor` values stay intact so previously loaded messages never disappear
 * between page 0 and page 1. Messages strictly older than the last loaded item
 * when more pages exist on disk (`lastPage.nextCursor !== null`) are omitted
 * from memory until the user scrolls down.
 */
export function applyArrivedMessages(
  data: MessageListData | undefined,
  incoming: readonly MessageListItem[],
): MessageListData | undefined {
  if (!data || data.pages.length === 0 || incoming.length === 0) return data;

  // Deduplicate incoming batch keeping the latest copy of each message.
  const dedupedIncoming: MessageListItem[] = [];
  const seenIncoming = new Map<string, number>();
  for (const item of incoming) {
    const key = messageCompositeKey(item);
    const prevIdx = seenIncoming.get(key);
    if (prevIdx !== undefined) {
      dedupedIncoming[prevIdx] = item;
    } else {
      seenIncoming.set(key, dedupedIncoming.length);
      dedupedIncoming.push(item);
    }
  }

  let nextPages: MessageListPage[] | null = null;
  const ensureMutablePage = (pageIndex: number): MessageListPage => {
    if (!nextPages) nextPages = [...data.pages];
    if (nextPages[pageIndex] === data.pages[pageIndex]) {
      nextPages[pageIndex] = {
        ...nextPages[pageIndex],
        items: [...nextPages[pageIndex].items],
      };
    }
    return nextPages[pageIndex];
  };

  // Build an existing location index once only for the items actually present
  // when needed (scanning pages only if the incoming batch has items).
  const existingLocation = new Map<string, { pageIndex: number; itemIndex: number }>();
  for (let p = 0; p < data.pages.length; p += 1) {
    const pageItems = data.pages[p].items;
    for (let i = 0; i < pageItems.length; i += 1) {
      const key = messageCompositeKey(pageItems[i]);
      if (seenIncoming.has(key)) {
        existingLocation.set(key, { pageIndex: p, itemIndex: i });
      }
    }
  }

  // First apply in-place updates for items already present in loaded pages.
  const toInsert: MessageListItem[] = [];
  for (const item of dedupedIncoming) {
    const loc = existingLocation.get(messageCompositeKey(item));
    if (loc) {
      const page = ensureMutablePage(loc.pageIndex);
      page.items[loc.itemIndex] = item;
    } else {
      toInsert.push(item);
    }
  }

  if (toInsert.length === 0) {
    return nextPages ? { ...data, pages: nextPages } : data;
  }

  for (const item of toInsert) {
    const pages = nextPages ?? data.pages;
    const lastPageIndex = pages.length - 1;
    const lastPage = pages[lastPageIndex];
    const lastLoadedItem = findLastLoadedItem(pages);

    // If there are unloaded older pages in SQLite and this message is older
    // than our loaded window, do not bloat memory; scrolling will fetch it.
    if (
      lastLoadedItem
      && lastPage.nextCursor !== null
      && compareMessageOrder(item, lastLoadedItem) > 0
    ) {
      continue;
    }

    // Locate the first page whose tail is older than or equal to `item`.
    let targetPageIndex = lastPageIndex;
    for (let p = 0; p < pages.length; p += 1) {
      const pageItems = pages[p].items;
      if (pageItems.length === 0) {
        targetPageIndex = p;
        break;
      }
      const tail = pageItems[pageItems.length - 1];
      if (compareMessageOrder(item, tail) <= 0) {
        targetPageIndex = p;
        break;
      }
    }

    const page = ensureMutablePage(targetPageIndex);
    const insertAt = binarySearchInsertIndex(page.items, item);
    page.items.splice(insertAt, 0, item);
  }

  return nextPages ? { ...data, pages: nextPages } : data;
}

function findLastLoadedItem(pages: readonly MessageListPage[]): MessageListItem | undefined {
  for (let p = pages.length - 1; p >= 0; p -= 1) {
    const items = pages[p].items;
    if (items.length > 0) return items[items.length - 1];
  }
  return undefined;
}

/**
 * Replaces only page 0 with a freshly fetched first page while keeping
 * already-loaded older pages deduplicated and intact (used on queue overflow
 * so we never refetch all scrolled pages).
 */
export function spliceRefreshedFirstPage(
  data: MessageListData | undefined,
  freshFirstPage: MessageListPage,
): MessageListData {
  if (!data || data.pages.length <= 1) {
    return {
      pages: [freshFirstPage],
      pageParams: [null],
    };
  }
  const seen = new Set(freshFirstPage.items.map(messageCompositeKey));
  const remainingPages: MessageListPage[] = [];
  const remainingParams: (string | null)[] = [];
  for (let p = 1; p < data.pages.length; p += 1) {
    const filtered = data.pages[p].items.filter((item) => {
      const key = messageCompositeKey(item);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
    if (filtered.length > 0 || p === data.pages.length - 1) {
      remainingPages.push({ ...data.pages[p], items: filtered });
      remainingParams.push(data.pageParams[p] ?? null);
    }
  }
  return {
    pages: [freshFirstPage, ...remainingPages],
    pageParams: [null, ...remainingParams],
  };
}
