/**
 * 流式 Markdown：分块渲染 + 已闭合块 memo + 尾部 80ms 防抖。
 *
 * 为什么不在每个 delta 上重解析整段：一次 2000 字的回复会产生上千次解析，
 * 主线程直接卡住。分块后只有尾部在变，已闭合的块是稳定字符串，memo 直接跳过。
 */

import { memo, useEffect, useMemo, useState } from "react";

import Markdown from "../../components/markdown/Markdown";
import { splitMarkdownBlocks } from "./markdownBlocks";

/** 尾部升级为 Markdown 前的等待时间：够把一串连续字符收完，又感觉不到停顿。 */
const TAIL_DEBOUNCE_MS = 80;

const ClosedBlocks = memo(
  function ClosedBlocks({ blocks }: { blocks: string[] }) {
    return (
      <>
        {blocks.map((block, index) => (
          // 块内容是不变的字符串，下标即稳定 key。
          <Markdown key={index} source={block} baseUrl="" />
        ))}
      </>
    );
  },
  // 只有块内容变化才重渲染：尾部增长不该牵动已闭合的段落。
  (previous, next) =>
    previous.blocks.length === next.blocks.length &&
    previous.blocks.every((block, index) => block === next.blocks[index]),
);

function useDebounced<T>(value: T, delay: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), delay);
    return () => window.clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

function MarkdownStream({ text }: { text: string }) {
  const { closed, tail } = useMemo(() => splitMarkdownBlocks(text), [text]);
  const settledTail = useDebounced(tail, TAIL_DEBOUNCE_MS);
  const tailSettled = settledTail === tail;

  return (
    <div className="markdown">
      <ClosedBlocks blocks={closed} />
      {tail ? (
        tailSettled ? (
          <Markdown source={tail} baseUrl="" />
        ) : (
          // 流式期间尾部走纯文本：观感几乎无差别，开销差一个数量级。
          <p className="whitespace-pre-wrap">{tail}</p>
        )
      ) : null}
    </div>
  );
}

export default memo(MarkdownStream);
