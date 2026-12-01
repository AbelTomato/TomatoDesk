//! JSONL 帧编解码：一行一个 JSON 对象。
//!
//! 写侧统一补 `\n` 并 flush；读侧容忍 `\r\n`（Windows 上的 harness 可能这么发），
//! 空行直接跳过——它们没有语义，不该被算成「解析失败」。

use serde::Serialize;

use super::error::{AcpError, AcpResult};
use super::protocol::{IncomingFrame, MAX_FRAME_BYTES};

/// 编码一帧，返回带换行符的完整行。
pub fn encode<T: Serialize>(value: &T) -> AcpResult<String> {
    let mut line = serde_json::to_string(value)
        .map_err(|error| AcpError::Protocol(format!("帧序列化失败：{error}")))?;
    if line.len() > MAX_FRAME_BYTES {
        return Err(AcpError::Protocol("帧超过 8MB 上限".into()));
    }
    line.push('\n');
    Ok(line)
}

/// 解码一行。调用方负责跳过空行。
pub fn decode(line: &str) -> AcpResult<IncomingFrame> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return Err(AcpError::Protocol("空帧".into()));
    }
    if trimmed.len() > MAX_FRAME_BYTES {
        return Err(AcpError::Protocol("帧超过 8MB 上限".into()));
    }
    serde_json::from_str(trimmed)
        .map_err(|error| AcpError::Protocol(format!("帧解析失败：{error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encode_appends_newline_and_stays_single_line() {
        let line = encode(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).expect("encodes");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
    }

    #[test]
    fn decode_round_trips_and_tolerates_crlf() {
        let line = encode(&json!({"jsonrpc":"2.0","id":7,"result":{"ok":true}})).expect("encodes");
        let frame = decode(&line).expect("decodes");
        assert_eq!(frame.numeric_id(), Some(7));

        let crlf = format!("{}\r\n", line.trim_end());
        assert!(decode(&crlf).is_ok());
    }

    #[test]
    fn decode_rejects_garbage() {
        // 混进 stdout 的日志：解析失败由调用方计数，连续 5 次才判协议错误。
        assert!(matches!(
            decode("starting agent..."),
            Err(AcpError::Protocol(_))
        ));
        assert!(matches!(decode("   \n"), Err(AcpError::Protocol(_))));
    }

    #[test]
    fn encode_rejects_oversize_frame() {
        let huge = "x".repeat(MAX_FRAME_BYTES + 1);
        assert!(matches!(encode(&huge), Err(AcpError::Protocol(_))));
    }
}
