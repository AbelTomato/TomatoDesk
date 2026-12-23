//! 审批中心：Agent 写操作的唯一挂起与决策入口。
//!
//! 单一状态机 `pending → approved / rejected / expired`，终态不可再变：
//! - 请求：落库 pending、登记等待方、推 `approval_requested`，并按有效期定时过期；
//! - 决策：只允许处理 pending，落终态后唤醒等待方并推 `approval_resolved`；
//! - 过期：有效期到、会话取消/退出/删除、进程重启回收都走同一条过期路径。
//!
//! 这里不执行写操作：批准后由调用方（当前是 MCP 网关）经统一用例写入，再用
//! `record_result` 回填结果摘要留痕。

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::sync::oneshot;

use crate::{
    domain::{ApprovalRequest, ApprovalStatus, NewApprovalRequest},
    infrastructure::db::{Database, DbError},
};

use super::agent::StreamHub;
use crate::domain::agent::AgentEvent;

/// 审批单默认有效期：超时自动过期，等待中的工具调用收到过期错误。
pub const DEFAULT_APPROVAL_TTL: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub enum ApprovalError {
    Database(DbError),
    NotFound,
    /// 审批单已到终态（已批准、已拒绝或已过期），不能再决策。
    AlreadyResolved(ApprovalStatus),
}

impl std::fmt::Display for ApprovalError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "审批单读写失败：{error}"),
            Self::NotFound => formatter.write_str("审批单不存在"),
            Self::AlreadyResolved(ApprovalStatus::Expired) => formatter.write_str("审批单已过期"),
            Self::AlreadyResolved(ApprovalStatus::Approved) => formatter.write_str("审批单已批准"),
            Self::AlreadyResolved(ApprovalStatus::Rejected) => formatter.write_str("审批单已拒绝"),
            Self::AlreadyResolved(ApprovalStatus::Pending) => {
                formatter.write_str("审批单仍在等待处理")
            }
        }
    }
}

impl std::error::Error for ApprovalError {}

impl From<DbError> for ApprovalError {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

/// 等待方的结论。与 `ApprovalStatus` 一一对应，只暴露终态三种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approved,
    Rejected,
    Expired,
}

impl ApprovalDecision {
    pub fn status(self) -> ApprovalStatus {
        match self {
            Self::Approved => ApprovalStatus::Approved,
            Self::Rejected => ApprovalStatus::Rejected,
            Self::Expired => ApprovalStatus::Expired,
        }
    }
}

/// 数据面变更通知：写工具经审批落库后调用，界面据此刷新角标与列表。
pub type DataNotifier = Arc<dyn Fn() + Send + Sync>;

pub struct ApprovalCenter {
    database: Database,
    hub: StreamHub,
    ttl: Duration,
    waiters: Mutex<HashMap<String, oneshot::Sender<ApprovalDecision>>>,
    data_notifier: Option<DataNotifier>,
}

impl ApprovalCenter {
    pub fn new(database: Database, hub: StreamHub) -> Self {
        Self {
            database,
            hub,
            ttl: DEFAULT_APPROVAL_TTL,
            waiters: Mutex::new(HashMap::new()),
            data_notifier: None,
        }
    }

    /// 覆盖有效期。集成测试用毫秒级的值跑过期路径，不必真等 5 分钟。
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// 注入数据面变更通知（桌面端用 Tauri 事件通知界面刷新）。
    pub fn with_data_notifier(mut self, notifier: DataNotifier) -> Self {
        self.data_notifier = Some(notifier);
        self
    }

    /// 写工具已落库：通知界面刷新，失败不影响工具结果本身。
    pub fn notify_data_changed(&self) {
        if let Some(notifier) = &self.data_notifier {
            notifier();
        }
    }

    /// 启动时回收上次进程残留的待批单：重启后没人能再批准它们。
    pub fn expire_stale(&self) -> Result<usize, ApprovalError> {
        let expired = self.database.approvals().expire_all_pending()?;
        for request in &expired {
            self.emit_resolved(request);
        }
        Ok(expired.len())
    }

    /// 待批队列；传 `conversation_id` 时只返回该会话的。
    pub fn pending(
        &self,
        conversation_id: Option<&str>,
    ) -> Result<Vec<ApprovalRequest>, ApprovalError> {
        let mut pending = self.database.approvals().list_pending()?;
        if let Some(conversation_id) = conversation_id {
            pending.retain(|request| request.conversation_id == conversation_id);
        }
        Ok(pending)
    }

    pub fn get(&self, id: &str) -> Result<Option<ApprovalRequest>, ApprovalError> {
        Ok(self.database.approvals().get(id)?)
    }

    /// 该会话是否还有未决审批单。
    ///
    /// 轮次静默看门狗据此把「等待用户点同意」排除在卡住判定之外；读库失败按
    /// 无待批处理，宁可让看门狗照常兜底，也不把真卡住的轮次永久挂起。
    pub fn has_pending_for(&self, conversation_id: &str) -> bool {
        self.database
            .approvals()
            .list_pending()
            .is_ok_and(|pending| {
                pending
                    .iter()
                    .any(|request| request.conversation_id == conversation_id)
            })
    }

    /// 生成审批单并登记等待方。有效期由审批中心统一设定，入参里的 `ttl_secs` 被覆盖。
    pub fn request(
        self: &Arc<Self>,
        mut draft: NewApprovalRequest,
    ) -> Result<(ApprovalRequest, oneshot::Receiver<ApprovalDecision>), ApprovalError> {
        draft.ttl_secs = self.ttl.as_secs().max(1) as i64;
        let request = self.database.approvals().create(draft)?;
        let (sender, receiver) = oneshot::channel();
        self.waiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request.id.clone(), sender);
        self.hub.send(AgentEvent::ApprovalRequested {
            conversation_id: request.conversation_id.clone(),
            request: request.clone(),
        });

        // 到期自动过期：即使调用方已经消失，库里的待批单也不会永远挂着。
        let center = Arc::clone(self);
        let id = request.id.clone();
        let ttl = self.ttl;
        tokio::spawn(async move {
            tokio::time::sleep(ttl).await;
            let _ = center.expire(&id);
        });

        Ok((request, receiver))
    }

    /// 用户决策：同意或拒绝。只有 pending 可迁移；已被处理时返回 `AlreadyResolved`。
    pub fn decide(&self, id: &str, approve: bool) -> Result<ApprovalRequest, ApprovalError> {
        let status = if approve {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        let Some(resolved) = self.database.approvals().resolve(id, status, None)? else {
            return match self.database.approvals().get(id)? {
                Some(existing) => Err(ApprovalError::AlreadyResolved(existing.status)),
                None => Err(ApprovalError::NotFound),
            };
        };
        let decision = if approve {
            ApprovalDecision::Approved
        } else {
            ApprovalDecision::Rejected
        };
        self.settle(&resolved, decision);
        Ok(resolved)
    }

    /// 把单张待批单置为过期；已被处理或不存在时返回 `None`。
    pub fn expire(&self, id: &str) -> Result<Option<ApprovalRequest>, ApprovalError> {
        let Some(resolved) =
            self.database
                .approvals()
                .resolve(id, ApprovalStatus::Expired, None)?
        else {
            return Ok(None);
        };
        self.settle(&resolved, ApprovalDecision::Expired);
        Ok(Some(resolved))
    }

    /// 会话取消或 harness 退出：只过期属于这个会话实例的待批单。
    ///
    /// 按 `session_id` 过滤而不是整个会话：旧进程晚退时不能误伤新会话刚生成的审批单。
    pub fn expire_session(
        &self,
        conversation_id: &str,
        session_id: &str,
    ) -> Result<usize, ApprovalError> {
        let pending = self.database.approvals().list_pending()?;
        let mut expired = 0;
        for request in pending {
            if request.conversation_id != conversation_id
                || request.session_id.as_deref() != Some(session_id)
            {
                continue;
            }
            if let Some(resolved) =
                self.database
                    .approvals()
                    .resolve(&request.id, ApprovalStatus::Expired, None)?
            {
                self.settle(&resolved, ApprovalDecision::Expired);
                expired += 1;
            }
        }
        Ok(expired)
    }

    /// 删除会话：属于它的待批单全部过期。
    pub fn expire_conversation(&self, conversation_id: &str) -> Result<usize, ApprovalError> {
        let expired = self
            .database
            .approvals()
            .expire_conversation(conversation_id)?;
        for request in &expired {
            self.settle(request, ApprovalDecision::Expired);
        }
        Ok(expired.len())
    }

    /// 审批通过并执行后回填结果摘要（审计留痕）。
    pub fn record_result(&self, id: &str, result_json: &str) -> Result<(), ApprovalError> {
        self.database.approvals().set_result(id, result_json)?;
        Ok(())
    }

    /// 落终态后的统一收尾：唤醒等待方（只唤醒一次）并通知前端。
    fn settle(&self, resolved: &ApprovalRequest, decision: ApprovalDecision) {
        let waiter = self
            .waiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&resolved.id);
        if let Some(sender) = waiter {
            let _ = sender.send(decision);
        }
        self.emit_resolved(resolved);
    }

    fn emit_resolved(&self, request: &ApprovalRequest) {
        self.hub.send(AgentEvent::ApprovalResolved {
            conversation_id: request.conversation_id.clone(),
            approval_id: request.id.clone(),
            status: request.status,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use crate::{
        domain::agent::{AgentEvent, StreamBatch},
        domain::{ApprovalSource, SideEffect},
    };

    use super::*;

    struct CollectingSink {
        batches: StdMutex<Vec<StreamBatch>>,
    }

    impl super::super::agent::EventSink for CollectingSink {
        fn emit(&self, batch: &StreamBatch) {
            self.batches.lock().unwrap().push(batch.clone());
        }
    }

    fn center(ttl: Duration) -> (Arc<ApprovalCenter>, Arc<CollectingSink>) {
        let database = Database::in_memory().unwrap();
        database.migrate().unwrap();
        let sink = Arc::new(CollectingSink {
            batches: StdMutex::new(Vec::new()),
        });
        let hub = StreamHub::start_in_current_runtime(sink.clone());
        (
            Arc::new(ApprovalCenter::new(database, hub).with_ttl(ttl)),
            sink,
        )
    }

    fn draft() -> NewApprovalRequest {
        NewApprovalRequest {
            conversation_id: "c1".into(),
            session_id: Some("s1".into()),
            source: ApprovalSource::McpTool,
            tool_name: "create_task".into(),
            title: "新建待办「整理周报」".into(),
            arguments_json: r#"{"title":"整理周报"}"#.into(),
            side_effect: SideEffect::Write,
            ttl_secs: 0,
        }
    }

    fn events(sink: &CollectingSink) -> Vec<AgentEvent> {
        sink.batches
            .lock()
            .unwrap()
            .iter()
            .flat_map(|batch| batch.events.clone())
            .collect()
    }

    #[tokio::test]
    async fn approve_wakes_waiter_and_emits_resolved() {
        let (center, sink) = center(Duration::from_secs(300));
        let (request, receiver) = center.request(draft()).unwrap();
        assert_eq!(request.status, ApprovalStatus::Pending);
        assert_eq!(center.pending(Some("c1")).unwrap().len(), 1);

        let resolved = center.decide(&request.id, true).unwrap();
        assert_eq!(resolved.status, ApprovalStatus::Approved);
        assert_eq!(receiver.await.unwrap(), ApprovalDecision::Approved);
        center
            .record_result(&request.id, r#"{"taskId":"t1"}"#)
            .unwrap();
        let stored = center.get(&request.id).unwrap().unwrap();
        assert_eq!(stored.result_json.as_deref(), Some(r#"{"taskId":"t1"}"#));
        assert!(matches!(
            center.decide(&request.id, false),
            Err(ApprovalError::AlreadyResolved(ApprovalStatus::Approved))
        ));

        tokio::time::sleep(Duration::from_millis(40)).await;
        let events = events(&sink);
        assert!(matches!(events[0], AgentEvent::ApprovalRequested { .. }));
        assert!(matches!(
            events.last(),
            Some(AgentEvent::ApprovalResolved {
                status: ApprovalStatus::Approved,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn rejection_wakes_waiter_without_result() {
        let (center, _sink) = center(Duration::from_secs(300));
        let (request, receiver) = center.request(draft()).unwrap();
        let resolved = center.decide(&request.id, false).unwrap();
        assert_eq!(resolved.status, ApprovalStatus::Rejected);
        assert!(resolved.result_json.is_none());
        assert_eq!(receiver.await.unwrap(), ApprovalDecision::Rejected);
    }

    #[tokio::test]
    async fn ttl_expires_pending_request_and_wakes_waiter() {
        let (center, _sink) = center(Duration::from_millis(60));
        let (request, receiver) = center.request(draft()).unwrap();
        assert_eq!(receiver.await.unwrap(), ApprovalDecision::Expired);
        let stored = center.get(&request.id).unwrap().unwrap();
        assert_eq!(stored.status, ApprovalStatus::Expired);
        assert!(center.pending(None).unwrap().is_empty());
        assert!(matches!(
            center.decide(&request.id, true),
            Err(ApprovalError::AlreadyResolved(ApprovalStatus::Expired))
        ));
    }

    #[tokio::test]
    async fn expire_session_leaves_other_sessions_and_conversations_alone() {
        let (center, _sink) = center(Duration::from_secs(300));
        let (first, first_waiter) = center.request(draft()).unwrap();
        let (second, _second_waiter) = center.request(draft()).unwrap();
        let mut other = draft();
        other.conversation_id = "c2".into();
        let (third, _third_waiter) = center.request(other).unwrap();

        assert_eq!(center.expire_session("c1", "s1").unwrap(), 2);
        assert_eq!(first_waiter.await.unwrap(), ApprovalDecision::Expired);
        assert_eq!(
            center.get(&first.id).unwrap().unwrap().status,
            ApprovalStatus::Expired
        );
        assert_eq!(
            center.get(&second.id).unwrap().unwrap().status,
            ApprovalStatus::Expired
        );
        assert_eq!(
            center.get(&third.id).unwrap().unwrap().status,
            ApprovalStatus::Pending
        );
        assert_eq!(center.expire_conversation("c2").unwrap(), 1);
        assert!(center.pending(None).unwrap().is_empty());
    }

    #[tokio::test]
    async fn expire_stale_reclaims_leftover_pending_rows() {
        let (center, _sink) = center(Duration::from_secs(300));
        let (request, _waiter) = center.request(draft()).unwrap();
        assert_eq!(center.expire_stale().unwrap(), 1);
        assert_eq!(
            center.get(&request.id).unwrap().unwrap().status,
            ApprovalStatus::Expired
        );
    }

    #[tokio::test]
    async fn pending_check_is_scoped_to_the_conversation() {
        let (center, _sink) = center(Duration::from_secs(300));
        assert!(!center.has_pending_for("c1"));
        let (request, _waiter) = center.request(draft()).unwrap();
        assert!(center.has_pending_for("c1"));
        assert!(!center.has_pending_for("c2"));
        center.decide(&request.id, false).unwrap();
        assert!(!center.has_pending_for("c1"));
    }
}
