//! 归一化事件 → 16ms 合帧 → 单通道广播。
//!
//! 为什么必须在这里合帧：按 token 逐个 `emit` 会让前端每秒收到上百次事件，
//! 长回复直接掉帧；而且这是 M1 就要定死的事，M2 接真实 harness 之后前端
//! 才不会以为卡死。合帧在 Rust 侧完成，前端只做批量灌入。

use std::{sync::Arc, time::Duration};

use tauri::Emitter;
use tokio::sync::mpsc;

use crate::domain::agent::{AGENT_STREAM_EVENT, AgentEvent, StreamBatch, StreamPart};

/// 合帧窗口。16ms 约等于 60 帧/秒，再密也不会让界面更顺。
pub const COALESCE_WINDOW: Duration = Duration::from_millis(16);

/// 事件出口。Tauri 里是 `AppHandle`，测试里是内存收集器。
pub trait EventSink: Send + Sync {
    fn emit(&self, batch: &StreamBatch);
}

/// 把批次推给前端窗口。
pub struct TauriSink {
    app: tauri::AppHandle,
}

impl TauriSink {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

impl EventSink for TauriSink {
    fn emit(&self, batch: &StreamBatch) {
        // 窗口已经关掉时发送会失败，这是正常收尾，不是错误。
        let _ = self.app.emit(AGENT_STREAM_EVENT, batch);
    }
}

/// 会话侧只持有这个入口；真正的合帧任务在后台跑。
#[derive(Clone)]
pub struct StreamHub {
    sender: mpsc::UnboundedSender<AgentEvent>,
}

impl StreamHub {
    /// 起合帧任务。返回的 hub 可以克隆给多个会话。
    pub fn start(sink: Arc<dyn EventSink>) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(run(receiver, sink));
        Self { sender }
    }

    pub fn send(&self, event: AgentEvent) {
        // 接收端随应用退出一起消失；此时丢弃事件即可。
        let _ = self.sender.send(event);
    }

    /// 在调用方已有的 tokio runtime 里起合帧任务。
    ///
    /// 集成测试没有 Tauri 的全局 runtime，用它来驱动同一条管线；
    /// 发布构建里不会出现这个入口。
    #[cfg(any(test, feature = "fixtures"))]
    pub fn start_in_current_runtime(sink: Arc<dyn EventSink>) -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        tokio::spawn(run(receiver, sink));
        Self { sender }
    }
}

async fn run(mut receiver: mpsc::UnboundedReceiver<AgentEvent>, sink: Arc<dyn EventSink>) {
    let mut ticker = tokio::time::interval(COALESCE_WINDOW);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending = Pending::default();

    loop {
        tokio::select! {
            incoming = receiver.recv() => match incoming {
                Some(event) => {
                    if event.is_delta() {
                        pending.push(&event);
                    } else {
                        // 语义事件不合并，但必须先把之前攒的增量吐出去，否则顺序会乱。
                        flush(&mut pending, sink.as_ref());
                        sink.emit(&event_batch(event));
                    }
                }
                None => {
                    flush(&mut pending, sink.as_ref());
                    break;
                }
            },
            _ = ticker.tick() => flush(&mut pending, sink.as_ref()),
        }
    }
}

fn flush(pending: &mut Pending, sink: &dyn EventSink) {
    for batch in pending.take_batches() {
        sink.emit(&batch);
    }
}

fn event_batch(event: AgentEvent) -> StreamBatch {
    StreamBatch {
        conversation_id: event.conversation_id().to_owned(),
        message_id: event.message_id().map(ToOwned::to_owned),
        parts: Vec::new(),
        events: vec![event],
    }
}

/// 攒着的增量。按 `(会话, 消息, 类型)` 拼字符串，保持首次出现顺序。
#[derive(Default)]
struct Pending {
    /// `(conversation_id, message_id, kind, text)`
    parts: Vec<(String, String, String, String)>,
}

impl Pending {
    fn push(&mut self, event: &AgentEvent) {
        let (kind, text) = match event {
            AgentEvent::TextDelta { text, .. } => ("text", text),
            AgentEvent::ReasoningDelta { text, .. } => ("reasoning", text),
            _ => return,
        };
        let conversation_id = event.conversation_id().to_owned();
        let message_id = event.message_id().unwrap_or_default().to_owned();

        if let Some(part) = self
            .parts
            .iter_mut()
            .find(|(conversation, message, existing, _)| {
                *conversation == conversation_id && *message == message_id && existing == kind
            })
        {
            part.3.push_str(text);
            return;
        }
        self.parts
            .push((conversation_id, message_id, kind.to_owned(), text.clone()));
    }

    fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// 一批 = 一条消息的一段增量。同一消息的正文与思考合在同一批里，前端一次灌入。
    fn take_batches(&mut self) -> Vec<StreamBatch> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut batches: Vec<StreamBatch> = Vec::new();
        for (conversation_id, message_id, kind, text) in self.parts.drain(..) {
            if let Some(batch) = batches.iter_mut().find(|batch| {
                batch.conversation_id == conversation_id
                    && batch.message_id.as_deref() == Some(message_id.as_str())
            }) {
                batch.parts.push(StreamPart { kind, text });
                continue;
            }
            batches.push(StreamBatch {
                conversation_id,
                message_id: Some(message_id),
                parts: vec![StreamPart { kind, text }],
                events: Vec::new(),
            });
        }
        batches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::agent::AgentEvent;
    use std::sync::Mutex;

    fn delta(conversation: &str, message: &str, text: &str) -> AgentEvent {
        AgentEvent::TextDelta {
            conversation_id: conversation.into(),
            message_id: message.into(),
            text: text.into(),
        }
    }

    fn reasoning(conversation: &str, message: &str, text: &str) -> AgentEvent {
        AgentEvent::ReasoningDelta {
            conversation_id: conversation.into(),
            message_id: message.into(),
            text: text.into(),
        }
    }

    #[test]
    fn same_message_deltas_collapse_into_one_part() {
        let mut pending = Pending::default();
        pending.push(&delta("c1", "m1", "你"));
        pending.push(&delta("c1", "m1", "好"));
        pending.push(&delta("c1", "m1", "。"));

        let batches = pending.take_batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].parts.len(), 1);
        assert_eq!(batches[0].parts[0].kind, "text");
        assert_eq!(batches[0].parts[0].text, "你好。");
        assert!(pending.is_empty());
    }

    #[test]
    fn text_and_reasoning_stay_separate_parts() {
        let mut pending = Pending::default();
        pending.push(&delta("c1", "m1", "答案"));
        pending.push(&reasoning("c1", "m1", "先想想"));

        let batches = pending.take_batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].parts.len(), 2);
        assert_eq!(batches[0].parts[0].kind, "text");
        assert_eq!(batches[0].parts[1].kind, "reasoning");
    }

    #[test]
    fn different_messages_get_their_own_batches() {
        let mut pending = Pending::default();
        pending.push(&delta("c1", "m1", "甲"));
        pending.push(&delta("c1", "m2", "乙"));

        let batches = pending.take_batches();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].message_id.as_deref(), Some("m1"));
        assert_eq!(batches[1].message_id.as_deref(), Some("m2"));
    }

    struct CollectingSink {
        batches: Mutex<Vec<StreamBatch>>,
    }

    impl EventSink for CollectingSink {
        fn emit(&self, batch: &StreamBatch) {
            if let Ok(mut batches) = self.batches.lock() {
                batches.push(batch.clone());
            }
        }
    }

    /// 测试里直接起合帧任务，不经过 Tauri 的全局 runtime。
    fn hub_with(sink: Arc<dyn EventSink>) -> StreamHub {
        let (sender, receiver) = mpsc::unbounded_channel();
        tokio::spawn(run(receiver, sink));
        StreamHub { sender }
    }

    #[test]
    fn hub_caps_event_rate_and_preserves_text() {
        let sink = Arc::new(CollectingSink {
            batches: Mutex::new(Vec::new()),
        });

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let hub = hub_with(sink.clone());
            for index in 0..200 {
                hub.send(delta("c1", "m1", &index.to_string()));
            }
            // 200 个 delta 全在同一个 16ms 窗口内，最多吐出两三批。
            tokio::time::sleep(Duration::from_millis(80)).await;
        });

        let batches = sink.batches.lock().expect("lock");
        assert!(!batches.is_empty(), "至少有一批");
        assert!(
            batches.len() <= 5,
            "合帧后批次数应远小于 200，实际 {}",
            batches.len()
        );
        let text = batches
            .iter()
            .flat_map(|batch| batch.parts.iter())
            .map(|part| part.text.as_str())
            .collect::<String>();
        let expected = (0..200).map(|index| index.to_string()).collect::<String>();
        assert_eq!(text, expected, "合帧不能丢字或改顺序");
    }

    #[test]
    fn semantic_event_flushes_pending_deltas_first() {
        let sink = Arc::new(CollectingSink {
            batches: Mutex::new(Vec::new()),
        });

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let hub = hub_with(sink.clone());
            hub.send(delta("c1", "m1", "正文"));
            hub.send(AgentEvent::TurnCompleted {
                conversation_id: "c1".into(),
                message_id: "m1".into(),
                stop_reason: "end_turn".into(),
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
        });

        let batches = sink.batches.lock().expect("lock");
        assert!(batches.len() >= 2);
        assert_eq!(batches[0].parts[0].text, "正文");
        assert!(matches!(
            batches[1].events.first(),
            Some(AgentEvent::TurnCompleted { .. })
        ));
    }
}
