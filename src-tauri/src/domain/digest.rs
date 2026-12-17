use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 朝闻夕拾：每日简报、原始条目与信源配置。
///
/// 领域层只描述形状与约束，不关心抓取与模型；适配器与调度在 application 层。

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestDomain {
    Politics,
    Tech,
}

impl DigestDomain {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Politics => "politics",
            Self::Tech => "tech",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Politics => "时政",
            Self::Tech => "技术",
        }
    }
}

impl FromStr for DigestDomain {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "politics" => Ok(Self::Politics),
            "tech" => Ok(Self::Tech),
            _ => Err(format!("unknown digest domain: {value}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestLayer {
    Core,
    Opinion,
    Primary,
    Supplement,
}

impl DigestLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Opinion => "opinion",
            Self::Primary => "primary",
            Self::Supplement => "supplement",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Core => "权威",
            Self::Opinion => "舆情",
            Self::Primary => "一手",
            Self::Supplement => "补充",
        }
    }
}

impl FromStr for DigestLayer {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "core" => Ok(Self::Core),
            "opinion" => Ok(Self::Opinion),
            "primary" => Ok(Self::Primary),
            "supplement" => Ok(Self::Supplement),
            _ => Err(format!("unknown digest layer: {value}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigestStatus {
    Running,
    Success,
    Failed,
}

impl DigestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for DigestStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "running" => Ok(Self::Running),
            "success" => Ok(Self::Success),
            "failed" => Ok(Self::Failed),
            _ => Err(format!("unknown digest status: {value}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRunStatus {
    Ok,
    Failed,
}

impl SourceRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for SourceRunStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ok" => Ok(Self::Ok),
            "failed" => Ok(Self::Failed),
            _ => Err(format!("unknown source run status: {value}")),
        }
    }
}

/// 朝闻夕拾设置。`model` 为空表示回退到网关返回的第一个模型。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestSettings {
    pub enabled: bool,
    pub schedule_time: String,
    pub preferences: String,
    pub model: Option<String>,
}

impl Default for DigestSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            schedule_time: "08:00".into(),
            preferences: String::new(),
            model: None,
        }
    }
}

/// 一个信源的配置。`adapter` 决定用哪种解析器，`url` 是入口地址。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestSource {
    pub id: String,
    pub name: String,
    pub domain: DigestDomain,
    pub layer: DigestLayer,
    pub adapter: String,
    pub url: String,
    pub enabled: bool,
    pub max_items: i64,
    pub weight: i64,
    #[serde(default)]
    pub options: Value,
    pub builtin: bool,
}

impl DigestSource {
    pub fn max_items(&self) -> usize {
        self.max_items.clamp(1, 50) as usize
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Digest {
    pub date: String,
    pub status: DigestStatus,
    pub content_md: Option<String>,
    pub model: Option<String>,
    pub error: Option<String>,
    pub attempt: i64,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// 历史列表用的投影，不带正文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestSummary {
    pub date: String,
    pub status: DigestStatus,
    pub error: Option<String>,
    pub attempt: i64,
    pub started_at: String,
    pub finished_at: Option<String>,
}

impl From<Digest> for DigestSummary {
    fn from(value: Digest) -> Self {
        Self {
            date: value.date,
            status: value.status,
            error: value.error,
            attempt: value.attempt,
            started_at: value.started_at,
            finished_at: value.finished_at,
        }
    }
}

/// 写入 `digest_items` 的原始条目（尚未入库的版本）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestItemInput {
    pub source_id: String,
    pub domain: DigestDomain,
    pub layer: DigestLayer,
    pub title: String,
    pub url: String,
    pub summary: Option<String>,
    pub published_at: Option<String>,
    pub heat: Option<String>,
    pub cluster_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestItem {
    pub id: i64,
    pub digest_date: String,
    #[serde(flatten)]
    pub item: DigestItemInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DigestSourceRun {
    pub source_id: String,
    pub status: SourceRunStatus,
    pub item_count: i64,
    pub duration_ms: i64,
    pub error: Option<String>,
}
