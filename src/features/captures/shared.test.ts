import { describe, expect, it } from "vitest";

import type { TagRef, TagWithCount } from "../../lib/api";
import type { CaptureDraftValues } from "./shared";
import * as captureShared from "./shared";

const sortTagCounts = Reflect.get(captureShared, "sortTagCounts") as
  ((tags: TagWithCount[]) => TagWithCount[]) | undefined;
const visibleTagCounts = Reflect.get(captureShared, "visibleTagCounts") as
  | ((tags: TagWithCount[], expanded: boolean, selectedIds?: ReadonlySet<string>) => TagWithCount[])
  | undefined;
const captureTagPreview = Reflect.get(captureShared, "captureTagPreview") as
  ((tags: TagRef[]) => { visible: TagRef[]; overflow: number }) | undefined;
const toggleCaptureSelection = Reflect.get(captureShared, "toggleCaptureSelection") as
  | ((
      selectedIds: ReadonlySet<string>,
      id: string,
      visibleIds: string[],
      anchorId: string | null,
      extendRange: boolean,
    ) => { selectedIds: Set<string>; anchorId: string | null })
  | undefined;
const selectLoadedCaptures = Reflect.get(captureShared, "selectLoadedCaptures") as
  ((visibleIds: string[]) => Set<string>) | undefined;
const isCaptureDraftDirty = Reflect.get(captureShared, "isCaptureDraftDirty") as
  ((draft: CaptureDraftValues, original: CaptureDraftValues) => boolean) | undefined;

describe("capture list helpers", () => {
  it("detects changes across the complete editable capture draft", () => {
    expect(isCaptureDraftDirty).toBeTypeOf("function");
    const original = { title: "Title", summary: "Summary", note: "Note", body: "Body" };

    expect(isCaptureDraftDirty?.({ ...original }, original)).toBe(false);
    expect(isCaptureDraftDirty?.({ ...original, body: "Edited body" }, original)).toBe(true);
    expect(isCaptureDraftDirty?.({ ...original, note: "Edited note" }, original)).toBe(true);
  });

  it("sorts tag counts and shows the ten most used unless expanded", () => {
    expect(sortTagCounts).toBeTypeOf("function");
    expect(visibleTagCounts).toBeTypeOf("function");
    const tags = Array.from({ length: 12 }, (_, index) => ({
      id: `tag-${index}`,
      name: `tag ${index}`,
      count: 12 - index,
    }));

    expect(sortTagCounts?.([tags[11], tags[2], tags[0]])).toEqual([tags[0], tags[2], tags[11]]);
    expect(visibleTagCounts?.(tags, false)).toEqual(tags.slice(0, 10));
    expect(visibleTagCounts?.(tags, true)).toEqual(tags);
    expect(visibleTagCounts?.(tags, false, new Set(["tag-11"]))).toEqual([
      ...tags.slice(0, 10),
      tags[11],
    ]);
  });

  it("shows at most three capture tags and reports the remaining count", () => {
    expect(captureTagPreview).toBeTypeOf("function");
    const tags = ["one", "two", "three", "four", "five"].map((name) => ({
      id: name,
      name,
    }));

    expect(captureTagPreview?.(tags)).toEqual({ visible: tags.slice(0, 3), overflow: 2 });
    expect(captureTagPreview?.(tags.slice(0, 2))).toEqual({
      visible: tags.slice(0, 2),
      overflow: 0,
    });
  });

  it("selects the anchor-to-row range and toggles individual rows", () => {
    expect(toggleCaptureSelection).toBeTypeOf("function");
    const ranged = toggleCaptureSelection?.(new Set(["a"]), "c", ["a", "b", "c"], "a", true);
    expect(ranged).toEqual({ selectedIds: new Set(["a", "b", "c"]), anchorId: "a" });

    const toggled = toggleCaptureSelection?.(new Set(["a", "b"]), "b", ["a", "b"], "a", false);
    expect(toggled).toEqual({ selectedIds: new Set(["a"]), anchorId: "b" });
    expect(selectLoadedCaptures?.(["b", "a", "b"])).toEqual(new Set(["b", "a"]));
  });
});
