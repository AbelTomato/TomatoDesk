//! 轮次静默看门狗：只看「有没有任何 `session/update`」，不设整轮上限。
//!
//! 审批等待是唯一允许长时间没有更新的情形：工具调用正阻塞在用户决策上，
//! 网关会在审批终态后回工具结果，harness 随即发 `tool_call_update`。看门狗在
//! 截止时检查该会话是否还有未决审批单，有就顺延预算，避免 90 秒把正常等待误杀。

use std::time::Duration;

use tokio::sync::watch;

/// 一轮对话的两个「静默预算」（契约 §5）。
///
/// 不是整轮上限——一轮该跑多久由模型和工具决定，卡死定时器会把长任务误杀。
/// 卡住的是**没有任何 `session/update`** 的那段时间：真实 harness 挂在工具调用上时
/// 就是这种表现，界面上只剩一个转圈，用户除了取消没有别的办法。
#[derive(Debug, Clone, Copy)]
pub struct TurnTimeouts {
    /// 发出 `session/prompt` 后等第一个分片的上限。冷启动要建连接、跑系统提示，给宽一点。
    pub first_chunk: Duration,
    /// 两个分片之间的上限。工具调用可能很久没有正文，但 `tool_call_update` 也算进度。
    pub idle: Duration,
}

impl Default for TurnTimeouts {
    fn default() -> Self {
        Self {
            first_chunk: Duration::from_secs(45),
            idle: Duration::from_secs(90),
        }
    }
}

/// 静默超时的两种情形。文案不同：一个是「模型没开始」，一个是「模型卡住了」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stalled {
    FirstChunk,
    Idle,
}

/// 等下一个分片，等到就重置预算。与 `session/prompt` 赛跑，谁先结束谁说了算。
///
/// 用 `watch` 的「版本号变了」而不是定时轮询：分片可能几十毫秒一个，
/// 轮询要么太密（空转）要么太疏（误判卡住）。
///
/// `awaiting_approval` 在每次预算到期时调用：返回 `true` 表示当前有未决审批单，
/// 这段时间不算卡住，把截止时间顺延一个 `idle` 预算继续等。审批终态后网关会回
/// 工具结果、harness 会发 `tool_call_update`，进度自然恢复；若审批后仍无更新，
/// 下一个预算到期就会照常判定卡住。
pub(super) async fn watch_stall(
    progress: &mut watch::Receiver<u64>,
    timeouts: TurnTimeouts,
    mut awaiting_approval: impl FnMut() -> bool,
) -> Stalled {
    let mut seen = false;
    let mut deadline = tokio::time::Instant::now() + timeouts.first_chunk;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                if awaiting_approval() {
                    deadline = tokio::time::Instant::now() + timeouts.idle;
                    continue;
                }
                return if seen { Stalled::Idle } else { Stalled::FirstChunk };
            }
            changed = progress.changed() => {
                match changed {
                    Ok(()) => {
                        seen = true;
                        deadline = tokio::time::Instant::now() + timeouts.idle;
                    }
                    // 发送端随会话一起销毁，说明本轮已经收尾。把超时推到很远的将来，
                    // 让外层只等 prompt 自己的结果，而不是立刻报一个假的「卡住」。
                    Err(_) => deadline = tokio::time::Instant::now() + Duration::from_secs(86_400),
                }
            }
        }
    }
}

/// 静默超时的用户文案。与「已取消」必须能区分：一个是模型的问题，一个是用户的选择。
pub(super) fn stall_message(stalled: Option<Stalled>, timeouts: TurnTimeouts) -> Option<String> {
    match stalled? {
        Stalled::FirstChunk => Some(format!(
            "模型在 {}内没有开始响应，已停止等待",
            describe_budget(timeouts.first_chunk)
        )),
        Stalled::Idle => Some(format!(
            "模型超过 {}没有新输出，已停止等待",
            describe_budget(timeouts.idle)
        )),
    }
}

/// 预算的人话写法：45 秒 / 300 毫秒。测试用毫秒级预算，`as_secs()` 会印出「0 秒」。
fn describe_budget(budget: Duration) -> String {
    if budget.as_secs() >= 1 {
        format!("{} 秒", budget.as_secs())
    } else {
        format!("{} 毫秒", budget.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short_timeouts() -> TurnTimeouts {
        TurnTimeouts {
            first_chunk: Duration::from_millis(20),
            idle: Duration::from_millis(30),
        }
    }

    #[test]
    fn stall_messages_name_the_budget() {
        let timeouts = TurnTimeouts {
            first_chunk: Duration::from_secs(45),
            idle: Duration::from_millis(300),
        };
        let first = stall_message(Some(Stalled::FirstChunk), timeouts).expect("有文案");
        assert!(first.contains("45 秒"), "{first}");
        let idle = stall_message(Some(Stalled::Idle), timeouts).expect("有文案");
        // 毫秒级预算印成「0 秒」会让人以为配置没生效。
        assert!(idle.contains("300 毫秒"), "{idle}");
        assert!(stall_message(None, timeouts).is_none());
    }

    #[tokio::test]
    async fn pending_approval_keeps_the_watchdog_waiting() {
        let (progress, mut receiver) = watch::channel(0_u64);
        progress.send_modify(|seq| *seq += 1);
        let mut checks = 0;
        let stalled = watch_stall(&mut receiver, short_timeouts(), || {
            checks += 1;
            checks <= 2
        })
        .await;
        assert_eq!(stalled, Stalled::Idle);
        // 两次顺延之后仍无更新且审批已结束：看门狗必须恢复判定卡住。
        assert!(checks >= 3, "审批结束后没有重新判定卡住：{checks}");
    }

    #[tokio::test]
    async fn silence_without_approval_still_stalls() {
        let (_progress, mut receiver) = watch::channel(0_u64);
        let stalled = watch_stall(&mut receiver, short_timeouts(), || false).await;
        assert_eq!(stalled, Stalled::FirstChunk);
    }
}
