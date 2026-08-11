//! / StreamId 类型 — 统一视频流标识符
//!
//! 格式: `{terminal_no}_ch{channel_id}`
//! 例如: `13800138000_ch1`
//!
//! 消除 22+ 处 `format!("{}_ch{}", ...)` 和 `split("_ch")` 的分散实现，
//! 提供类型安全的构造与解构。

use std::fmt;

/// 视频流标识符 newtype
///
/// 内部使用 `String` 存储，同时提供：
/// - `new(terminal_no, channel_id)` 构造函数
/// - `terminal_no()` / `channel_id()` 解构方法
/// - `Display` / `AsRef<str>` / `From<String>` 与现有代码兼容
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamId(String);

impl StreamId {
    /// 从终端号和通道号构造流标识符
    ///
    /// ```
    /// let sid = StreamId::new("13800138000", 1);
    /// assert_eq!(sid.as_str(), "13800138000_ch1");
    /// assert_eq!(sid.terminal_no(), "13800138000");
    /// assert_eq!(sid.channel_id(), 1);
    /// ```
    pub fn new(terminal_no: &str, channel_id: u8) -> Self {
        StreamId(format!("{}_ch{}", terminal_no, channel_id))
    }

    /// 获取内部字符串引用（向后兼容所有 `&str` 调用点）
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 提取终端号部分
    ///
    /// 对于 `13800138000_ch1` 返回 `13800138000`
    pub fn terminal_no(&self) -> &str {
        if let Some(pos) = self.0.rfind("_ch") {
            &self.0[..pos]
        } else {
            &self.0
        }
    }

    /// 提取通道号
    ///
    /// 对于 `13800138000_ch1` 返回 `1`，解析失败默认返回 `1`
    pub fn channel_id(&self) -> u8 {
        if let Some(pos) = self.0.rfind("_ch") {
            self.0[pos + 3..].parse().unwrap_or(1)
        } else {
            1
        }
    }

    /// 消费 StreamId 取出内部 String
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for StreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl AsRef<str> for StreamId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for StreamId {
    fn from(s: String) -> Self {
        StreamId(s)
    }
}

impl From<&str> for StreamId {
    fn from(s: &str) -> Self {
        StreamId(s.to_string())
    }
}

impl From<(&str, u8)> for StreamId {
    fn from((terminal_no, channel_id): (&str, u8)) -> Self {
        StreamId::new(terminal_no, channel_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stream_id_new() {
        let sid = StreamId::new("13800138000", 3);
        assert_eq!(sid.as_str(), "13800138000_ch3");
        assert_eq!(sid.terminal_no(), "13800138000");
        assert_eq!(sid.channel_id(), 3);
    }

    #[test]
    fn test_stream_id_from_string() {
        let sid = StreamId::from("device001_ch255".to_string());
        assert_eq!(sid.terminal_no(), "device001");
        assert_eq!(sid.channel_id(), 255);
    }

    #[test]
    fn test_stream_id_display() {
        let sid = StreamId::new("abc", 1);
        assert_eq!(format!("{}", sid), "abc_ch1");
    }

    #[test]
    fn test_stream_id_no_underscore() {
        let sid = StreamId::from("plainstring");
        assert_eq!(sid.terminal_no(), "plainstring");
        assert_eq!(sid.channel_id(), 1);
    }

    #[test]
    fn test_stream_id_playback_format() {
        let sid = StreamId::from("13800138000_ch2_playback");
        // rfind("_ch") 会找到第二个 "_ch"，terminal_no 为 "13800138000" ✓
        assert_eq!(sid.terminal_no(), "13800138000");
    }
}
