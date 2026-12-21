mod approval;
mod capture;
mod cursor;
mod digest;
mod github;
mod inbox;
mod sync_run;
mod tag;
mod task;

pub mod agent;

pub use approval::{
    ApprovalRequest, ApprovalSource, ApprovalStatus, NewApprovalRequest, SideEffect,
};
pub use capture::{
    Capture, CaptureBody, CaptureCounts, CaptureCursor, CaptureKind, CapturePage, CapturePageQuery,
    CaptureSort, CaptureSummary, EnrichState, LabelSource, NewCapture, SUMMARY_MAX_CHARS, excerpt,
};
pub use cursor::KeysetCursor;
pub use digest::{
    Digest, DigestDomain, DigestItem, DigestItemInput, DigestLayer, DigestSettings, DigestSource,
    DigestSourceRun, DigestStatus, DigestSummary, SourceRunStatus,
};
pub use github::{
    GithubRelease, GithubRepo, GithubThread, GithubThreadComment, README_SUMMARY_MAX_CHARS,
    README_TEXT_MAX_CHARS, RepoDetail, RepoSummary, RepoThreadCounts, SyncWrites, ThreadDetail,
    ThreadKind, ThreadPage, ThreadQuery, ThreadRelationship, ThreadState, ThreadSummary,
    readme_summary,
};
pub use inbox::{
    EmailAccountProbe, EmailAccountStatus, EmailTls, InboxAction, InboxActionResult, InboxCounts,
    InboxMessage, InboxMessageCursor, InboxPage, InboxPageQuery, InboxReadBack,
    InboxReadBackStatus, InboxRule, InboxRuleAction, InboxRuleFilter, InboxRuleForm,
    InboxRulePreview, InboxScope, InboxSource, InboxSourceKind, InboxTab, IngestOutcome,
    NewInboxMessage, ReadBackAction, ReadBackErrorKind, ReadBackStatus, TriageOutcome,
};
pub use sync_run::{NewSyncRun, SyncRun, SyncRunStatus};
pub use tag::{Tag, TagRef, TagWithCount};
pub use task::{NewTask, Task, TaskCounts, TaskCursor, TaskPage, TaskPageQuery, TaskStatus};
