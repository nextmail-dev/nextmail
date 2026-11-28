import { describe, expect, it } from "vitest";

import type { MessageListItem } from "@/app/types";
import {
  applyArrivedMessages,
  type MessageListData,
  spliceRefreshedFirstPage,
} from "./message-arrival-cache";

function makeMessage(id: string, receivedAt: number, mailboxId = "inbox"): MessageListItem {
  return {
    id,
    mailboxId,
    subject: `Subject ${id}`,
    from: [{ name: "Alice", email: "alice@example.com", contactId: null, headerName: "Alice" }],
    receivedAt,
    preview: `Preview ${id}`,
    unread: true,
    flagged: false,
    highPriority: false,
    hasAttachments: false,
    bodyAvailability: "missing",
    pendingOperation: false,
  };
}

describe("message-arrival-cache", () => {
  it("inserts newer messages into page 0 without truncating or dropping messages between pages", () => {
    const page0Items = Array.from({ length: 50 }, (_, index) =>
      makeMessage(`m-${100 - index}`, 1000 - index),
    );
    const page1Items = Array.from({ length: 50 }, (_, index) =>
      makeMessage(`m-${50 - index}`, 950 - index),
    );
    const initial: MessageListData = {
      pages: [
        { items: page0Items, nextCursor: "951:m-51" },
        { items: page1Items, nextCursor: "901:m-1" },
      ],
      pageParams: [null, "951:m-51"],
    };

    const arrived = [
      makeMessage("new-1", 1005),
      makeMessage("new-2", 1002),
      makeMessage("mid-page1", 925),
    ];

    const updated = applyArrivedMessages(initial, arrived)!;
    // Page 0 grew from 50 to 52 without pushing m-51 off into limbo.
    expect(updated.pages[0].items.length).toBe(52);
    expect(updated.pages[0].items[0].id).toBe("new-1");
    expect(updated.pages[0].items[1].id).toBe("new-2");
    expect(updated.pages[0].items[51].id).toBe("m-51");
    // Page 1 received mid-page1 in sorted order without losing any existing items.
    expect(updated.pages[1].items.length).toBe(51);
    const allIds = updated.pages.flatMap((page) => page.items.map((item) => item.id));
    expect(allIds).toContain("m-51");
    expect(allIds).toContain("m-50");
    expect(allIds).toContain("mid-page1");
    expect(allIds.length).toBe(103);
    // Monotonic descending order across all pages.
    const timestamps = updated.pages.flatMap((page) => page.items.map((item) => item.receivedAt));
    for (let i = 1; i < timestamps.length; i += 1) {
      expect(timestamps[i]).toBeLessThanOrEqual(timestamps[i - 1]);
    }
  });

  it("omits messages older than the loaded window when more pages exist on disk", () => {
    const initial: MessageListData = {
      pages: [
        { items: [makeMessage("m-2", 200), makeMessage("m-1", 100)], nextCursor: "100:m-1" },
      ],
      pageParams: [null],
    };
    const updated = applyArrivedMessages(initial, [makeMessage("ancient", 50)])!;
    expect(updated.pages[0].items.map((item) => item.id)).toEqual(["m-2", "m-1"]);
  });

  it("appends older messages when all pages are already loaded (nextCursor === null)", () => {
    const initial: MessageListData = {
      pages: [
        { items: [makeMessage("m-2", 200), makeMessage("m-1", 100)], nextCursor: null },
      ],
      pageParams: [null],
    };
    const updated = applyArrivedMessages(initial, [makeMessage("older", 50)])!;
    expect(updated.pages[0].items.map((item) => item.id)).toEqual(["m-2", "m-1", "older"]);
  });

  it("handles 5,000 loaded messages and 2,000 incremental batch arrivals efficiently", () => {
    const pages = Array.from({ length: 100 }, (_, pageIndex) => {
      const items = Array.from({ length: 50 }, (_, itemIndex) => {
        const seq = 5_000 - (pageIndex * 50 + itemIndex);
        return makeMessage(`existing-${seq}`, seq * 10);
      });
      const last = items[items.length - 1];
      return { items, nextCursor: pageIndex < 99 ? `${last.receivedAt}:${last.id}` : null };
    });
    let state: MessageListData = {
      pages,
      pageParams: pages.map((_, idx) => (idx === 0 ? null : `cursor-${idx}`)),
    };

    const started = performance.now();
    for (let batch = 0; batch < 250; batch += 1) {
      const incoming = Array.from({ length: 8 }, (_, offset) => {
        const seq = 5_001 + batch * 8 + offset;
        return makeMessage(`new-${seq}`, seq * 10);
      });
      state = applyArrivedMessages(state, incoming)!;
    }
    const elapsedMs = performance.now() - started;
    const total = state.pages.reduce((sum, page) => sum + page.items.length, 0);
    expect(total).toBe(7_000);
    expect(state.pages[0].items[0].id).toBe("new-7000");
    expect(elapsedMs).toBeLessThan(1_500);
  });

  it("spliceRefreshedFirstPage replaces only page 0 while preserving deduplicated older pages", () => {
    const existing: MessageListData = {
      pages: [
        { items: [makeMessage("m-4", 400), makeMessage("m-3", 300)], nextCursor: "300:m-3" },
        { items: [makeMessage("m-2", 200), makeMessage("m-1", 100)], nextCursor: null },
      ],
      pageParams: [null, "300:m-3"],
    };
    const freshFirst = {
      items: [makeMessage("m-5", 500), makeMessage("m-4", 400), makeMessage("m-2", 200)],
      nextCursor: "200:m-2",
    };
    const spliced = spliceRefreshedFirstPage(existing, freshFirst);
    expect(spliced.pages.length).toBe(2);
    expect(spliced.pages[0].items.map((item) => item.id)).toEqual(["m-5", "m-4", "m-2"]);
    expect(spliced.pages[1].items.map((item) => item.id)).toEqual(["m-1"]);
  });
});
