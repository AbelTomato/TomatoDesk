import { describe, expect, it } from "vitest";

import type { InboxActionResult, InboxMessage } from "../../lib/api";
import {
  applyLocally,
  classifyResult,
  resolveBulkIntent,
  undoPayloadFromMessage,
} from "./inboxActions";
import { emptySelection, selectScope, selectVisible } from "./inboxSelection";

const NOW = "2026-12-11T01:00:00.000Z";
const always = () => true;

function message(overrides: Partial<InboxMessage> & { id: string }): InboxMessage {
  return {
    sourceId: "src-1",
    externalId: `ext-${overrides.id}`,
    category: "mention",
    title: `消息 ${overrides.id}`,
    summary: null,
    body: null,
    url: null,
    actor: null,
    occurredAt: "2026-12-01T00:00:00.000Z",
    readAt: null,
    triagedAt: null,
    triageOutcome: null,
    triageRefId: null,
    triageBy: null,
    relatedKind: null,
    relatedId: null,
    ...overrides,
  };
}

function result(overrides: Partial<InboxActionResult> = {}): InboxActionResult {
  return {
    action: "read",
    appliedIds: [],
    taskIds: [],
    skipped: 0,
    staleCount: null,
    ...overrides,
  };
}

describe("inbox bulk intent", () => {
  it("does nothing when nothing is selected", () => {
    expect(resolveBulkIntent(emptySelection, "read")).toEqual({ kind: "noop" });
  });

  it("hands the whole scope to the backend instead of expanding ids", () => {
    expect(resolveBulkIntent(selectScope(137), "dismiss")).toEqual({
      kind: "scope",
      expectedCount: 137,
    });
  });

  it("sends explicit ids for small selections", () => {
    expect(resolveBulkIntent(selectVisible(["m1", "m2"]), "task")).toEqual({
      kind: "ids",
      ids: ["m1", "m2"],
    });
  });

  it("asks for confirmation only above the threshold, and only for task conversion", () => {
    const twenty = Array.from({ length: 20 }, (_, index) => `m${index}`);
    expect(resolveBulkIntent(selectVisible(twenty), "task")).toEqual({ kind: "ids", ids: twenty });

    const twentyOne = Array.from({ length: 21 }, (_, index) => `m${index}`);
    expect(resolveBulkIntent(selectVisible(twentyOne), "task")).toEqual({
      kind: "confirm",
      ids: twentyOne,
    });
    // 忽略没有产物，条数多了也不需要拦一道。
    expect(resolveBulkIntent(selectVisible(twentyOne), "dismiss")).toEqual({
      kind: "ids",
      ids: twentyOne,
    });
  });
});

describe("inbox action result", () => {
  it("treats a stale count as 'nothing was changed'", () => {
    expect(classifyResult(result({ staleCount: 12 }))).toEqual({ kind: "stale", expected: 12 });
  });

  it("passes the applied rows and created tasks through", () => {
    expect(classifyResult(result({ appliedIds: ["m1"], taskIds: ["t1"] }))).toEqual({
      kind: "applied",
      ids: ["m1"],
      taskIds: ["t1"],
    });
  });
});

describe("inbox undo payload", () => {
  it("has nothing to undo before the message is triaged", () => {
    expect(undoPayloadFromMessage(message({ id: "m1" }))).toBeNull();
  });

  it("unbinds the created task when the outcome was a conversion", () => {
    expect(
      undoPayloadFromMessage(
        message({ id: "m1", triageOutcome: "task", triageRefId: "t1", triagedAt: NOW }),
      ),
    ).toEqual({ action: "task", ids: ["m1"], taskIds: ["t1"] });
  });

  it("has no task to unbind for a dismissed message", () => {
    expect(
      undoPayloadFromMessage(message({ id: "m1", triageOutcome: "dismissed", triagedAt: NOW })),
    ).toEqual({ action: "dismiss", ids: ["m1"], taskIds: [] });
  });

  it("still undoes a conversion whose task id is missing", () => {
    expect(
      undoPayloadFromMessage(message({ id: "m1", triageOutcome: "task", triagedAt: NOW })),
    ).toEqual({ action: "task", ids: ["m1"], taskIds: [] });
  });
});

describe("inbox optimistic update", () => {
  it("marks only the touched rows as read and leaves the rest identical", () => {
    const untouched = message({ id: "m2" });
    const updated = applyLocally(
      [message({ id: "m1" }), untouched],
      "read",
      { ids: ["m1"], taskIds: [] },
      NOW,
      always,
    );
    expect(updated[0].readAt).toBe(NOW);
    expect(updated[1]).toBe(untouched);
  });

  it("keeps the earlier read time instead of overwriting it", () => {
    const earlier = "2026-12-05T00:00:00.000Z";
    const updated = applyLocally(
      [message({ id: "m1", readAt: earlier })],
      "read",
      { ids: ["m1"], taskIds: [] },
      NOW,
      always,
    );
    expect(updated[0].readAt).toBe(earlier);
  });

  it("clears the read time on unread", () => {
    const updated = applyLocally(
      [message({ id: "m1", readAt: NOW })],
      "unread",
      { ids: ["m1"], taskIds: [] },
      NOW,
      always,
    );
    expect(updated[0].readAt).toBeNull();
  });

  it("dismisses and marks read in one step, then drops the row from the pending tab", () => {
    const pendingOnly = (entry: InboxMessage) => entry.triagedAt === null;
    const updated = applyLocally(
      [message({ id: "m1" }), message({ id: "m2" })],
      "dismiss",
      { ids: ["m1"], taskIds: [] },
      NOW,
      pendingOnly,
    );
    expect(updated.map((entry) => entry.id)).toEqual(["m2"]);
  });

  it("binds the created task by position and leaves the rest unbound", () => {
    const updated = applyLocally(
      [message({ id: "m1" }), message({ id: "m2" })],
      "task",
      { ids: ["m1", "m2"], taskIds: ["t1"] },
      NOW,
      always,
    );
    expect(updated.map((entry) => entry.triageRefId)).toEqual(["t1", null]);
    expect(updated.every((entry) => entry.triageOutcome === "task")).toBe(true);
  });
});
