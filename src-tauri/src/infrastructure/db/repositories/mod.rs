mod agent_conversation;
mod agent_message;
mod agent_provider;
mod approval;
mod capture;
mod digest;
mod github_release;
mod github_repo;
mod github_thread;
mod inbox_message;
mod inbox_read_back;
mod inbox_rule;
mod inbox_source;
mod settings;
mod sync_run;
mod tag;
mod task;

pub use agent_conversation::AgentConversationRepository;
pub use agent_message::AgentMessageRepository;
pub use agent_provider::AgentProviderRepository;
pub use approval::ApprovalRepository;
pub use capture::CaptureRepository;
pub use digest::DigestRepository;
pub use github_release::GithubReleaseRepository;
pub use github_repo::GithubRepoRepository;
pub use github_thread::GithubThreadRepository;
pub use inbox_message::InboxMessageRepository;
pub use inbox_read_back::InboxReadBackRepository;
pub use inbox_rule::InboxRuleRepository;
pub use inbox_source::{EmailSourceRow, GITHUB_SOURCE_ID, InboxSourceRepository, MANUAL_SOURCE_ID};
pub use settings::SettingRepository;
pub use sync_run::SyncRunRepository;
pub use tag::TagRepository;
pub use task::TaskRepository;

use std::str::FromStr;

use crate::infrastructure::db::{DbError, DbResult};

fn parse_value<T>(value: String, field: &str) -> DbResult<T>
where
    T: FromStr<Err = String>,
{
    value
        .parse()
        .map_err(|error| DbError::InvalidData(format!("{field}: {error}")))
}
