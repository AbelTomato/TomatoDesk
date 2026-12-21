//! 审批中心命令：查当前会话的待批单、提交同意/拒绝。
//!
//! 状态机与事件推送都在 `application::approval`；命令层只做入参校验与错误映射。

use std::sync::Arc;

use serde::Deserialize;
use tauri::State;

use crate::{application::approval::ApprovalCenter, domain::ApprovalRequest};

use super::{
    dto::parse_input,
    error::{CommandError, CommandResult},
};

const MAX_ID_LENGTH: usize = 128;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PendingApprovalsInput {
    conversation_id: Option<String>,
}

impl PendingApprovalsInput {
    fn validate(self) -> CommandResult<Option<String>> {
        match self.conversation_id.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => {
                if value.chars().count() > MAX_ID_LENGTH {
                    return Err(CommandError::validation(format!(
                        "conversationId cannot exceed {MAX_ID_LENGTH} characters"
                    )));
                }
                Ok(Some(value.to_owned()))
            }
            _ => Ok(None),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct DecideApprovalInput {
    approval_id: String,
    approve: bool,
}

impl DecideApprovalInput {
    fn validate(self) -> CommandResult<(String, bool)> {
        let approval_id = self.approval_id.trim();
        if approval_id.is_empty() {
            return Err(CommandError::validation("approvalId cannot be empty"));
        }
        if approval_id.chars().count() > MAX_ID_LENGTH {
            return Err(CommandError::validation(format!(
                "approvalId cannot exceed {MAX_ID_LENGTH} characters"
            )));
        }
        Ok((approval_id.to_owned(), self.approve))
    }
}

pub(super) fn list_pending_approvals_in(
    center: &ApprovalCenter,
    input: PendingApprovalsInput,
) -> CommandResult<Vec<ApprovalRequest>> {
    let conversation_id = input.validate()?;
    center
        .pending(conversation_id.as_deref())
        .map_err(Into::into)
}

pub(super) fn decide_approval_in(
    center: &ApprovalCenter,
    input: DecideApprovalInput,
) -> CommandResult<ApprovalRequest> {
    let (approval_id, approve) = input.validate()?;
    center.decide(&approval_id, approve).map_err(Into::into)
}

#[tauri::command]
pub fn list_pending_approvals(
    approvals: State<'_, Arc<ApprovalCenter>>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<ApprovalRequest>> {
    let input = match input {
        Some(serde_json::Value::Null) | None => PendingApprovalsInput {
            conversation_id: None,
        },
        Some(value) => parse_input(Some(value))?,
    };
    list_pending_approvals_in(approvals.inner().as_ref(), input)
}

#[tauri::command]
pub fn decide_approval(
    approvals: State<'_, Arc<ApprovalCenter>>,
    input: Option<serde_json::Value>,
) -> CommandResult<ApprovalRequest> {
    decide_approval_in(approvals.inner().as_ref(), parse_input(input)?)
}
