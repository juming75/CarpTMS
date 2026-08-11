//! GB28181 历史录像回放（Phase 1.2）
//!
//! 实现 GB/T 28181 历史媒体流点播协议层：
//! - 回放 INVITE SDP 构建（`s=Playback` + `t={start} {end}` + SSRC 指定）
//! - 回放控制 MANSCDP（Play 开始/恢复、Pause 暂停、Teardown 停止、Scale 倍速、Seek 定位）
//! - 回放会话状态机 [`PlaybackSession`]（供上层与 HLS 历史存储打通时驱动）
//!
//! 回放控制通过 SIP INFO 方法下发（MANSCDP `<Control>` 消息体）。

use serde::{Deserialize, Serialize};

/// 回放会话状态
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackState {
    /// INVITE 已发出，等待设备 200 OK
    Inviting,
    /// 播放中
    Playing,
    /// 已暂停
    Paused,
    /// 已停止（BYE/Teardown 之后）
    Stopped,
}

/// 回放控制命令
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackControl {
    /// 开始播放 / 暂停后恢复
    Play,
    /// 暂停
    Pause,
    /// 停止（结束会话）
    Teardown,
    /// 倍速播放（scale 取值 1/2/4/8/16；负值语义由平台侧约定，此处仅传输）
    FastForward { scale: i32 },
    /// 定位到指定时间点（相对录像起点秒数）
    Seek { position_secs: u32 },
}

/// 回放会话
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSession {
    /// SIP Call-ID
    pub call_id: String,
    /// 设备 ID（20 位）
    pub device_id: String,
    /// 通道 ID（20 位）
    pub channel_id: String,
    /// 会话状态
    pub state: PlaybackState,
    /// 当前倍速
    pub scale: i32,
    /// 录像时间范围（Unix 秒）
    pub start_time: u64,
    pub end_time: u64,
    /// SSRC（10 位十进制，GB28181 y= 行约定：历史回放首位为 1）
    pub ssrc: String,
}

impl PlaybackSession {
    /// 创建回放会话（初始状态 Inviting，倍速 1）
    pub fn new(
        call_id: impl Into<String>,
        device_id: impl Into<String>,
        channel_id: impl Into<String>,
        start_time: u64,
        end_time: u64,
        ssrc: impl Into<String>,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            device_id: device_id.into(),
            channel_id: channel_id.into(),
            state: PlaybackState::Inviting,
            scale: 1,
            start_time,
            end_time,
            ssrc: ssrc.into(),
        }
    }

    /// 应用控制命令，推进状态机（返回是否发生合法迁移）
    pub fn apply_control(&mut self, control: PlaybackControl) -> bool {
        match control {
            PlaybackControl::Play => match self.state {
                PlaybackState::Inviting | PlaybackState::Paused => {
                    self.state = PlaybackState::Playing;
                    self.scale = 1;
                    true
                },
                PlaybackState::Playing => true, // 幂等
                PlaybackState::Stopped => false,
            },
            PlaybackControl::Pause => match self.state {
                PlaybackState::Playing => {
                    self.state = PlaybackState::Paused;
                    true
                },
                PlaybackState::Paused => true, // 幂等
                _ => false,
            },
            PlaybackControl::Teardown => {
                if self.state == PlaybackState::Stopped {
                    return false;
                }
                self.state = PlaybackState::Stopped;
                true
            },
            PlaybackControl::FastForward { scale } => {
                if self.state != PlaybackState::Playing || !matches!(scale, 1 | 2 | 4 | 8 | 16) {
                    return false;
                }
                self.scale = scale;
                true
            },
            PlaybackControl::Seek { position_secs } => {
                // 定位仅允许在播放/暂停态，且不得超出录像范围
                matches!(self.state, PlaybackState::Playing | PlaybackState::Paused)
                    && (position_secs as u64) <= self.end_time.saturating_sub(self.start_time)
            },
        }
    }
}

/// 构建历史回放 INVITE SDP
///
/// `media_ip`/`media_port` 为平台侧收流地址；`ssrc` 为 10 位十进制（y= 行）。
pub fn build_playback_sdp(
    device_id: &str,
    channel_id: &str,
    media_ip: &str,
    media_port: u16,
    start_time: u64,
    end_time: u64,
    ssrc: &str,
) -> String {
    format!(
        "v=0\r\n\
         o={} 0 0 IN IP4 {}\r\n\
         s=Playback\r\n\
         u={}:{}\r\n\
         t={} {}\r\n\
         m=video {} RTP/AVP 96\r\n\
         c=IN IP4 {}\r\n\
         a=rtpmap:96 PS/90000\r\n\
         a=recvonly\r\n\
         y={}\r\n",
        device_id, media_ip, channel_id, device_id, start_time, end_time, media_port, media_ip,
        ssrc
    )
}

/// 构建回放控制 MANSCDP（经 SIP INFO 下发）
pub fn build_playback_control(device_id: &str, sn: u32, control: PlaybackControl) -> String {
    let (cmd_type, extra) = match control {
        PlaybackControl::Play => ("Play", String::new()),
        PlaybackControl::Pause => ("Pause", String::new()),
        PlaybackControl::Teardown => ("Teardown", String::new()),
        PlaybackControl::FastForward { scale } => {
            ("Play", format!("<Scale>{}</Scale>\r\n", scale))
        },
        PlaybackControl::Seek { position_secs } => {
            ("Play", format!("<SeekTime>{}</SeekTime>\r\n", position_secs))
        },
    };

    format!(
        "<?xml version=\"1.0\" encoding=\"GB2312\"?>\r\n\
         <Control>\r\n\
         <CmdType>{}</CmdType>\r\n\
         <SN>{}</SN>\r\n\
         <DeviceID>{}</DeviceID>\r\n\
         {}\
         </Control>\r\n",
        cmd_type, sn, device_id, extra
    )
}

/// 解析后的回放控制消息
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackControlInfo {
    pub sn: u32,
    pub device_id: String,
    pub control: PlaybackControl,
}

/// 提取标签文本值（轻量 XML 解析）
fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// 解析回放控制 MANSCDP
pub fn parse_playback_control(xml: &str) -> Option<PlaybackControlInfo> {
    let cmd_type = extract_tag(xml, "CmdType")?;
    let sn: u32 = extract_tag(xml, "SN")?.parse().ok()?;
    let device_id = extract_tag(xml, "DeviceID")?;

    let control = match cmd_type.as_str() {
        "Play" => {
            if let Some(scale) = extract_tag(xml, "Scale").and_then(|s| s.parse::<i32>().ok()) {
                PlaybackControl::FastForward { scale }
            } else if let Some(pos) =
                extract_tag(xml, "SeekTime").and_then(|s| s.parse::<u32>().ok())
            {
                PlaybackControl::Seek { position_secs: pos }
            } else {
                PlaybackControl::Play
            }
        },
        "Pause" => PlaybackControl::Pause,
        "Teardown" => PlaybackControl::Teardown,
        _ => return None,
    };

    Some(PlaybackControlInfo {
        sn,
        device_id,
        control,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_playback_sdp() {
        let sdp = build_playback_sdp(
            "34020000002000000001",
            "34020000001320000001",
            "192.168.1.10",
            30000,
            1_700_000_000,
            1_700_003_600,
            "1000000001",
        );
        assert!(sdp.contains("s=Playback"));
        assert!(sdp.contains("u=34020000001320000001:34020000002000000001"));
        assert!(sdp.contains("t=1700000000 1700003600"));
        assert!(sdp.contains("m=video 30000 RTP/AVP 96"));
        assert!(sdp.contains("y=1000000001"));
        assert!(sdp.contains("a=recvonly"));
    }

    #[test]
    fn test_playback_control_roundtrip() {
        for (control, expected_sn) in [
            (PlaybackControl::Play, 1u32),
            (PlaybackControl::Pause, 2),
            (PlaybackControl::Teardown, 3),
            (PlaybackControl::FastForward { scale: 4 }, 4),
            (PlaybackControl::Seek { position_secs: 90 }, 5),
        ] {
            let xml = build_playback_control("34020000001320000001", expected_sn, control);
            let parsed = parse_playback_control(&xml).expect("parse playback control");
            assert_eq!(parsed.sn, expected_sn);
            assert_eq!(parsed.device_id, "34020000001320000001");
            assert_eq!(parsed.control, control);
        }
    }

    #[test]
    fn test_parse_unknown_cmdtype() {
        let xml = "<Control><CmdType>Keepalive</CmdType><SN>1</SN><DeviceID>x</DeviceID></Control>";
        assert!(parse_playback_control(xml).is_none());
    }

    #[test]
    fn test_session_state_machine() {
        let mut session = PlaybackSession::new(
            "call-1",
            "34020000002000000001",
            "34020000001320000001",
            1_700_000_000,
            1_700_003_600,
            "1000000001",
        );
        assert_eq!(session.state, PlaybackState::Inviting);

        // 暂停前不允许暂停
        assert!(!session.apply_control(PlaybackControl::Pause));
        // 开始播放
        assert!(session.apply_control(PlaybackControl::Play));
        assert_eq!(session.state, PlaybackState::Playing);

        // 倍速
        assert!(session.apply_control(PlaybackControl::FastForward { scale: 4 }));
        assert_eq!(session.scale, 4);
        // 非法倍速拒绝
        assert!(!session.apply_control(PlaybackControl::FastForward { scale: 3 }));

        // 定位（范围内允许）
        assert!(session.apply_control(PlaybackControl::Seek { position_secs: 3600 }));
        // 超出录像范围拒绝
        assert!(!session.apply_control(PlaybackControl::Seek { position_secs: 999_999 }));

        // 暂停 → 恢复
        assert!(session.apply_control(PlaybackControl::Pause));
        assert_eq!(session.state, PlaybackState::Paused);
        assert!(session.apply_control(PlaybackControl::Play));
        assert_eq!(session.state, PlaybackState::Playing);
        assert_eq!(session.scale, 1); // 恢复播放重置倍速

        // 停止后拒绝一切控制
        assert!(session.apply_control(PlaybackControl::Teardown));
        assert_eq!(session.state, PlaybackState::Stopped);
        assert!(!session.apply_control(PlaybackControl::Play));
        assert!(!session.apply_control(PlaybackControl::Teardown));
    }
}
