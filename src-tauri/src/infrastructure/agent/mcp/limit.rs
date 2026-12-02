//! 工具结果的体积上限。
//!
//! 规范 §6.3 定了两条：单次响应 ≤ 8 KB、正文类字段单次 ≤ 4 KB。两条都要在这里兜住，
//! 因为工具结果会直接进模型上下文——一次返回 200 条随记，上下文就没了。
//!
//! 截断必须**仍然返回合法 JSON**：harness 会把结果原样交给模型，半个 JSON 比不给还糟。

use serde_json::{Value, json};

/// 单次工具结果的字节上限。
pub const MAX_RESULT_BYTES: usize = 8 * 1024;
/// 单个字符串字段的字节上限（正文类）。
pub const MAX_FIELD_BYTES: usize = 4 * 1024;

const TRUNCATED_NOTE: &str = "结果超过 8KB 已截断。请缩小范围：加更具体的关键词，或把 limit 调小。";

/// 详情类结果没有「条目」可丢，只能压缩正文。
const DETAIL_TRUNCATED_NOTE: &str = "正文过长已截断。需要完整内容请直接在应用里打开这一条。";

/// 按字节截断，且不切坏 UTF-8：从 `limit` 往前找一个字符边界。
pub fn truncate_bytes(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut truncated = text[..end].to_owned();
    truncated.push('…');
    truncated
}

/// 递归把所有字符串压到 `MAX_FIELD_BYTES` 以内。
fn shrink_strings(value: &mut Value, limit: usize) {
    match value {
        Value::String(text) if text.len() > limit => {
            *text = truncate_bytes(text, limit);
        }
        Value::Array(items) => {
            for item in items {
                shrink_strings(item, limit);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                shrink_strings(item, limit);
            }
        }
        _ => {}
    }
}

/// 把载荷压进上限并序列化。
///
/// 顺序是「先压字段、再丢尾部条目、最后兜底只回提示」：字段级截断保留条目数量，
/// 丢条目保留字段完整，两种都比截半截 JSON 好。
pub fn cap(payload: &mut Value, items_key: &str) -> String {
    shrink_strings(payload, MAX_FIELD_BYTES);

    let text = payload.to_string();
    if text.len() <= MAX_RESULT_BYTES {
        return text;
    }

    if let Some(object) = payload.as_object_mut() {
        object.insert("truncated".into(), Value::Bool(true));
        object.insert("note".into(), Value::String(TRUNCATED_NOTE.into()));
    }

    let items = payload
        .get(items_key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // 从尾部一条条丢，直到放得下。`clone` 是因为要边改边序列化，借用检查器不允许
    // 同时持有数组的可变引用和整个载荷的不可变引用。
    for keep in (1..items.len()).rev() {
        let mut candidate = payload.clone();
        candidate[items_key] = Value::Array(items[..keep].to_vec());
        let text = candidate.to_string();
        if text.len() <= MAX_RESULT_BYTES {
            return text;
        }
    }

    if items.len() <= 1 {
        // 没有可丢的条目（或本来就没有数组）：已经带上了提示，原样返回。
        let text = payload.to_string();
        if text.len() <= MAX_RESULT_BYTES {
            return text;
        }
    }
    // 一条都放不下：不硬塞，明确告诉模型「这条太大，换个问法」。
    json!({"truncated": true, "note": TRUNCATED_NOTE}).to_string()
}

/// 详情类结果（`get_capture` / `get_inbox_message`）的封顶。
///
/// 详情没有条目数组，`cap` 在这种情况下只能把整条结果换成一句提示——模型拿不到
/// id、标题，也接不上后续调用。这里改成：先按「其他字段 + 空正文」算出正文预算，
/// 把正文压进去；连一个字都放不下时才省掉正文，保住标题与元信息。
pub fn cap_detail(payload: &mut Value, body_key: &str) -> String {
    shrink_strings(payload, MAX_FIELD_BYTES);

    let text = payload.to_string();
    if text.len() <= MAX_RESULT_BYTES {
        return text;
    }

    let Some(body) = payload
        .get(body_key)
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        // 没有正文（例如邮件正文已按数据域关掉）：没有可压缩的字段。
        return payload_or_note(payload);
    };

    // 其余字段先算进基线，剩下的才是正文预算；留 256 字节给 `bodyTruncated` 与 `bodyNote`。
    payload[body_key] = Value::String(String::new());
    let baseline = payload.to_string().len();
    let mut budget = MAX_RESULT_BYTES.saturating_sub(baseline + 256);

    loop {
        payload[body_key] = Value::String(truncate_bytes(&body, budget));
        // 别用 `note`：详情里的 `note` 是随记备注这类业务字段，不能被说明文案覆盖。
        payload["truncated"] = Value::Bool(true);
        payload["bodyTruncated"] = Value::Bool(true);
        payload["bodyNote"] = Value::String(DETAIL_TRUNCATED_NOTE.into());
        let text = payload.to_string();
        if text.len() <= MAX_RESULT_BYTES {
            return text;
        }
        if budget == 0 {
            break;
        }
        // JSON 转义会让实际体积比预算大（换行、引号），按比例退让比精确计算稳。
        budget = budget * 4 / 5;
    }

    // 正文一个字节都塞不下：省掉正文，至少让模型拿到 id、标题与时间。
    if let Some(object) = payload.as_object_mut() {
        object.remove(body_key);
    }
    payload_or_note(payload)
}

/// 返回载荷本身；仍超限时只回提示。两种情况都是合法 JSON。
fn payload_or_note(payload: &Value) -> String {
    let text = payload.to_string();
    if text.len() <= MAX_RESULT_BYTES {
        return text;
    }
    json!({"truncated": true, "note": TRUNCATED_NOTE}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_untouched() {
        assert_eq!(truncate_bytes("短文本", MAX_FIELD_BYTES), "短文本");
    }

    #[test]
    fn truncation_keeps_char_boundaries() {
        // 每个汉字 3 字节：limit=4 会落在字符中间，必须回退到 3。
        let text = "汉字测试";
        let cut = truncate_bytes(text, 4);
        assert_eq!(cut, "汉…");
        assert!(cut.len() <= 4 + '…'.len_utf8());
    }

    #[test]
    fn long_fields_are_trimmed_before_dropping_items() {
        let long = "x".repeat(MAX_FIELD_BYTES * 2);
        let mut payload = json!({
            "items": [{"title": long.clone()}, {"title": "short"}],
        });
        let text = cap(&mut payload, "items");
        let parsed: Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        let items = parsed["items"].as_array().expect("items");
        // 字段被压到 4KB 以内之后总量已经够了，两条都该留着。
        assert_eq!(items.len(), 2);
        assert!(items[0]["title"].as_str().expect("title").len() <= MAX_FIELD_BYTES + 3);
    }

    #[test]
    fn tail_items_are_dropped_when_still_too_large() {
        let item = "y".repeat(MAX_FIELD_BYTES - 10);
        let mut items = Vec::new();
        for index in 0..20 {
            items.push(json!({"id": index, "summary": item}));
        }
        let mut payload = json!({"items": items});
        let text = cap(&mut payload, "items");
        assert!(text.len() <= MAX_RESULT_BYTES, "实际 {} 字节", text.len());
        let parsed: Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        assert_eq!(parsed["truncated"], Value::Bool(true));
        assert!(parsed["items"].as_array().expect("items").len() < 20);
        assert!(parsed["note"].as_str().expect("note").contains("缩小范围"));
    }

    #[test]
    fn oversized_single_item_degrades_to_a_note() {
        // 一条就超过 8KB：字段压缩到 4KB 后仍放不下两条，最后只剩提示。
        let huge = "z".repeat(MAX_RESULT_BYTES);
        let mut payload = json!({"items": [{"a": huge.clone()}, {"b": huge}]});
        let text = cap(&mut payload, "items");
        assert!(text.len() <= MAX_RESULT_BYTES);
        let parsed: Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        assert_eq!(parsed["truncated"], Value::Bool(true));
    }

    #[test]
    fn payload_without_items_still_serialises() {
        let mut payload = json!({"counts": {"captures": 3}});
        let text = cap(&mut payload, "items");
        assert!(text.contains("captures"));
    }

    #[test]
    fn detail_keeps_metadata_when_the_body_is_huge() {
        // 单个字段先被压到 4KB；正文与备注各 4KB 时总量才会超过 8KB。
        let mut payload = json!({
            "id": "capture-1",
            "title": "一篇很长的笔记",
            "note": "注".repeat(MAX_FIELD_BYTES * 2),
            "body": "正".repeat(MAX_FIELD_BYTES * 2),
        });
        let text = cap_detail(&mut payload, "body");
        assert!(text.len() <= MAX_RESULT_BYTES, "实际 {} 字节", text.len());
        let parsed: Value = serde_json::from_str(&text).expect("合法 JSON");
        // 详情不能被整条替换成提示：id 与标题必须留着，否则模型接不上后续调用。
        assert_eq!(parsed["id"], "capture-1");
        assert_eq!(parsed["title"], "一篇很长的笔记");
        assert_eq!(parsed["bodyTruncated"], Value::Bool(true));
        assert!(parsed.get("body").is_some());
        // 业务字段 `note` 是随记备注，不能被截断说明覆盖。
        assert!(parsed["note"].as_str().expect("note").starts_with("注"));
        assert!(
            parsed["bodyNote"]
                .as_str()
                .expect("bodyNote")
                .contains("正文过长")
        );
    }

    #[test]
    fn detail_without_body_falls_back_to_metadata() {
        // 邮件正文被数据域关掉时没有 `body` 键：仍然必须是合法 JSON。
        let mut payload = json!({
            "id": "message-1",
            "title": "标题",
            "bodyOmitted": true,
        });
        let text = cap_detail(&mut payload, "body");
        let parsed: Value = serde_json::from_str(&text).expect("合法 JSON");
        assert_eq!(parsed["id"], "message-1");
        assert_eq!(parsed["bodyOmitted"], Value::Bool(true));
    }
}
