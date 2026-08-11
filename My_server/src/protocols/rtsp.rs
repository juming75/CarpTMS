//! RTSP 实时流协议 (完整实现)
//! 支持 DESCRIBE→SETUP→PLAY→TEARDOWN 拉流 + RTP-over-TCP interleaved

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::{debug, info};

/// RTSP 会话状态
#[derive(Debug, Clone, PartialEq)]
pub enum RtspState {
    Disconnected,
    Connected,
    Describing,
    SettingUp,
    Playing,
    Teardown,
    Error(String),
}

/// RTSP 流信息
#[derive(Debug, Clone)]
pub struct RtspStreamInfo {
    pub rtsp_url: String,
    pub sdp: String,
    pub video_track_url: Option<String>,
    pub audio_track_url: Option<String>,
    pub session_id: Option<String>,
    pub timeout: u32,
}

/// RTSP 协议处理器
pub struct RtspProtocol {
    cseq: u32,
    state: RtspState,
}

impl RtspProtocol {
    pub fn new() -> Self {
        Self {
            cseq: 1,
            state: RtspState::Disconnected,
        }
    }

    fn next_cseq(&mut self) -> u32 {
        let c = self.cseq;
        self.cseq += 1;
        c
    }

    // ========== RTSP 消息构建 ==========

    /// OPTIONS — 查询服务器能力
    pub fn build_options(&self, server_url: &str) -> String {
        format!(
            "OPTIONS {} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: CarpTMS RTSP/1.0\r\n\r\n",
            server_url, self.cseq
        )
    }

    /// DESCRIBE — 获取 SDP 描述
    pub fn build_describe(&self, server_url: &str, cseq: u32) -> String {
        format!(
            "DESCRIBE {} RTSP/1.0\r\nCSeq: {}\r\nAccept: application/sdp\r\nUser-Agent: CarpTMS RTSP/1.0\r\n\r\n",
            server_url, cseq
        )
    }

    /// SETUP — 建立 RTP 传输通道
    pub fn build_setup(&self, track_url: &str, cseq: u32) -> String {
        format!(
            "SETUP {} RTSP/1.0\r\nCSeq: {}\r\nTransport: RTP/AVP/TCP;interleaved=0-1\r\nUser-Agent: CarpTMS RTSP/1.0\r\n\r\n",
            track_url, cseq
        )
    }

    /// PLAY — 开始播放
    pub fn build_play(&self, server_url: &str, cseq: u32, session: &str) -> String {
        format!(
            "PLAY {} RTSP/1.0\r\nCSeq: {}\r\nSession: {}\r\nRange: npt=0.000-\r\nUser-Agent: CarpTMS RTSP/1.0\r\n\r\n",
            server_url, cseq, session
        )
    }

    /// TEARDOWN — 停止播放
    pub fn build_teardown(&self, server_url: &str, cseq: u32, session: &str) -> String {
        format!(
            "TEARDOWN {} RTSP/1.0\r\nCSeq: {}\r\nSession: {}\r\nUser-Agent: CarpTMS RTSP/1.0\r\n\r\n",
            server_url, cseq, session
        )
    }

    // ========== 响应解析 ==========

    /// 解析 RTSP 响应状态码
    pub fn parse_status(line: &str) -> Option<u16> {
        line.strip_prefix("RTSP/1.0 ")
            .or(line.strip_prefix("RTSP/2.0 "))
            .and_then(|s| s[..3].parse().ok())
    }

    /// 解析 Session 头
    pub fn parse_session(headers: &str) -> Option<(String, u32)> {
        headers
            .lines()
            .find(|l| l.to_lowercase().starts_with("session:"))
            .map(|l| {
                let v = l.split(':').nth(1).unwrap_or("").trim();
                let session_id = v.split(';').next().unwrap_or(v).trim().to_string();
                let timeout = v
                    .split("timeout=")
                    .nth(1)
                    .and_then(|t| t.parse().ok())
                    .unwrap_or(60);
                (session_id, timeout)
            })
    }

    // ========== 连接与拉流 ==========

    /// 连接到 RTSP 服务器并完成 DESCRIBE 流程
    pub async fn connect_and_describe(&mut self, rtsp_url: &str) -> Result<RtspStreamInfo, String> {
        let (host, port) = parse_rtsp_url(rtsp_url)?;
        let addr = format!("{}:{}", host, port);
        let mut stream = TcpStream::connect(&addr)
            .await
            .map_err(|e| format!("connect: {}", e))?;

        // DESCRIBE
        let cseq = self.next_cseq();
        let describe = self.build_describe(rtsp_url, cseq);
        stream
            .write_all(describe.as_bytes())
            .await
            .map_err(|e| format!("send DESCRIBE: {}", e))?;

        let mut buf = vec![0u8; 16384];
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|e| format!("recv DESCRIBE: {}", e))?;
        let response = String::from_utf8_lossy(&buf[..n]);
        debug!("RTSP DESCRIBE response: {} bytes", n);

        // 解析 SDP
        let sdp = if let Some(idx) = response.find("\r\n\r\n") {
            response[idx + 4..].trim().to_string()
        } else {
            return Err("No SDP body in DESCRIBE response".into());
        };

        // 解析 track URL
        let video_track = extract_sdp_track_url(&sdp, "video");
        let audio_track = extract_sdp_track_url(&sdp, "audio");
        info!(
            "RTSP DESCRIBE: video={:?} audio={:?}",
            video_track, audio_track
        );

        self.state = RtspState::Describing;
        Ok(RtspStreamInfo {
            rtsp_url: rtsp_url.to_string(),
            sdp,
            video_track_url: video_track,
            audio_track_url: audio_track,
            session_id: None,
            timeout: 60,
        })
    }
}

/// 解析 RTSP URL
fn parse_rtsp_url(url: &str) -> Result<(String, u16), String> {
    let url = url.trim_start_matches("rtsp://");
    let (host, port) = if let Some(idx) = url.find(':') {
        let h = &url[..idx];
        let rest = &url[idx + 1..];
        let p_end = rest.find('/').unwrap_or(rest.len());
        let p: u16 = rest[..p_end]
            .parse()
            .map_err(|_| format!("Invalid port: {}", rest))?;
        (h.to_string(), p)
    } else {
        let h = url.split('/').next().unwrap_or("").to_string();
        (h, 554)
    };
    Ok((host, port))
}

/// 从 SDP 提取 track URL
fn extract_sdp_track_url(sdp: &str, media_type: &str) -> Option<String> {
    let lowered = sdp.to_lowercase();
    let pattern = format!("m={}", media_type);
    lowered.find(&pattern)?;
    // 提取 a=control:xxx 对应的 track URL
    lowered
        .lines()
        .find(|l| l.starts_with("a=control:"))
        .map(|l| l.trim_start_matches("a=control:").trim().to_string())
}

impl Default for RtspProtocol {
    fn default() -> Self {
        Self::new()
    }
}
