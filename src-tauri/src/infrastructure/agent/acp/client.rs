//! 请求路由：id 自增、pending 表、超时与通知发送。
//!
//! 这一层只管「把请求发出去、把响应领回来」，不关心 stdout 从哪来。
//! 传输（子进程管道）在 `process.rs`，因此单测可以塞一个假通道进来。

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use super::{
    error::{AcpError, AcpResult},
    frame,
    protocol::{JsonRpcNotification, JsonRpcRequest},
};

/// 未注册的响应（超时后才回来的那种）直接丢弃，不报错。
pub struct AcpClient {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<AcpResult<Value>>>>,
    outgoing: mpsc::UnboundedSender<String>,
}

impl AcpClient {
    pub fn new(outgoing: mpsc::UnboundedSender<String>) -> Self {
        Self {
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            outgoing,
        }
    }

    /// 发一个请求并等响应。`timeout` 为 `None` 表示不设上限（`session/prompt` 就是这样：
    /// 一轮对话该跑多久由用户取消或进程退出决定，不由计时器决定）。
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
        stage: &'static str,
    ) -> AcpResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| AcpError::Protocol("pending 表锁失效".into()))?;
            pending.insert(id, sender);
        }

        let line = frame::encode(&JsonRpcRequest::new(id, method, params))?;
        if self.outgoing.send(line).is_err() {
            self.forget(id);
            return Err(AcpError::Exited(None));
        }

        let outcome = match timeout {
            Some(limit) => match tokio::time::timeout(limit, receiver).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err(AcpError::Exited(None)),
                Err(_) => {
                    // 超时的请求不再接收响应：晚到的结果没有语义，留着只会串到下一轮。
                    self.forget(id);
                    Err(AcpError::Timeout(stage))
                }
            },
            None => match receiver.await {
                Ok(result) => result,
                Err(_) => Err(AcpError::Exited(None)),
            },
        };
        // 帧里只有 message 和 code，「哪一步被拒」不在里面：补上阶段名，
        // 否则一条 `Invalid params` 无法区分是握手、建会话还是一轮对话。
        outcome.map_err(|error| match error {
            AcpError::Protocol(message) => AcpError::Protocol(format!("{stage}: {message}")),
            other => other,
        })
    }

    /// 发通知（无 id、无响应）。`session/cancel` 走这条路。
    pub fn notify(&self, method: &str, params: Value) -> AcpResult<()> {
        let line = frame::encode(&JsonRpcNotification::new(method, params))?;
        self.outgoing.send(line).map_err(|_| AcpError::Exited(None))
    }

    /// 发送一帧原始文本，供「拒绝 harness 请求」这类被动回复使用。
    pub(crate) fn send_raw(&self, line: String) -> AcpResult<()> {
        self.outgoing.send(line).map_err(|_| AcpError::Exited(None))
    }

    /// 收到响应：唤醒等待方。找不到对应 id 说明请求已超时，忽略。
    pub(crate) fn resolve(&self, id: u64, result: AcpResult<Value>) {
        let sender = self.pending.lock().ok().and_then(|mut map| map.remove(&id));
        if let Some(sender) = sender {
            let _ = sender.send(result);
        }
    }

    /// 进程退出或协议崩了：让所有等待方立刻失败，避免命令层一直挂着。
    pub(crate) fn fail_all(&self, error: AcpError) {
        let waiters = self
            .pending
            .lock()
            .map(|mut map| map.drain().map(|(_, sender)| sender).collect::<Vec<_>>())
            .unwrap_or_default();
        for sender in waiters {
            let _ = sender.send(Err(error.clone()));
        }
    }

    fn forget(&self, id: u64) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&id);
        }
    }

    #[cfg(test)]
    fn pending_count(&self) -> usize {
        self.pending.lock().map(|map| map.len()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{sync::Arc, time::Duration};

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
    }

    #[test]
    fn resolves_pending_request() {
        let (sender, mut outgoing) = mpsc::unbounded_channel();
        let client = Arc::new(AcpClient::new(sender));

        runtime().block_on(async {
            // 请求是惰性的：先让它跑起来，帧才会写进通道。
            let request = {
                let client = client.clone();
                tokio::spawn(async move {
                    client
                        .request(
                            "initialize",
                            json!({}),
                            Some(Duration::from_secs(1)),
                            "initialize",
                        )
                        .await
                })
            };
            let line = outgoing.recv().await.expect("frame is written");
            let id = serde_json::from_str::<Value>(line.trim())
                .ok()
                .and_then(|value| value["id"].as_u64())
                .expect("id present");
            client.resolve(id, Ok(json!({"protocolVersion": 1})));

            let result = request
                .await
                .expect("task joins")
                .expect("request resolves");
            assert_eq!(result["protocolVersion"], json!(1));
            assert_eq!(client.pending_count(), 0);
        });
    }

    #[test]
    fn times_out_and_drops_late_response() {
        let (sender, _outgoing) = mpsc::unbounded_channel();
        let client = AcpClient::new(sender);

        runtime().block_on(async {
            let error = client
                .request(
                    "session/new",
                    json!({}),
                    Some(Duration::from_millis(20)),
                    "session/new",
                )
                .await
                .expect_err("should time out");
            assert!(matches!(error, AcpError::Timeout("session/new")));
            assert_eq!(client.pending_count(), 0);

            // 晚到的响应没有等待方，不能 panic，也不能留在表里。
            client.resolve(1, Ok(json!({})));
            assert_eq!(client.pending_count(), 0);
        });
    }

    #[test]
    fn process_exit_fails_waiters() {
        let (sender, _outgoing) = mpsc::unbounded_channel();
        let client = Arc::new(AcpClient::new(sender));

        runtime().block_on(async {
            let request = {
                let client = client.clone();
                tokio::spawn(async move {
                    client
                        .request("session/prompt", json!({}), None, "session/prompt")
                        .await
                })
            };
            // 让请求先登记进 pending 表，再模拟进程退出。
            tokio::task::yield_now().await;
            client.fail_all(AcpError::Exited(Some(1)));

            let error = request
                .await
                .expect("task joins")
                .expect_err("should fail with exit");
            assert_eq!(error, AcpError::Exited(Some(1)));
        });
    }

    #[test]
    fn closed_transport_reports_exit() {
        let (sender, outgoing) = mpsc::unbounded_channel();
        drop(outgoing);
        let client = AcpClient::new(sender);

        runtime().block_on(async {
            let error = client
                .notify("session/cancel", json!({}))
                .expect_err("closed channel");
            assert_eq!(error, AcpError::Exited(None));
        });
    }
}
