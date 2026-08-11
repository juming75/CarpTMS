//! GB28181 语音广播/对讲（Phase 1.2）
//!
//! 实现 GB/T 28181 语音业务协议层：
//! - 单向语音广播（`s=Broadcast`，平台→设备 sendonly，G.711A）
//! - 双向语音对讲（`s=Talk`，sendrecv）
//! - 语音会话状态机 [`VoiceSession`]
//!
//! 语音流通过 SIP INVITE + SDP 建立，媒体为 RTP/AVP PCMA(G.711A) 8000Hz。

use serde::{Deserialize, Serialize};

/// 语音业务模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceMode {
    /// 单向广播（平台下发音频到设备扬声器）
    Broadcast,
    /// 双向对讲
    Talk,
}

impl VoiceMode {
    /// SDP 会话名（s= 行）
    pub fn sdp_session_name(self) -> &'static str {
        match self {
            VoiceMode::Broadcast => "Broadcast",
            VoiceMode::Talk => "Talk",
        }
    }

    /// SDP 媒体方向属性
    pub fn sdp_direction(self) -> &'static str {
        match self {
            VoiceMode::Broadcast => "sendonly",
            VoiceMode::Talk => "sendrecv",
        }
    }

    /// 从 SDP 会话名识别模式
    pub fn from_session_name(name: &str) -> Option<Self> {
        match name {
            "Broadcast" => Some(VoiceMode::Broadcast),
            "Talk" => Some(VoiceMode::Talk),
            _ => None,
        }
    }
}

/// 语音会话状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceSessionState {
    /// INVITE 已发出，等待设备应答
    Inviting,
    /// 通话建立
    Active,
    /// 已结束（BYE 之后）
    Stopped,
}

/// 语音会话
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSession {
    /// SIP Call-ID
    pub call_id: String,
    /// 目标设备 ID
    pub device_id: String,
    /// 业务模式
    pub mode: VoiceMode,
    /// 会话状态
    pub state: VoiceSessionState,
    /// SSRC（10 位十进制）
    pub ssrc: String,
}

impl VoiceSession {
    pub fn new(
        call_id: impl Into<String>,
        device_id: impl Into<String>,
        mode: VoiceMode,
        ssrc: impl Into<String>,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            device_id: device_id.into(),
            mode,
            state: VoiceSessionState::Inviting,
            ssrc: ssrc.into(),
        }
    }

    /// 设备 200 OK → 会话建立
    pub fn mark_active(&mut self) -> bool {
        if self.state == VoiceSessionState::Inviting {
            self.state = VoiceSessionState::Active;
            true
        } else {
            false
        }
    }

    /// BYE/失败 → 会话结束（幂等失败返回 false）
    pub fn mark_stopped(&mut self) -> bool {
        if self.state == VoiceSessionState::Stopped {
            return false;
        }
        self.state = VoiceSessionState::Stopped;
        true
    }
}

/// 构建语音广播/对讲 INVITE SDP
///
/// `media_ip`/`media_port` 为平台侧收发流地址；G.711A 固定 payload type 8。
pub fn build_voice_sdp(
    device_id: &str,
    media_ip: &str,
    media_port: u16,
    mode: VoiceMode,
    ssrc: &str,
) -> String {
    format!(
        "v=0\r\n\
         o={} 0 0 IN IP4 {}\r\n\
         s={}\r\n\
         c=IN IP4 {}\r\n\
         t=0 0\r\n\
         m=audio {} RTP/AVP 8\r\n\
         a=rtpmap:8 PCMA/8000\r\n\
         a={}\r\n\
         y={}\r\n",
        device_id,
        media_ip,
        mode.sdp_session_name(),
        media_ip,
        media_port,
        mode.sdp_direction(),
        ssrc
    )
}

/// 从 SDP 文本提取会话名（s= 行）
pub fn parse_sdp_session_name(sdp: &str) -> Option<String> {
    sdp.lines()
        .find_map(|line| line.strip_prefix("s="))
        .map(|s| s.trim().to_string())
}

/// 从 SDP 文本提取 SSRC（y= 行）
pub fn parse_sdp_ssrc(sdp: &str) -> Option<String> {
    sdp.lines()
        .find_map(|line| line.strip_prefix("y="))
        .map(|s| s.trim().to_string())
}

/// 从 SDP 文本识别语音模式（非语音会话返回 None）
pub fn parse_voice_mode(sdp: &str) -> Option<VoiceMode> {
    parse_sdp_session_name(sdp).and_then(|name| VoiceMode::from_session_name(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_broadcast_sdp() {
        let sdp = build_voice_sdp(
            "34020000002000000001",
            "192.168.1.10",
            20000,
            VoiceMode::Broadcast,
            "2000000001",
        );
        assert!(sdp.contains("s=Broadcast"));
        assert!(sdp.contains("a=sendonly"));
        assert!(sdp.contains("m=audio 20000 RTP/AVP 8"));
        assert!(sdp.contains("a=rtpmap:8 PCMA/8000"));
        assert!(sdp.contains("y=2000000001"));
    }

    #[test]
    fn test_build_talk_sdp() {
        let sdp = build_voice_sdp(
            "34020000002000000001",
            "192.168.1.10",
            20002,
            VoiceMode::Talk,
            "2000000002",
        );
        assert!(sdp.contains("s=Talk"));
        assert!(sdp.contains("a=sendrecv"));
    }

    #[test]
    fn test_parse_sdp_fields() {
        let sdp = build_voice_sdp(
            "34020000002000000001",
            "10.0.0.1",
            20004,
            VoiceMode::Talk,
            "2000000003",
        );
        assert_eq!(
            parse_sdp_session_name(&sdp).as_deref(),
            Some("Talk")
        );
        assert_eq!(parse_sdp_ssrc(&sdp).as_deref(), Some("2000000003"));
        assert_eq!(parse_voice_mode(&sdp), Some(VoiceMode::Talk));
    }

    #[test]
    fn test_parse_non_voice_sdp() {
        let sdp = "v=0\r\no=x 0 0 IN IP4 1.1.1.1\r\ns=Play\r\nt=0 0\r\n";
        assert_eq!(parse_voice_mode(sdp), None);
        assert_eq!(parse_sdp_ssrc(sdp), None);
    }

    #[test]
    fn test_voice_session_state_machine() {
        let mut session = VoiceSession::new(
            "call-voice-1",
            "34020000002000000001",
            VoiceMode::Broadcast,
            "2000000001",
        );
        assert_eq!(session.state, VoiceSessionState::Inviting);

        assert!(session.mark_active());
        assert_eq!(session.state, VoiceSessionState::Active);
        // 重复激活无效
        assert!(!session.mark_active());

        assert!(session.mark_stopped());
        assert_eq!(session.state, VoiceSessionState::Stopped);
        // 幂等失败
        assert!(!session.mark_stopped());
    }
}
