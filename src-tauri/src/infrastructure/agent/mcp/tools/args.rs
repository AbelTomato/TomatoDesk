//! 工具入参的统一解析：长度上限、枚举、必填 id。
//!
//! 约定与 M2 一致：多余字段忽略；超限的 `limit` 夹到区间里而不是报错；
//! 只有「缺少必填项」与「枚举写错」才回可读错误。

use serde_json::Value;

pub(super) const DEFAULT_LIMIT: u32 = 10;
pub(super) const MAX_LIMIT: u32 = 50;
pub(super) const REPO_DEFAULT_LIMIT: u32 = 20;
pub(super) const MAX_HOURS: u32 = 168;
pub(super) const DEFAULT_HOURS: u32 = 24;

pub(super) fn limit(arguments: &Value, default: u32) -> u32 {
    arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .unwrap_or(default)
        .clamp(1, MAX_LIMIT)
}

pub(super) fn bool_arg(arguments: &Value, key: &str, default: bool) -> bool {
    arguments
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

pub(super) fn hours(arguments: &Value) -> u32 {
    arguments
        .get("hours")
        .and_then(Value::as_u64)
        .map(|value| value as u32)
        .unwrap_or(DEFAULT_HOURS)
        .clamp(1, MAX_HOURS)
}

pub(super) fn required_id(arguments: &Value) -> Result<String, String> {
    arguments
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| "缺少参数 id".to_owned())
}

pub(super) fn required_query(arguments: &Value) -> Result<String, String> {
    arguments
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| "缺少参数 query".to_owned())
}

/// 可选枚举：缺省与空串当没传，非法值回「必须是 … 之一」。
pub(super) fn enum_arg<T>(arguments: &Value, key: &str, allowed: &str) -> Result<Option<T>, String>
where
    T: std::str::FromStr<Err = String>,
{
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let raw = raw.trim();
            if raw.is_empty() {
                return Ok(None);
            }
            raw.parse::<T>()
                .map(Some)
                .map_err(|_| format!("{key} 必须是 {allowed} 之一"))
        }
        Some(_) => Err(format!("{key} 必须是字符串")),
    }
}
