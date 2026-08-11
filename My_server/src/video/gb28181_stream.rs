//! / GB28181视频流处理器

use super::gb28181_ps::PsDemuxer;
use super::rtp::RtpPacket;
use super::{VideoFrame, VideoFrameType};
use crate::protocols::gb28181::{GB28181Protocol, GB28181SipMessage, SipMethod};
use bytes::Bytes;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

/// GB28181视频流处理器
pub struct Gb28181StreamHandler {
    #[allow(dead_code)]
    protocol: GB28181Protocol,
    /// 会话管理 (call_id -> session)
    sessions: Arc<RwLock<HashMap<String, StreamSession>>>,
    /// RTP序列号 (ssrc -> sequence)
    rtp_sequences: Arc<RwLock<HashMap<u32, u16>>>,
    /// RTP时间戳 (ssrc -> timestamp)
    #[allow(dead_code)]
    rtp_timestamps: Arc<RwLock<HashMap<u32, u32>>>,
    /// PS 解复用状态 (ssrc -> 有状态解复用器 + 访问单元累积)
    ps_demuxers: Arc<RwLock<HashMap<u32, PsDemuxState>>>,
    /// SIP 端口
    sip_port: u16,
    /// RTP 起始端口
    rtp_port_start: u16,
    /// RTP 结束端口
    rtp_port_end: u16,
}

impl Gb28181StreamHandler {
    /// 获取 SIP 端口
    pub fn sip_port(&self) -> u16 {
        self.sip_port
    }
    /// 获取 RTP 端口范围开始
    pub fn rtp_port_start(&self) -> u16 {
        self.rtp_port_start
    }
    /// 获取 RTP 端口范围结束
    pub fn rtp_port_end(&self) -> u16 {
        self.rtp_port_end
    }
}

/// 视频流会话
#[derive(Debug, Clone)]
struct StreamSession {
    /// 设备ID
    terminal_no: String,
    /// 通道ID
    channel_id: u8,
    /// SSRC
    ssrc: u32,
    /// 服务器IP
    server_ip: String,
    /// 服务器端口
    server_port: u16,
    /// 设备IP
    device_ip: Option<String>,
    /// 设备端口
    device_port: Option<u16>,
    /// 会话状态
    state: SessionState,
}

/// 会话状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// 等待INVITE响应
    InviteSent,
    /// 正在建立
    Establishing,
    /// 已建立
    Established,
    /// 正在关闭
    Closing,
    /// 已关闭
    Closed,
}

impl Gb28181StreamHandler {
    /// 创建新的GB28181流处理器
    pub fn new(sip_port: u16, rtp_port_start: u16, rtp_port_end: u16) -> Self {
        Self {
            protocol: GB28181Protocol::new(),
            sessions: Arc::new(RwLock::new(HashMap::new())),
            rtp_sequences: Arc::new(RwLock::new(HashMap::new())),
            rtp_timestamps: Arc::new(RwLock::new(HashMap::new())),
            ps_demuxers: Arc::new(RwLock::new(HashMap::new())),
            sip_port,
            rtp_port_start,
            rtp_port_end,
        }
    }

    /// 获取 RTP 接收端口
    pub fn rtp_port(&self) -> u16 {
        self.rtp_port_start
    }

    /// 根据H.264 NALU header检测帧类型
    /// NALU类型: 1-5为视频帧，其中5为IDR帧(I帧)
    fn detect_frame_type(&self, payload: &[u8]) -> VideoFrameType {
        if payload.is_empty() {
            return VideoFrameType::PFrame;
        }

        let mut data = payload;

        // 跳过起始码 (00 00 00 01 或 00 00 01)
        if data.len() >= 4 && data[0..4] == [0, 0, 0, 1] {
            data = &data[4..];
        } else if data.len() >= 3 && data[0..3] == [0, 0, 1] {
            data = &data[3..];
        }

        if data.is_empty() {
            return VideoFrameType::PFrame;
        }

        // NALU类型位于第一个字节的低5位
        let nalu_type = data[0] & 0x1F;

        match nalu_type {
            1 => VideoFrameType::PFrame,     // 非IDR帧
            2..=4 => VideoFrameType::PFrame, // P/B帧（H.264规范中2=P, 3=B）
            5 => VideoFrameType::IFrame,     // IDR帧(I帧)
            _ => VideoFrameType::PFrame,     // 其他类型默认为P帧
        }
    }

    /// 处理SIP消息
    pub async fn process_sip_message(&self, data: &[u8]) -> Result<SipMessage, StreamError> {
        let message_str = String::from_utf8_lossy(data);
        let sip_message = GB28181SipMessage::from_str(&message_str)
            .map_err(|e| StreamError::ParseError(e.to_string()))?;

        debug!("Processing SIP message: method={:?}", sip_message.method);

        match sip_message.method {
            SipMethod::Invite => {
                // 处理INVITE请求
                self.handle_invite(&sip_message).await?;
            },
            SipMethod::Ack => {
                // 处理ACK确认
                self.handle_ack(&sip_message).await?;
            },
            SipMethod::Bye => {
                // 处理BYE请求
                self.handle_bye(&sip_message).await?;
            },
            SipMethod::Register => {
                // 处理REGISTER请求
                info!("Received REGISTER request from {}", sip_message.from);
            },
            SipMethod::Message => {
                // 处理MESSAGE请求
                self.handle_message(&sip_message).await?;
            },
            _ => {
                debug!("Unhandled SIP method: {:?}", sip_message.method);
            },
        }

        Ok(SipMessage {
            method: sip_message.method,
            call_id: sip_message.call_id,
            from: sip_message.from,
            to: sip_message.to,
        })
    }

    /// 处理INVITE请求
    async fn handle_invite(&self, message: &GB28181SipMessage) -> Result<(), StreamError> {
        debug!("Handling INVITE request: call_id={}", message.call_id);

        // 提取设备ID
        let terminal_no = message
            .from
            .strip_prefix("<sip:")
            .and_then(|s| s.strip_suffix('>'))
            .and_then(|s| s.split('@').next())
            .ok_or_else(|| StreamError::InvalidData("Missing device ID".to_string()))?;

        // 提取SDP信息
        let sdp = message
            .sdp
            .as_ref()
            .ok_or_else(|| StreamError::InvalidData("Missing SDP".to_string()))?;

        // 解析SDP获取IP和端口
        let (device_ip, device_port) = self.parse_sdp_for_connection(sdp)?;

        // 创建新会话
        let ssrc = self.generate_ssrc(terminal_no);
        let session = StreamSession {
            terminal_no: terminal_no.to_string(),
            channel_id: 1,
            ssrc,
            server_ip: "0.0.0.0".to_string(),
            server_port: self.rtp_port_start, // 使用配置的 RTP 端口
            device_ip: Some(device_ip),
            device_port: Some(device_port),
            state: SessionState::InviteSent,
        };

        let mut sessions = self.sessions.write().await;
        sessions.insert(message.call_id.clone(), session);

        info!("Created new session for device {}", terminal_no);

        Ok(())
    }

    /// 处理ACK确认
    async fn handle_ack(&self, message: &GB28181SipMessage) -> Result<(), StreamError> {
        debug!("Handling ACK: call_id={}", message.call_id);

        let mut sessions = self.sessions.write().await;
        if let Some(session) = sessions.get_mut(&message.call_id) {
            session.state = SessionState::Established;
            info!("Session {} established", message.call_id);
        }

        Ok(())
    }

    /// 处理BYE请求
    async fn handle_bye(&self, message: &GB28181SipMessage) -> Result<(), StreamError> {
        debug!("Handling BYE: call_id={}", message.call_id);

        let mut sessions = self.sessions.write().await;
        if let Some(mut session) = sessions.remove(&message.call_id) {
            session.state = SessionState::Closed;
            info!("Session {} closed", message.call_id);
        }

        Ok(())
    }

    /// 处理MESSAGE请求
    async fn handle_message(&self, message: &GB28181SipMessage) -> Result<(), StreamError> {
        debug!("Handling MESSAGE: call_id={}", message.call_id);

        // GB28181的MESSAGE通常包含设备状态、报警信息等
        let content_type = message.content_type.as_deref().unwrap_or("");
        let body = extract_message_body(&message.raw);

        match content_type {
            "Application/MANSCDP" => {
                if let Ok(xml_str) = std::str::from_utf8(body.as_bytes()) {
                    if let Some(cmd_type) = extract_xml_value(xml_str, "CmdType") {
                        match cmd_type.as_str() {
                            "Keepalive" => {
                                info!("Device keepalive: from={}", message.from);
                            },
                            "Alarm" => {
                                let alarm_priority = extract_xml_value(xml_str, "AlarmPriority");
                                let alarm_method = extract_xml_value(xml_str, "AlarmMethod");
                                let alarm_time = extract_xml_value(xml_str, "AlarmTime");
                                warn!(
                                    "Device alarm: from={}, priority={:?}, method={:?}, time={:?}",
                                    message.from, alarm_priority, alarm_method, alarm_time
                                );
                            },
                            "Catalog" => {
                                let terminal_no = extract_xml_value(xml_str, "DeviceID");
                                info!(
                                    "Catalog response: from={}, terminal_no={:?}",
                                    message.from, terminal_no
                                );
                            },
                            "DeviceInfo" => {
                                let terminal_no = extract_xml_value(xml_str, "DeviceID");
                                let manufacturer = extract_xml_value(xml_str, "Manufacturer");
                                info!(
                                    "DeviceInfo response: from={}, terminal_no={:?}, manufacturer={:?}",
                                    message.from, terminal_no, manufacturer
                                );
                            },
                            _ => {
                                info!("MANSCDP CmdType: {} from={}", cmd_type, message.from);
                            },
                        }
                    }
                }
            },
            "Application/MANSRTSP" => {
                info!("MANSRTSP message: from={}", message.from);
            },
            _ => {
                debug!(
                    "Unhandled MESSAGE content_type: {} from={}",
                    content_type, message.from
                );
            },
        }

        Ok(())
    }

    /// 处理RTP包并转换为VideoFrame
    ///
    /// 兼容入口：内部委托 `process_rtp_packet_multi`，仅返回首个帧；
    /// PS 解复用场景下单个 RTP 包可能产出 0 或多个帧，新代码应优先使用 multi 版本。
    pub async fn process_rtp_packet(&self, data: &[u8]) -> Result<VideoFrame, StreamError> {
        let frames = self.process_rtp_packet_multi(data).await?;
        frames.into_iter().next().ok_or_else(|| {
            StreamError::InvalidData("RTP packet produced no frame (PS accumulation in progress)".to_string())
        })
    }

    /// 处理RTP包并转换为视频帧列表（GB/T 28181 合规路径）
    ///
    /// 解复用策略：
    /// 1. 负载以 PS 打包起始码（00 00 01 BA）开头 → 走有状态 PS 解复用，
    ///    按 RTP 时间戳聚合访问单元，marker 位触发帧输出；
    /// 2. 非 PS 封装 → 回退裸 H.264 处理（兼容存量非标设备）。
    pub async fn process_rtp_packet_multi(
        &self,
        data: &[u8],
    ) -> Result<Vec<VideoFrame>, StreamError> {
        let packet = RtpPacket::from_bytes(data)
            .ok_or_else(|| StreamError::InvalidData("Invalid RTP packet".to_string()))?;

        debug!(
            "Received RTP packet: ssrc={}, seq={}, size={}, marker={}",
            packet.ssrc,
            packet.sequence,
            packet.payload.len(),
            packet.marker
        );

        // ① GB/T 28181 合规路径：RTP over PS 解复用
        if PsDemuxer::is_ps(&packet.payload) {
            return Ok(self.process_ps_payload(&packet).await);
        }

        // ② 回退：裸 H.264 负载（存量非标设备兼容）
        let frame_type = self.detect_frame_type(&packet.payload);
        let video_frame = VideoFrame::from_vec(
            frame_type,
            packet.timestamp as u64,
            packet.payload.to_vec(),
            packet.sequence as u32,
        );
        Ok(vec![video_frame])
    }

    /// PS 负载解复用：跨 RTP 包拼接 PES，按 RTP 时间戳聚合访问单元
    ///
    /// 帧输出时机：RTP marker 位（访问单元结束）或时间戳跳变（丢包保底）。
    async fn process_ps_payload(&self, packet: &RtpPacket) -> Vec<VideoFrame> {
        let mut demuxers = self.ps_demuxers.write().await;
        // 防御：SSRC 表无界增长时整体重置（会话数有限，正常不会触发）
        if demuxers.len() > 1024 {
            warn!("[GB28181-PS] demuxer table overflow ({}), clearing", demuxers.len());
            demuxers.clear();
        }
        let state = demuxers.entry(packet.ssrc).or_insert_with(PsDemuxState::default);

        let mut frames = Vec::new();
        let units = state.demux.push(&packet.payload);
        for unit in units {
            if !unit.kind.is_video() {
                debug!(
                    "[GB28181-PS] skip non-video PES: stream_id=0x{:02X} kind={:?}",
                    unit.stream_id, unit.kind
                );
                continue;
            }
            // 时间戳跳变且已有累积 → 上一访问单元强制输出（丢包/乱序保底）
            if state.pending_pts != Some(packet.timestamp as u64) && !state.pending_es.is_empty() {
                warn!(
                    "[GB28181-PS] ssrc={} timestamp jump {:?}→{}, flushing {}B pending AU",
                    packet.ssrc,
                    state.pending_pts,
                    packet.timestamp,
                    state.pending_es.len()
                );
                frames.push(state.take_frame(packet.sequence));
            }
            if state.pending_es.is_empty() {
                state.pending_pts = Some(packet.timestamp as u64);
            }
            state.pending_es.extend_from_slice(&unit.es);
        }

        // marker 位：访问单元结束，冲刷解复用器中未完成的 PES 并输出帧
        if packet.marker {
            for unit in state.demux.flush() {
                if unit.kind.is_video() {
                    if state.pending_es.is_empty() {
                        state.pending_pts = unit.pts.or(Some(packet.timestamp as u64));
                    }
                    state.pending_es.extend_from_slice(&unit.es);
                }
            }
            if !state.pending_es.is_empty() {
                if state.pending_pts.is_none() {
                    state.pending_pts = Some(packet.timestamp as u64);
                }
                frames.push(state.take_frame(packet.sequence));
            }
        }

        if !frames.is_empty() {
            debug!(
                "[GB28181-PS] ssrc={} emitted {} frame(s), marker={}",
                packet.ssrc,
                frames.len(),
                packet.marker
            );
        }
        frames
    }

    /// 处理RTP包并获取流ID
    pub async fn process_rtp_with_stream_id(
        &self,
        data: &[u8],
        ssrc: u32,
    ) -> Result<(String, VideoFrame), StreamError> {
        let frame = self.process_rtp_packet(data).await?;

        let stream_id = self.resolve_stream_id(ssrc).await;
        Ok((stream_id, frame))
    }

    /// 处理RTP包并获取流ID（多帧版本，PS 解复用场景）
    pub async fn process_rtp_with_stream_id_multi(
        &self,
        data: &[u8],
        ssrc: u32,
    ) -> Result<(String, Vec<VideoFrame>), StreamError> {
        let frames = self.process_rtp_packet_multi(data).await?;

        let stream_id = self.resolve_stream_id(ssrc).await;
        Ok((stream_id, frames))
    }

    /// 按 SSRC 匹配会话解析流ID
    async fn resolve_stream_id(&self, ssrc: u32) -> String {
        let sessions = self.sessions.read().await;
        for (_call_id, session) in sessions.iter() {
            if session.ssrc == ssrc {
                return format!("gb28181_{}_{}", session.terminal_no, session.channel_id);
            }
        }
        format!("gb28181_ssrc_{}", ssrc)
    }

    /// 将H.264数据打包为RTP包
    /// 正确处理NALU边界和起始码
    pub async fn h264_to_rtp(&self, ssrc: u32, h264_data: &[u8], timestamp: u32) -> Vec<RtpPacket> {
        const MAX_PAYLOAD: usize = 1400;

        let mut rtp_packets = Vec::new();

        // 获取或初始化序列号
        let mut sequences = self.rtp_sequences.write().await;
        let sequence = sequences.entry(ssrc).or_insert(0);

        // 提取所有NALU单元
        let nalu_units = self.extract_nalu_units(h264_data);

        for (i, nalu) in nalu_units.iter().enumerate() {
            let is_last = i == nalu_units.len() - 1;

            if nalu.len() <= MAX_PAYLOAD {
                let packet = RtpPacket::new(96, *sequence, timestamp, ssrc)
                    .with_marker(is_last)
                    .with_payload(Bytes::from(nalu.clone()));
                rtp_packets.push(packet);
                *sequence = sequence.wrapping_add(1);
            } else {
                let fu_headers = self.split_nalu_into_fu_headers(nalu, MAX_PAYLOAD);
                for (j, fu_data) in fu_headers.iter().enumerate() {
                    let fu_is_last = j == fu_headers.len() - 1 && is_last;
                    let packet = RtpPacket::new(96, *sequence, timestamp, ssrc)
                        .with_marker(fu_is_last)
                        .with_payload(Bytes::from(fu_data.clone()));
                    rtp_packets.push(packet);
                    *sequence = sequence.wrapping_add(1);
                }
            }
        }

        rtp_packets
    }

    /// 从H.264数据中提取NALU单元（移除起始码）
    fn extract_nalu_units(&self, data: &[u8]) -> Vec<Vec<u8>> {
        let mut units = Vec::new();
        let mut pos = 0;
        let data_len = data.len();

        while pos < data_len {
            let _start_pos = pos;

            // 查找起始码 (00 00 00 01 或 00 00 01)
            let start_code_len = if pos + 4 <= data_len && data[pos..pos + 4] == [0, 0, 0, 1] {
                4
            } else if pos + 3 <= data_len && data[pos..pos + 3] == [0, 0, 1] {
                3
            } else {
                pos += 1;
                continue;
            };

            pos += start_code_len;
            let nalu_start = pos;

            // 查找下一个起始码或数据结束
            while pos < data_len {
                if (pos + 4 <= data_len && data[pos..pos + 4] == [0, 0, 0, 1])
                    || (pos + 3 <= data_len && data[pos..pos + 3] == [0, 0, 1])
                {
                    break;
                }
                pos += 1;
            }

            let nalu_data = data[nalu_start..pos].to_vec();
            if !nalu_data.is_empty() {
                units.push(nalu_data);
            }
        }

        units
    }

    /// 将大NALU分割为FU-A分片
    fn split_nalu_into_fu_headers(&self, nalu: &[u8], max_payload: usize) -> Vec<Vec<u8>> {
        let mut fu_packets = Vec::new();

        if nalu.is_empty() {
            return fu_packets;
        }

        // NALU头
        let nalu_header = nalu[0];
        let nalu_type = nalu_header & 0x1F;
        let nalu_ref_idc = (nalu_header >> 5) & 0x03;

        // FU-A头: 0x1C | ref_idc, start_bit | 0 | nalu_type
        let fu_header_start = (1 << 7) | nalu_type;
        let fu_header_middle = nalu_type;
        let fu_header_end = (1 << 6) | nalu_type;

        // 去掉NALU头后的载荷数据
        let payload_data = &nalu[1..];
        let payload_len = payload_data.len();
        let mut offset = 0;

        while offset < payload_len {
            let remaining = payload_len - offset;
            let chunk_size = if remaining <= max_payload - 2 {
                remaining
            } else {
                max_payload - 2
            };

            let is_first = offset == 0;
            let is_last = offset + chunk_size >= payload_len;

            let fu_header = if is_first {
                fu_header_start
            } else if is_last {
                fu_header_end
            } else {
                fu_header_middle
            };

            let mut fu_data = vec![(0x1C | (nalu_ref_idc << 5)), fu_header];
            fu_data.extend_from_slice(&payload_data[offset..offset + chunk_size]);

            fu_packets.push(fu_data);
            offset += chunk_size;
        }

        fu_packets
    }

    /// 发送RTP包
    pub async fn send_rtp(
        &self,
        call_id: &str,
        rtp_packets: Vec<RtpPacket>,
    ) -> Result<(), StreamError> {
        let sessions = self.sessions.read().await;
        let session = sessions
            .get(call_id)
            .ok_or_else(|| StreamError::SessionNotFound(call_id.to_string()))?;

        // 绑定UDP socket
        let socket = UdpSocket::bind((session.server_ip.as_str(), session.server_port))
            .await
            .map_err(|e| StreamError::NetworkError(e.to_string()))?;

        let device_ip = session
            .device_ip
            .as_ref()
            .ok_or_else(|| StreamError::InvalidData("Device IP not set".to_string()))?;
        let device_port = session
            .device_port
            .ok_or_else(|| StreamError::InvalidData("Device port not set".to_string()))?;

        // 发送所有RTP包
        for packet in rtp_packets {
            let data = packet.to_bytes();
            socket
                .send_to(&data, (device_ip.as_str(), device_port))
                .await
                .map_err(|e| StreamError::NetworkError(e.to_string()))?;
        }

        Ok(())
    }

    /// 获取会话信息
    pub async fn get_session(&self, call_id: &str) -> Option<StreamSessionInfo> {
        let sessions = self.sessions.read().await;
        sessions.get(call_id).map(|s| StreamSessionInfo {
            terminal_no: s.terminal_no.clone(),
            channel_id: s.channel_id,
            ssrc: s.ssrc,
            state: s.state,
        })
    }

    /// 获取所有会话
    pub async fn get_all_sessions(&self) -> Vec<StreamSessionInfo> {
        let sessions = self.sessions.read().await;
        sessions
            .values()
            .map(|s| StreamSessionInfo {
                terminal_no: s.terminal_no.clone(),
                channel_id: s.channel_id,
                ssrc: s.ssrc,
                state: s.state,
            })
            .collect()
    }

    /// 解析SDP获取连接信息
    fn parse_sdp_for_connection(&self, sdp: &str) -> Result<(String, u16), StreamError> {
        let mut ip = String::new();
        let mut port: Option<u16> = None;

        for line in sdp.lines() {
            if let Some(stripped) = line.strip_prefix("c=IN IP4 ") {
                ip = stripped.to_string();
            } else if line.starts_with("m=video ") {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() > 1 {
                    port = parts[1].parse().ok();
                }
            }

            if !ip.is_empty() && port.is_some() {
                break;
            }
        }

        let port =
            port.ok_or_else(|| StreamError::InvalidData("Port not found in SDP".to_string()))?;
        Ok((ip, port))
    }

    /// 生成SSRC
    fn generate_ssrc(&self, terminal_no: &str) -> u32 {
        // 使用设备ID的哈希作为SSRC
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        terminal_no.hash(&mut hasher);
        hasher.finish() as u32
    }
}

impl Default for Gb28181StreamHandler {
    fn default() -> Self {
        Self::new(5060, 10000, 10100)
    }
}

/// 按 SSRC 维护的 PS 解复用状态
#[derive(Default)]
struct PsDemuxState {
    /// 有状态 PS 解复用器（跨 RTP 包拼接 PES）
    demux: PsDemuxer,
    /// 当前访问单元累积的 ES（Annex-B）
    pending_es: Vec<u8>,
    /// 当前访问单元的 PTS（90kHz）
    pending_pts: Option<u64>,
}

impl PsDemuxState {
    /// 取出当前累积的访问单元组装为 VideoFrame
    fn take_frame(&mut self, sequence: u16) -> VideoFrame {
        let es = std::mem::take(&mut self.pending_es);
        let pts = self.pending_pts.unwrap_or(0);
        self.pending_pts = None;
        let frame_type = detect_es_frame_type(&es);
        VideoFrame::from_vec(frame_type, pts, es, sequence as u32)
    }
}

/// 按 ES 首个 NALU 判定帧类型（IDR → I帧）
fn detect_es_frame_type(es: &[u8]) -> VideoFrameType {
    let mut data = es;
    if data.len() >= 4 && data[0..4] == [0, 0, 0, 1] {
        data = &data[4..];
    } else if data.len() >= 3 && data[0..3] == [0, 0, 1] {
        data = &data[3..];
    }
    match data.first().map(|b| b & 0x1F) {
        Some(5) => VideoFrameType::IFrame,
        _ => VideoFrameType::PFrame,
    }
}

/// SIP消息简化版本
#[derive(Debug, Clone)]
pub struct SipMessage {
    pub method: SipMethod,
    pub call_id: String,
    pub from: String,
    pub to: String,
}

/// 流会话信息
#[derive(Debug, Clone)]
pub struct StreamSessionInfo {
    pub terminal_no: String,
    pub channel_id: u8,
    pub ssrc: u32,
    pub state: SessionState,
}

/// 流处理错误
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("Parse error: {0}")]
    ParseError(String),
    #[error("Invalid data: {0}")]
    InvalidData(String),
    #[error("Network error: {0}")]
    NetworkError(String),
    #[error("Session not found: {0}")]
    SessionNotFound(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_process_sip_invite() {
        let handler = Gb28181StreamHandler::new(5060, 4000, 5000);

        let invite_message = r#"INVITE sip:1112345678@3402000000 SIP/2.0
Via: SIP/2.0/UDP 192.168.1.100:5060
From: <sip:1112345678@3402000000>
To: <sip:3402000000@3402000000>
Call-ID: 12345678@192.168.1.100
CSeq: 1 INVITE
Content-Type: application/sdp
Content-Length: 0

v=0
o=- 0 0 IN IP4 192.168.1.100
s=Play
c=IN IP4 192.168.1.100
t=0 0
m=video 50000 RTP/AVP 96
a=rtpmap:96 H264/90000"#;

        let result = handler.process_sip_message(invite_message.as_bytes()).await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_h264_to_rtp() {
        let handler = Gb28181StreamHandler::new(5060, 4000, 5000);

        // 必须含 NALU 起始码，否则 extract_nalu_units 提取不到任何单元；
        // 单 NALU 1496B > MAX_PAYLOAD(1400) → FU-A 分片 ceil(1495/1398) = 2 包
        let mut h264_data = vec![0x00, 0x00, 0x00, 0x01, 0x65];
        h264_data.extend(std::iter::repeat(0xAA).take(1495));
        let rtp_packets = handler.h264_to_rtp(0x12345678, &h264_data, 0).await;

        assert!(!rtp_packets.is_empty());
        assert_eq!(rtp_packets.len(), 2);
    }
}

fn extract_message_body(raw: &str) -> String {
    if let Some(pos) = raw.find("\r\n\r\n") {
        raw[pos + 4..].to_string()
    } else if let Some(pos) = raw.find("\n\n") {
        raw[pos + 2..].to_string()
    } else {
        String::new()
    }
}

fn extract_xml_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)?;
    let content_start = start + open.len();
    let end = xml[content_start..].find(&close)?;
    Some(xml[content_start..content_start + end].trim().to_string())
}
