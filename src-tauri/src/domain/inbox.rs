use serde::{Deserialize, Serialize};
use std::str::FromStr;

use super::cursor::KeysetCursor;

/// 收件箱列表按 `occurred_at` 排序，游标编码与随手记、待办共用同一套。
pub type InboxMessageCursor = KeysetCursor;

/// 消息源类型；`manual` 只给开发用 ingest 与未来的手动转发使用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxSourceKind {
    Github,
    Email,
    Rss,
    Manual,
}

impl InboxSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Email => "email",
            Self::Rss => "rss",
            Self::Manual => "manual",
        }
    }
}

impl FromStr for InboxSourceKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "github" => Ok(Self::Github),
            "email" => Ok(Self::Email),
            "rss" => Ok(Self::Rss),
            "manual" => Ok(Self::Manual),
            _ => Err(format!("unknown inbox source kind: {value}")),
        }
    }
}

/// 消息源只暴露展示与同步状态，`config_json` 与游标留在仓储层，不进 IPC。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxSource {
    pub id: String,
    pub kind: InboxSourceKind,
    pub name: String,
    pub enabled: bool,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// 邮箱连接加密方式：`implicit` 是 993 直连 TLS，`starttls` 是 143 先明文再升级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailTls {
    #[default]
    Implicit,
    Starttls,
}

impl EmailTls {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Implicit => "implicit",
            Self::Starttls => "starttls",
        }
    }

    /// 用户没填端口时按加密方式给默认值，避免 993/143 配错。
    pub fn default_port(self) -> u16 {
        match self {
            Self::Implicit => 993,
            Self::Starttls => 143,
        }
    }
}

impl FromStr for EmailTls {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "implicit" => Ok(Self::Implicit),
            "starttls" => Ok(Self::Starttls),
            _ => Err(format!("unknown email tls mode: {value}")),
        }
    }
}

/// 设置页展示的账户状态：**不含密码**，凭据只在 Windows 凭据管理器里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAccountStatus {
    pub id: String,
    pub address: String,
    pub host: String,
    pub port: u16,
    pub tls: EmailTls,
    pub mailbox: String,
    pub enabled: bool,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
}

/// 「测试连接」的结果：只回读到的邮箱概况，不回任何凭据。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAccountProbe {
    /// `EXAMINE` 返回的 EXISTS，即当前邮件总数。
    pub mailbox_total: u32,
    pub uid_validity: u32,
}

/// 判断结果。`capture` 预留给后续的「提取为随手记」，MVP 只写入前两种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageOutcome {
    Dismissed,
    Task,
    Capture,
}

impl TriageOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dismissed => "dismissed",
            Self::Task => "task",
            Self::Capture => "capture",
        }
    }
}

impl FromStr for TriageOutcome {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "dismissed" => Ok(Self::Dismissed),
            "task" => Ok(Self::Task),
            "capture" => Ok(Self::Capture),
            _ => Err(format!("unknown triage outcome: {value}")),
        }
    }
}

/// 批量动作。单条与批量走同一条路径，撤销是这个动作的反向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxAction {
    /// 标为已读
    Read,
    /// 标为未读
    Unread,
    /// 忽略
    Dismiss,
    /// 转为待办
    Task,
}

impl InboxAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Unread => "unread",
            Self::Dismiss => "dismiss",
            Self::Task => "task",
        }
    }

    /// 撤销这个动作要执行的动作。忽略与转待办靠清字段回到待处理，没有对应的反向写法；
    /// 但忽略隐含已读，撤销时要把已读回写队列一起撤掉，所以映射到未读。
    /// 未读与已读互为反向，撤销时也要把已读回写队列跟着改回来。
    pub fn reversed(self) -> Option<Self> {
        match self {
            Self::Read => Some(Self::Unread),
            Self::Unread => Some(Self::Read),
            Self::Dismiss => Some(Self::Unread),
            Self::Task => None,
        }
    }
}

impl FromStr for InboxAction {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read" => Ok(Self::Read),
            "unread" => Ok(Self::Unread),
            "dismiss" => Ok(Self::Dismiss),
            "task" => Ok(Self::Task),
            _ => Err(format!("unknown inbox action: {value}")),
        }
    }
}

/// 规则能做的动作。转待办会生成实体，不适合在没人看的时候静默执行，
/// 所以规则只有「标为已读」与「忽略」两种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxRuleAction {
    Read,
    Dismiss,
}

impl InboxRuleAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Dismiss => "dismiss",
        }
    }

    /// 规则动作就是批量动作的一个子集，执行时复用同一条路径。
    pub fn to_action(self) -> InboxAction {
        match self {
            Self::Read => InboxAction::Read,
            Self::Dismiss => InboxAction::Dismiss,
        }
    }
}

impl FromStr for InboxRuleAction {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read" => Ok(Self::Read),
            "dismiss" => Ok(Self::Dismiss),
            _ => Err(format!("unknown inbox rule action: {value}")),
        }
    }
}

/// 一条收件箱消息：原文不可编辑，用户只能改已读与判断结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxMessage {
    pub id: String,
    pub source_id: String,
    pub external_id: String,
    /// mention / review_requested / assigned / ci_failed / release / mail
    pub category: String,
    pub title: String,
    pub summary: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    /// 触发人 / 发件人
    pub actor: Option<String>,
    pub occurred_at: String,
    /// 看过时间；不等于判断过。
    pub read_at: Option<String>,
    pub triaged_at: Option<String>,
    pub triage_outcome: Option<TriageOutcome>,
    /// 指向 `tasks.id` 或 `captures.id`，弱关联。
    pub triage_ref_id: Option<String>,
    /// `None` 是人处理的，`Some("rule")` 是规则自动处理的。
    /// 只用于在「全部」里标出「规则」，避免消息被静默隐藏。
    pub triage_by: Option<String>,
    pub related_kind: Option<String>,
    pub related_id: Option<String>,
}

impl InboxMessage {
    /// 待办备注取摘要与链接：长正文留在收件箱，需要时回到原消息查看。
    pub fn task_note(&self) -> Option<String> {
        let summary = self
            .summary
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let url = self
            .url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());

        match (summary, url) {
            (Some(summary), Some(url)) => Some(format!("{summary}\n\n{url}")),
            (Some(summary), None) => Some(summary.to_owned()),
            (None, Some(url)) => Some(url.to_owned()),
            (None, None) => None,
        }
    }
}

/// 收件箱的状态轴。四个 Tab 互斥且穷尽，结果直接成为 Tab，不再用减法凑数。
///
/// `Capture` 结果在 MVP 里不会写入，所以 `Pending` / `Task` / `Dismissed` 覆盖了
/// 现有全部数据；将来启用「提取为随手记」时需要补第五个 Tab。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxTab {
    /// `triaged_at IS NULL`
    #[default]
    Pending,
    /// `triage_outcome = 'task'`
    Task,
    /// `triage_outcome = 'dismissed'`
    Dismissed,
    /// 无条件
    All,
}

impl InboxTab {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Task => "task",
            Self::Dismissed => "dismissed",
            Self::All => "all",
        }
    }
}

impl FromStr for InboxTab {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "pending" => Ok(Self::Pending),
            "task" => Ok(Self::Task),
            "dismissed" => Ok(Self::Dismissed),
            "all" => Ok(Self::All),
            _ => Err(format!("unknown inbox tab: {value}")),
        }
    }
}

/// 列表与「选择全部 N 条」共用同一套条件，避免两处筛选漂移。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboxScope {
    pub tab: InboxTab,
    pub unread_only: bool,
    pub category: Option<String>,
    pub source_id: Option<String>,
}

/// 列表查询：状态轴、未读、类型、来源四个筛选与键集游标都下沉到 SQL。
#[derive(Debug, Clone)]
pub struct InboxPageQuery {
    pub scope: InboxScope,
    pub cursor: Option<InboxMessageCursor>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxPage {
    pub messages: Vec<InboxMessage>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
    /// 当前筛选下的总条数（不含游标）：只用来给「选择全部 N 条」报数。
    pub total: i64,
}

/// 一次查询给出五个数：导航角标只取 `pending`，四个 Tab 各取自己的一项。
///
/// 计数随来源与分类筛选，不随 Tab 与未读筛选 —— 这样同一来源下四个 Tab 的数字
/// 相加等于「全部」，切 Tab 不会出现对不上的数字。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxCounts {
    pub all: i64,
    pub pending: i64,
    pub task: i64,
    pub dismissed: i64,
    /// 与「只看未读」筛选同一口径：`read_at IS NULL`，不再要求未处理。
    pub unread: i64,
}

/// 一次动作的结果。撤销由前端把 `applied_ids` / `task_ids` 原样带回来，
/// 后端不需要 session，也不需要持久化的撤销表。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxActionResult {
    pub action: InboxAction,
    /// 真正被改动的消息：已经是目标状态的行不算，撤销时才不会把它们翻回去。
    pub applied_ids: Vec<String>,
    /// 转待办生成或关联的待办 id，撤销「已转待办」时用它解绑。
    pub task_ids: Vec<String>,
    /// 状态已经变了（或在确认期间被别的路径处理）而跳过的条数。
    pub skipped: i64,
    /// 「选择全部」的条数与确认时不一致时给出实际条数，此时一条都不改；
    /// `None` 表示数量对得上，动作已经执行。
    pub stale_count: Option<i64>,
}

impl InboxActionResult {
    pub fn new(action: InboxAction) -> Self {
        Self {
            action,
            applied_ids: Vec::new(),
            task_ids: Vec::new(),
            skipped: 0,
            stale_count: None,
        }
    }

    /// 数量对不上：不改任何一行，把实际条数交回前端重新确认。
    pub fn stale(action: InboxAction, count: i64) -> Self {
        Self {
            stale_count: Some(count),
            ..Self::new(action)
        }
    }
}

/// 规则条件（不含动作与开关）。新建表单、试跑与入库匹配共用同一套条件。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboxRuleFilter {
    pub source_id: Option<String>,
    pub category: Option<String>,
    /// 发件人 / 触发人包含这段文字。
    pub actor_contains: Option<String>,
    pub title_contains: Option<String>,
}

impl InboxRuleFilter {
    pub fn is_empty(&self) -> bool {
        self.source_id.is_none()
            && self.category.is_none()
            && self.actor_contains.is_none()
            && self.title_contains.is_none()
    }

    /// 条件之间是「且」。空条件不命中任何消息：写入口已经拦住空规则，
    /// 这里再兜一次，避免一条空规则吞掉整个收件箱。
    pub fn matches(&self, message: &InboxMessage) -> bool {
        if self.is_empty() {
            return false;
        }
        self.source_id
            .as_deref()
            .is_none_or(|value| value == message.source_id)
            && self
                .category
                .as_deref()
                .is_none_or(|value| value == message.category)
            && contains_text(message.actor.as_deref(), self.actor_contains.as_deref())
            && contains_text(Some(&message.title), self.title_contains.as_deref())
    }
}

/// 包含判断：规则里的文字按「不区分大小写」理解，与 SQLite `LIKE` 的默认行为一致。
fn contains_text(haystack: Option<&str>, needle: Option<&str>) -> bool {
    match needle {
        None => true,
        Some(needle) => {
            haystack.is_some_and(|value| value.to_lowercase().contains(&needle.to_lowercase()))
        }
    }
}

/// 一条规则：条件 + 动作 + 开关与命中统计。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRule {
    pub id: String,
    pub source_id: Option<String>,
    pub category: Option<String>,
    pub actor_contains: Option<String>,
    pub title_contains: Option<String>,
    pub action: InboxRuleAction,
    pub enabled: bool,
    pub hit_count: i64,
    pub last_hit_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl InboxRule {
    pub fn filter(&self) -> InboxRuleFilter {
        InboxRuleFilter {
            source_id: self.source_id.clone(),
            category: self.category.clone(),
            actor_contains: self.actor_contains.clone(),
            title_contains: self.title_contains.clone(),
        }
    }

    pub fn matches(&self, message: &InboxMessage) -> bool {
        self.filter().matches(message)
    }
}

/// 规则写入口：`id` 为 `None` 时新建，否则更新已有规则的条件与开关。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRuleForm {
    pub id: Option<String>,
    pub filter: InboxRuleFilter,
    pub action: InboxRuleAction,
    pub enabled: bool,
}

/// 试跑结果：`match_count` 是最近 14 天符合条件的条数（含已处理），
/// `pending_count` 是其中还没处理的、真正会被规则改动的条数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRulePreview {
    pub match_count: i64,
    pub pending_count: i64,
    pub sample_titles: Vec<String>,
}

/// 一次入库的结果。`created` 决定要不要跑规则：重新同步的老消息已经被人看过，
/// 再让规则改写会出现「撤销之后又被规则收回去」的循环。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestOutcome {
    pub message: InboxMessage,
    pub created: bool,
}

/// 入库入参：连接器与开发用 ingest 共用，去重键是 `(source_id, external_id)`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInboxMessage {
    pub source_id: String,
    pub external_id: String,
    pub external_updated_at: Option<String>,
    pub category: String,
    pub title: String,
    pub summary: Option<String>,
    pub body: Option<String>,
    pub url: Option<String>,
    pub actor: Option<String>,
    /// 为 `None` 时由 SQL 填当前时间。
    pub occurred_at: Option<String>,
    pub related_kind: Option<String>,
    pub related_id: Option<String>,
    pub payload_json: Option<String>,
}

/// 已读回写队列的状态。`pending` 会按退避时间自动重试，`blocked` 需要人工处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadBackStatus {
    Pending,
    Blocked,
}

impl ReadBackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Blocked => "blocked",
        }
    }
}

impl FromStr for ReadBackStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "pending" => Ok(Self::Pending),
            "blocked" => Ok(Self::Blocked),
            _ => Err(format!("unknown read back status: {value}")),
        }
    }
}

/// 回写队列的动作。同一条队列承载两种远端：GitHub 通知的已读、
/// 邮件服务器的 `\Seen`，两者的失败分类与执行方式都不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadBackAction {
    /// 把 GitHub 通知标为已读。
    GithubRead,
    /// 给邮件加上 `\Seen`。
    EmailSeen,
}

impl ReadBackAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GithubRead => "github_read",
            Self::EmailSeen => "email_seen",
        }
    }
}

impl FromStr for ReadBackAction {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "github_read" => Ok(Self::GithubRead),
            "email_seen" => Ok(Self::EmailSeen),
            _ => Err(format!("unknown read back action: {value}")),
        }
    }
}

/// 失败原因分类只影响重试策略，不参与展示；展示用 `last_error` 的原文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadBackErrorKind {
    /// 网络中断、超时或 5xx，属于可恢复的瞬时波动。
    Transient,
    /// 限流，下一次尝试按 `x-ratelimit-reset` 或 `retry-after` 安排。
    RateLimited,
    /// Token 无效或缺 `notifications` 权限，重试没有意义，等重新授权。
    Auth,
    /// 退避次数用尽，仍可能是瞬时问题，提供手动重试入口。
    Exhausted,
}

impl ReadBackErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::RateLimited => "rate_limited",
            Self::Auth => "auth",
            Self::Exhausted => "exhausted",
        }
    }
}

impl FromStr for ReadBackErrorKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "transient" => Ok(Self::Transient),
            "rate_limited" => Ok(Self::RateLimited),
            "auth" => Ok(Self::Auth),
            "exhausted" => Ok(Self::Exhausted),
            _ => Err(format!("unknown read back error kind: {value}")),
        }
    }
}

/// 队列中的一条已读回写：成功后即删除，失败才留行等下一轮。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxReadBack {
    pub id: String,
    pub message_id: String,
    pub source_id: String,
    pub external_id: String,
    pub action: ReadBackAction,
    /// 邮件专用：入库时从 `payload_json` 提出来的 UID 与 UIDVALIDITY。
    pub uid: Option<i64>,
    pub uid_validity: Option<i64>,
    pub status: ReadBackStatus,
    pub attempts: u32,
    pub next_attempt_at: String,
    pub last_error: Option<String>,
    pub last_error_kind: Option<ReadBackErrorKind>,
}

/// 设置页与收件箱共同展示的队列概览，一次查询给出计数与最近一次错误。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxReadBackStatus {
    pub pending: i64,
    pub blocked: i64,
    pub last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{InboxMessage, InboxRuleFilter};

    fn message(summary: Option<&str>, url: Option<&str>) -> InboxMessage {
        InboxMessage {
            id: "message".into(),
            source_id: "source".into(),
            external_id: "external".into(),
            category: "mention".into(),
            title: "标题".into(),
            summary: summary.map(ToOwned::to_owned),
            body: None,
            url: url.map(ToOwned::to_owned),
            actor: None,
            occurred_at: "2026-11-26T00:00:00.000Z".into(),
            read_at: None,
            triaged_at: None,
            triage_outcome: None,
            triage_ref_id: None,
            triage_by: None,
            related_kind: None,
            related_id: None,
        }
    }

    #[test]
    fn task_notes_keep_summary_and_url_but_skip_blank_fields() {
        assert_eq!(
            message(Some(" 摘要 "), Some("https://example.com"))
                .task_note()
                .as_deref(),
            Some("摘要\n\nhttps://example.com")
        );
        assert_eq!(
            message(Some("摘要"), None).task_note().as_deref(),
            Some("摘要")
        );
        assert_eq!(
            message(None, Some("https://example.com"))
                .task_note()
                .as_deref(),
            Some("https://example.com")
        );
        assert_eq!(message(Some("   "), None).task_note(), None);
        assert_eq!(message(None, None).task_note(), None);
    }

    #[test]
    fn rule_filters_are_anded_and_empty_rules_match_nothing() {
        let mut release = message(Some("摘要"), None);
        release.actor = Some("dependabot[bot]".into());
        release.category = "release".into();

        let mut filter = InboxRuleFilter::default();
        assert!(
            !filter.matches(&release),
            "an empty rule would swallow the whole inbox"
        );

        filter.title_contains = Some("标题".into());
        assert!(filter.matches(&release));

        filter.category = Some("release".into());
        assert!(filter.matches(&release));
        filter.category = Some("mention".into());
        assert!(!filter.matches(&release), "conditions are ANDed");

        filter.category = None;
        filter.actor_contains = Some("DEPENDABOT".into());
        assert!(filter.matches(&release), "text matching ignores case");

        filter.actor_contains = Some("renovate".into());
        assert!(!filter.matches(&release));

        // 没有触发人的消息不会命中「发件人包含」这条。
        let anonymous = message(Some("摘要"), None);
        let actor_filter = InboxRuleFilter {
            actor_contains: Some("github".into()),
            ..InboxRuleFilter::default()
        };
        assert!(!actor_filter.matches(&anonymous));
    }
}
