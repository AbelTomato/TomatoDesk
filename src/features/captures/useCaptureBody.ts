import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { fetchCaptureBody, getCaptureBody, type CaptureBody } from "../../lib/api";

const BODY_READY_EVENT = "capture-body-ready";
const BODY_FAILED_EVENT = "capture-body-failed";
/** 后端抓取总预算 10 秒，留 5 秒余量；后台事件没到达时兜底放开按钮。 */
const BODY_FETCH_TIMEOUT_MS = 15_000;

export function useCaptureBody(id: string | null) {
  const [body, setBody] = useState<CaptureBody | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const timeoutRef = useRef<number | null>(null);

  const clearPending = useCallback(() => {
    if (timeoutRef.current !== null) {
      window.clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
  }, []);

  useEffect(() => {
    if (!id) {
      clearPending();
      setBody(null);
      setLoading(false);
      setError(null);
      setNotice(null);
      setBusy(false);
      return;
    }

    const captureId = id;
    let disposed = false;
    const unlisten: Array<() => void> = [];
    setBody(null);
    setLoading(true);
    setError(null);
    setNotice(null);
    setBusy(false);

    async function load() {
      if (isTauri()) {
        try {
          const currentWindow = getCurrentWindow();
          const [ready, failed] = await Promise.all([
            currentWindow.listen<string>(BODY_READY_EVENT, (event) => {
              if (disposed || event.payload !== captureId) return;
              clearPending();
              void getCaptureBody(captureId)
                .then((next) => {
                  if (!disposed) setBody(next);
                })
                .catch((loadError) => {
                  if (!disposed) {
                    setError(loadError instanceof Error ? loadError.message : "正文加载失败。");
                  }
                })
                .finally(() => {
                  if (!disposed) setBusy(false);
                });
            }),
            currentWindow.listen<string>(BODY_FAILED_EVENT, (event) => {
              if (disposed || event.payload !== captureId) return;
              clearPending();
              setBusy(false);
              setNotice(
                "没能读到正文。登录墙站点需要先在「设置 · 网页抓取」里登录，或直接打开原链接。",
              );
            }),
          ]);
          if (disposed) {
            ready();
            failed();
          } else {
            unlisten.push(ready, failed);
          }
        } catch (listenError) {
          if (!disposed) {
            setError(listenError instanceof Error ? listenError.message : "正文事件监听失败。");
          }
        }
      }

      try {
        const current = await getCaptureBody(captureId);
        if (!disposed) setBody(current);
      } catch (loadError) {
        if (!disposed) {
          setError(loadError instanceof Error ? loadError.message : "正文加载失败。");
        }
      } finally {
        if (!disposed) setLoading(false);
      }
    }

    // 监听先 await 注册完才请求正文，按钮出现时监听已经在位；
    // 剩下的风险只是后台事件没发出来，由 readWithBrowser 的超时兜底接住。
    void load();
    return () => {
      disposed = true;
      clearPending();
      unlisten.forEach((stop) => stop());
    };
  }, [clearPending, id]);

  const updateBody = useCallback((next: CaptureBody) => {
    setBody(next);
  }, []);

  const readWithBrowser = useCallback(async () => {
    if (!id || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    clearPending();
    try {
      const current = await fetchCaptureBody(id);
      setBody(current);
      // 已有正文（含 preview mock）或非 Tauri 环境没有后台事件，直接收尾。
      if (current.body?.trim() || !isTauri()) {
        setBusy(false);
        return;
      }
      // 结果本应由事件推回；事件没到达时超时也要放开按钮，不能一直转圈。
      timeoutRef.current = window.setTimeout(() => {
        timeoutRef.current = null;
        setBusy(false);
        setNotice("读取正文超时，可重试或打开原链接。");
      }, BODY_FETCH_TIMEOUT_MS);
    } catch (readError) {
      setBusy(false);
      setError(readError instanceof Error ? readError.message : "读取正文失败，请重试。");
    }
  }, [busy, clearPending, id]);

  return { body, loading, error, notice, busy, readWithBrowser, updateBody };
}
