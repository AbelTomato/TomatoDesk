use serde::Serialize;

use crate::{
    application::agent::AgentError,
    infrastructure::{db::DbError, email::EmailError},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandErrorCode {
    Validation,
    NotFound,
    Conflict,
    Internal,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: CommandErrorCode,
    pub message: String,
}

pub type CommandResult<T> = Result<T, CommandError>;

impl CommandError {
    pub(super) fn validation(message: impl Into<String>) -> Self {
        Self {
            code: CommandErrorCode::Validation,
            message: message.into(),
        }
    }

    pub(super) fn not_found(entity: &str) -> Self {
        Self {
            code: CommandErrorCode::NotFound,
            message: format!("{entity} not found"),
        }
    }

    pub(super) fn internal(message: impl Into<String>) -> Self {
        Self {
            code: CommandErrorCode::Internal,
            message: message.into(),
        }
    }
}

impl From<DbError> for CommandError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::InvalidData(message) => Self::validation(message),
            DbError::NotFound(entity) => Self::not_found(entity),
            DbError::Sqlite(rusqlite::Error::SqliteFailure(error, _))
                if error.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY =>
            {
                Self::not_found("referenced record")
            }
            DbError::Sqlite(rusqlite::Error::SqliteFailure(error, _))
                if error.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Self {
                    code: CommandErrorCode::Conflict,
                    message: "the requested data conflicts with an existing record".into(),
                }
            }
            DbError::Sqlite(_) | DbError::Io(_) | DbError::LockPoisoned => Self {
                code: CommandErrorCode::Internal,
                message: "database operation failed".into(),
            },
        }
    }
}

/// 邮件错误按「用户能自己修」分类：连不上、登录失败、文件夹不存在都是入参或账户状态问题；
/// 协议异常才归内部错误。文案直接复用 `EmailError` 的中文说明。
impl From<EmailError> for CommandError {
    fn from(error: EmailError) -> Self {
        let message = error.to_string();
        match error {
            EmailError::Unreachable(_) | EmailError::Auth(_) | EmailError::Mailbox(_) => {
                Self::validation(message)
            }
            EmailError::Protocol(_) | EmailError::Rejected(_) => Self::internal(message),
        }
    }
}

/// Agent 错误：入参问题给 `validation`，找不到给 `not_found`，
/// 进程与协议问题给 `internal`（文案已经是人话，直接透出）。
impl From<AgentError> for CommandError {
    fn from(error: AgentError) -> Self {
        match error {
            AgentError::Database(error) => error.into(),
            AgentError::NotFound(entity) => Self::not_found(entity),
            AgentError::Invalid(message) => Self::validation(message),
            AgentError::Acp(error) => Self::internal(error.to_string()),
            // 驱动层的三类失败（网关没起、缺模型、harness 还没接）都是用户能看懂
            // 且能自己处理的情况，按入参问题透出原话，不包成「内部错误」。
            AgentError::Driver(error) => Self::validation(error.to_string()),
            // 会话没建起来（缺配置、鉴权失败、数据面起不来）：文案已经是人话，
            // 用户照着改环境就能解决，不该显示成「内部错误」。
            AgentError::Launch { message, .. } => Self::validation(message),
            // 总开关关着不是故障：按入参问题透出「去设置页打开」的原话，
            // 让界面显示成一句可操作的提示，而不是红色内部错误。
            AgentError::Disabled => Self::validation(error.to_string()),
        }
    }
}
