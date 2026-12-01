import { describe, expect, it } from "vitest";

import { splitMarkdownBlocks } from "./markdownBlocks";

describe("splitMarkdownBlocks", () => {
  it("把空文本当作空尾部", () => {
    expect(splitMarkdownBlocks("")).toEqual({ closed: [], tail: "" });
  });

  it("只有一段未闭合内容时全在尾部", () => {
    expect(splitMarkdownBlocks("第一行\n第二行")).toEqual({
      closed: [],
      tail: "第一行\n第二行",
    });
  });

  it("空行切段，最后一段留在尾部", () => {
    const blocks = splitMarkdownBlocks("第一段\n\n第二段\n\n第三段");
    expect(blocks.closed).toEqual(["第一段", "第二段"]);
    expect(blocks.tail).toBe("第三段");
  });

  it("已闭合的代码块单独成段", () => {
    const source = "说明\n\n```js\nconst a = 1;\n```\n\n后续";
    const blocks = splitMarkdownBlocks(source);
    expect(blocks.closed).toEqual(["说明", "```js\nconst a = 1;\n```"]);
    expect(blocks.tail).toBe("后续");
  });

  it("代码围栏里的空行不切段", () => {
    const source = "```js\nconst a = 1;\n\nconst b = 2;\n```";
    const blocks = splitMarkdownBlocks(source);
    expect(blocks.closed).toEqual([]);
    expect(blocks.tail).toBe(source);
  });

  it("未闭合的代码围栏整段留在尾部", () => {
    const blocks = splitMarkdownBlocks("正文\n\n```js\nlet a = 1;");
    expect(blocks.closed).toEqual(["正文"]);
    expect(blocks.tail).toBe("```js\nlet a = 1;");
  });

  it("闭合块的字符串在追加尾部时保持不变", () => {
    const first = splitMarkdownBlocks("第一段\n\n正在输");
    const second = splitMarkdownBlocks("第一段\n\n正在输入更多");
    expect(first.closed).toEqual(second.closed);
  });
});
