/**
 * 流式 Markdown 的分块。
 *
 * 规则只有两条：空行分段、代码围栏内不切分。
 * 已闭合的块是稳定字符串，可以 memo；只有尾部会随每个 delta 变化。
 * 不闭合的代码围栏整段留在尾部——半截代码块按 Markdown 渲染会闪烁。
 */

export interface MarkdownBlocks {
  /** 已闭合的块，按出现顺序；内容不再变化。 */
  closed: string[];
  /** 还没闭合的尾部，随增量增长。 */
  tail: string;
}

export function splitMarkdownBlocks(source: string): MarkdownBlocks {
  if (!source) return { closed: [], tail: "" };

  const lines = source.split("\n");
  const closed: string[] = [];
  let buffer: string[] = [];
  let fence: string | null = null;

  const flush = () => {
    const block = buffer.join("\n").trim();
    if (block) closed.push(block);
    buffer = [];
  };

  for (const line of lines) {
    const trimmed = line.trimStart();

    if (fence) {
      buffer.push(line);
      // 围栏闭合：与开启同种符号、长度不短于开启即可。
      if (trimmed.startsWith(fence)) fence = null;
      continue;
    }

    if (trimmed.startsWith("```") || trimmed.startsWith("~~~")) {
      fence = trimmed.slice(0, 3);
      buffer.push(line);
      continue;
    }

    if (line.trim() === "") {
      flush();
      continue;
    }

    buffer.push(line);
  }

  return { closed, tail: buffer.join("\n") };
}
