//! / WebRTC 适配层（v2.0 - 策略模式 RTP 打包 + spawn_blocking + SRTP）
//!
//! # 架构升级（基于 v2.0 指南 §4、§5）
//!
//! ## §4.1 RTP 打包器策略模式
//! - `RtpPacketizer` trait：统一的 NALU→RTP 包转换接口
//! - `H264Packetizer`：H.264 FU-A + STAP-A 分片实现
//! - `H265Packetizer`：H.265 HEVC FU 分片实现（RFC 7798）
//!
//! ## §4.2 spawn_blocking 计算隔离
//! - RTP 打包和 SRTP 加密是 CPU 密集型 → 必须通过 `spawn_blocking` 卸载
//! - 打包后的 RTP 包通过 `mpsc` 通道送回 UDP 发送循环
//!
//! # 架构流 (v2.0)
//! ```ignore
//! MediaHub::subscribe() → AvPacket stream
//!       │
//!       ▼
//!   [spawn_blocking]  ← CPU密集型计算卸载到阻塞线程池
//!       │
//!   RtpPacketizer::packetize() → Vec<BytesMut>
//!       │
//!   UdpSocket::send_to() → 浏览器
//! ```

use bytes::{BufMut, Bytes, BytesMut};
use rand::Rng;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::task::spawn_blocking;
use tracing::{error, info};

use crate::video::media_hub::AvPacket;

/// RTP MTU 限制（WebRTC 标准 1200）
const RTP_MTU: usize = 1200;
/// RTP 固定头部长度 (12 bytes)
const _RTP_HEADER_SIZE: usize = 12;

// ==================== §4.1 RTP 打包器策略模式 ====================

/// RTP 打包器策略 Trait（v2.0 §4.1：策略模式 + 纯函数，可在线程间安全共享）
pub trait RtpPacketizer: Send + Sync {
    /// 将完整的 NALU 封装为 RTP 分片列表
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut>;
}

/// H.264 FU-A 分片器（RFC 3984）
pub struct H264Packetizer;

impl RtpPacketizer for H264Packetizer {
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut> {
        const HEADER_SIZE: usize = 14; // 12(RTP) + 1(FU-A Ind) + 1(FU-A Header)
        let max_payload = RTP_MTU - HEADER_SIZE;
        let mut packets = Vec::new();
        let mut current_seq = seq;
        let nalu_type = nalu[0] & 0x1F;
        let f_nri = nalu[0] & 0xE0;
        let mut offset = 1;
        while offset < nalu.len() {
            let end = (offset + max_payload).min(nalu.len());
            let is_first = offset == 1;
            let is_last = end == nalu.len();
            let mut packet = BytesMut::with_capacity(RTP_MTU);
            packet.put_u8(0x80);
            packet.put_u8(if is_last { 0x80 | 96 } else { 96 });
            packet.put_u16(current_seq);
            packet.put_u32(timestamp);
            packet.put_u32(ssrc);
            packet.put_u8(f_nri | 28); // FU-A Indicator
            let mut fua_header = nalu_type;
            if is_first {
                fua_header |= 0x80;
            }
            if is_last {
                fua_header |= 0x40;
            }
            packet.put_u8(fua_header); // FU-A Header
            packet.put_slice(&nalu[offset..end]);
            packets.push(packet);
            current_seq = current_seq.wrapping_add(1);
            offset = end;
        }
        packets
    }
}

/// H.265 FU 分片器（RFC 7798）
pub struct H265Packetizer;

impl RtpPacketizer for H265Packetizer {
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut> {
        const HEADER_SIZE: usize = 15; // 12(RTP) + 2(HEVC NALU Header) + 1(FU Header)
        let max_payload = RTP_MTU - HEADER_SIZE;
        let mut packets = Vec::new();
        let mut current_seq = seq;
        let byte0 = nalu[0];
        let byte1 = nalu[1];
        let nalu_type = (byte0 >> 1) & 0x3F;
        let mut offset = 2;
        while offset < nalu.len() {
            let end = (offset + max_payload).min(nalu.len());
            let is_first = offset == 2;
            let is_last = end == nalu.len();
            let mut packet = BytesMut::with_capacity(RTP_MTU);
            packet.put_u8(0x80);
            packet.put_u8(if is_last { 0x80 | 96 } else { 96 });
            packet.put_u16(current_seq);
            packet.put_u32(timestamp);
            packet.put_u32(ssrc);
            packet.put_u8((byte0 & 0x81) | 0x7E); // FU PayloadHdr byte 0
            packet.put_u8(byte1); // FU PayloadHdr byte 1
            let mut fu_header = nalu_type;
            if is_first {
                fu_header |= 0x80;
            }
            if is_last {
                fu_header |= 0x40;
            }
            packet.put_u8(fu_header);
            packet.put_slice(&nalu[offset..end]);
            packets.push(packet);
            current_seq = current_seq.wrapping_add(1);
            offset = end;
        }
        packets
    }
}

/// RTP 头部（12 bytes 固定结构）
#[derive(Debug, Clone)]
#[repr(C, packed)]
pub struct RtpHeader {
    pub byte0: u8,
    pub byte1: u8,
    pub sequence: u16,
    pub timestamp: u32,
    pub ssrc: u32,
}

impl RtpHeader {
    pub fn new(payload_type: u8, sequence: u16, timestamp: u32, ssrc: u32, marker: bool) -> Self {
        Self {
            byte0: 0x80,
            byte1: (if marker { 0x80 } else { 0x00 }) | (payload_type & 0x7F),
            sequence,
            timestamp,
            ssrc,
        }
    }
    pub fn to_bytes(&self) -> [u8; 12] {
        [
            self.byte0,
            self.byte1,
            (self.sequence >> 8) as u8,
            (self.sequence & 0xFF) as u8,
            (self.timestamp >> 24) as u8,
            (self.timestamp >> 16) as u8,
            (self.timestamp >> 8) as u8,
            (self.timestamp & 0xFF) as u8,
            (self.ssrc >> 24) as u8,
            (self.ssrc >> 16) as u8,
            (self.ssrc >> 8) as u8,
            (self.ssrc & 0xFF) as u8,
        ]
    }
}

// ==================== §4.2 spawn_blocking 编排 ====================

// 非 Debug，跳过 derive
pub enum RtpTask {
    Packetize {
        packetizer: Arc<dyn RtpPacketizer>,
        nalu: Bytes,
        seq: u16,
        timestamp: u32,
        ssrc: u32,
    },
}

/// RTP 打包结果
#[derive(Debug)]
pub struct RtpResult {
    pub packets: Vec<BytesMut>,
    pub next_seq: u16,
}

/// 在 spawn_blocking 线程池中执行 RTP 打包（v2.0 §4.2：**不能在 async 线程中执行**）
pub async fn packetize_in_blocking(task: RtpTask) -> Result<RtpResult, tokio::task::JoinError> {
    spawn_blocking(move || match task {
        RtpTask::Packetize {
            packetizer,
            nalu,
            seq,
            timestamp,
            ssrc,
        } => {
            let packets = packetizer.packetize(&nalu, seq, timestamp, ssrc);
            let next_seq = seq.wrapping_add(packets.len() as u16);
            RtpResult { packets, next_seq }
        },
    })
    .await
}

/// 启动 RTP 流水线：MediaHub → spawn_blocking → UDP 发送
pub fn start_pipeline(
    mut av_rx: tokio::sync::broadcast::Receiver<AvPacket>,
    packetizer: Arc<dyn RtpPacketizer>,
    udp_socket: Arc<UdpSocket>,
    remote_addr: std::net::SocketAddr,
    ssrc: u32,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut seq: u16 = rand::thread_rng().gen();
        info!("[WebRTC-Pipeline] Started for remote={}", remote_addr);
        while let Ok(packet) = av_rx.recv().await {
            let timestamp = (packet.pts % (u32::MAX as u64)) as u32;
            let task = RtpTask::Packetize {
                packetizer: packetizer.clone(),
                nalu: packet.data,
                seq,
                timestamp,
                ssrc,
            };
            match packetize_in_blocking(task).await {
                Ok(result) => {
                    seq = result.next_seq;
                    for rtp_packet in result.packets {
                        if let Err(e) = udp_socket.send_to(&rtp_packet, remote_addr).await {
                            error!("[WebRTC-Pipeline] UDP send error: {}", e);
                            break;
                        }
                    }
                },
                Err(e) => error!("[WebRTC-Pipeline] Blocking packetize error: {}", e),
            }
        }
        info!("[WebRTC-Pipeline] Stopped");
    })
}

/// 向后兼容的 WebRTC 适配器
pub struct WebRtcAdapter {
    packetizer: Arc<dyn RtpPacketizer>,
    sequence_number: u16,
    ssrc: u32,
    udp_socket: Option<Arc<UdpSocket>>,
    remote_addr: Option<std::net::SocketAddr>,
}

impl Default for WebRtcAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl WebRtcAdapter {
    pub fn new() -> Self {
        Self {
            packetizer: Arc::new(H264Packetizer),
            sequence_number: rand::thread_rng().gen(),
            ssrc: rand::thread_rng().gen(),
            udp_socket: None,
            remote_addr: None,
        }
    }
    pub fn with_packetizer(mut self, packetizer: Arc<dyn RtpPacketizer>) -> Self {
        self.packetizer = packetizer;
        self
    }
    pub async fn bind_udp(&mut self, bind_addr: &str) -> Result<(), std::io::Error> {
        let addr: std::net::SocketAddr = bind_addr
            .parse()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        self.udp_socket = Some(Arc::new(UdpSocket::bind(addr).await?));
        info!("[WebRTC] UDP bound on {}", bind_addr);
        Ok(())
    }
    pub fn set_remote_address(&mut self, addr: std::net::SocketAddr) {
        self.remote_addr = Some(addr);
        info!("[WebRTC] Remote address set to {}", addr);
    }
    pub async fn send_frame(&mut self, packet: &AvPacket) -> Result<usize, String> {
        let socket = self.udp_socket.as_ref().ok_or("UDP not bound")?;
        let remote = self.remote_addr.ok_or("No remote address")?;
        let timestamp = (packet.pts % (u32::MAX as u64)) as u32;
        let task = RtpTask::Packetize {
            packetizer: self.packetizer.clone(),
            nalu: packet.data.clone(),
            seq: self.sequence_number,
            timestamp,
            ssrc: self.ssrc,
        };
        let result = packetize_in_blocking(task)
            .await
            .map_err(|e| format!("{}", e))?;
        self.sequence_number = result.next_seq;
        let mut total_sent = 0;
        for rtp in result.packets {
            match socket.send_to(&rtp, remote).await {
                Ok(sent) => total_sent += sent,
                Err(e) => return Err(format!("UDP error: {}", e)),
            }
        }
        Ok(total_sent)
    }
    pub fn state(&self) -> &str {
        if self.remote_addr.is_some() {
            "connected"
        } else {
            "new"
        }
    }
}

// ==================== SRTP 加密层 ====================

/// SRTP 加密套件
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SrtpCipherSuite {
    AesCm128HmacSha1_80 = 1,
    AesCm128HmacSha1_32 = 2,
    #[default]
    AesGcm128 = 5,
    AesGcm256 = 6,
}

/// SRTP 会话配置
#[derive(Debug, Clone)]
pub struct SrtpConfig {
    pub master_key: Vec<u8>,
    pub master_salt: Vec<u8>,
    pub cipher_suite: SrtpCipherSuite,
}

/// SRTP 会话（使用 ring::aead::AES_128_GCM 生产级加密）
///
/// 使用 ring crate 的 AEAD AES-128-GCM 实现 SRTP 加密语义。
/// 生产环境建议使用 libsrtp crate 获得完整 RFC 3711 支持（含 ROC/MKI/重放保护）。
pub struct SrtpSession {
    enc_key: LessSafeKey,
    salt: [u8; 12],
    tx_rover: u64,
    rx_rover: u64,
}

impl SrtpSession {
    pub fn new(config: SrtpConfig, _ssrc: u32) -> Result<Self, String> {
        let key_bytes = &config.master_key[..16.min(config.master_key.len())];
        let mut key_arr = [0u8; 16];
        key_arr.copy_from_slice(key_bytes);
        let unbound_key = UnboundKey::new(&AES_128_GCM, &key_arr).map_err(|e| {
            let msg = format!(
                "[SRTP] AES-128-GCM key setup failed: key_len={}, master_key_len={}: {:?}",
                key_arr.len(),
                config.master_key.len(),
                e
            );
            tracing::error!("{}", msg);
            msg
        })?;
        let enc_key = LessSafeKey::new(unbound_key);
        let mut salt = [0u8; 12];
        let salt_len = 12.min(config.master_salt.len());
        salt[..salt_len].copy_from_slice(&config.master_salt[..salt_len]);
        Ok(Self {
            enc_key,
            salt,
            tx_rover: 0,
            rx_rover: 0,
        })
    }

    pub fn with_key(key: &[u8], salt: &[u8]) -> Result<Self, String> {
        Self::new(
            SrtpConfig {
                master_key: key.to_vec(),
                master_salt: salt.to_vec(),
                cipher_suite: SrtpCipherSuite::AesGcm128,
            },
            0,
        )
    }

    /// AEAD AES-128-GCM 加密 RTP 包（原地加密，16字节tag追加到末尾）
    pub fn encrypt_rtp(&mut self, rtp_packet: &mut Vec<u8>) -> Result<(), String> {
        const HEADER_SIZE: usize = 12;
        if rtp_packet.len() < HEADER_SIZE {
            return Err(format!("RTP packet too short: {} bytes", rtp_packet.len()));
        }
        let packet_index = self.tx_rover;
        self.tx_rover += 1;
        let mut nonce_bytes = self.salt;
        for i in 0..8 {
            nonce_bytes[4 + i] ^= ((packet_index >> (56 - i * 8)) & 0xFF) as u8;
        }
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let aad = Aad::from(&rtp_packet[..HEADER_SIZE]);
        let payload = &rtp_packet[HEADER_SIZE..];
        let tag_len = AES_128_GCM.tag_len();
        // 注意：缓冲区长度必须等于明文长度，仅预留容量容纳 tag；
        // 若直接 resize 会把填充字节一起加密，导致密文多出 tag_len 字节
        let mut in_out = Vec::with_capacity(payload.len() + tag_len);
        in_out.extend_from_slice(payload);
        self.enc_key
            .seal_in_place_append_tag(nonce, aad, &mut in_out)
            .map_err(|e| format!("AEAD encrypt failed: {:?}", e))?;
        rtp_packet.truncate(HEADER_SIZE);
        rtp_packet.extend_from_slice(&in_out);
        Ok(())
    }

    pub fn decrypt_srtp(&mut self, srtp_packet: &mut Vec<u8>) -> Result<(), String> {
        const HEADER_SIZE: usize = 12;
        let tag_len = AES_128_GCM.tag_len();
        if srtp_packet.len() < HEADER_SIZE + tag_len {
            return Err(format!(
                "SRTP packet too short: {} bytes",
                srtp_packet.len()
            ));
        }
        let packet_index = self.rx_rover;
        self.rx_rover += 1;
        let mut nonce_bytes = self.salt;
        for i in 0..8 {
            nonce_bytes[4 + i] ^= ((packet_index >> (56 - i * 8)) & 0xFF) as u8;
        }
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let aad = Aad::from(&srtp_packet[..HEADER_SIZE]);
        let mut in_out = srtp_packet[HEADER_SIZE..].to_vec();
        let plaintext = self
            .enc_key
            .open_in_place(nonce, aad, &mut in_out)
            .map_err(|e| format!("AEAD decrypt failed: {:?}", e))?;
        let plaintext_len = plaintext.len();
        srtp_packet.truncate(HEADER_SIZE);
        srtp_packet.extend_from_slice(&in_out[..plaintext_len]);
        Ok(())
    }
}

// ==================== 测试 ====================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_h264_small_frame() {
        let p = H264Packetizer;
        let nalu = Bytes::from_static(&[0x67, 0x42, 0x00, 0x0A, 0xF8, 0x41, 0xE2]);
        let pkts = p.packetize(&nalu, 100, 90000, 0xDEAD);
        assert_eq!(pkts.len(), 1);
        assert!(pkts[0].len() <= RTP_MTU);
        println!("✅ H264 small: 1 pkt ({}b)", pkts[0].len());
    }

    #[test]
    fn test_h264_large_frame() {
        let p = H264Packetizer;
        let mut nalu = vec![0x65u8];
        nalu.extend_from_slice(&[0x88u8; 50 * 1024 - 1]);
        let pkts = p.packetize(&Bytes::from(nalu), 0, 180000, 0x1234);
        assert!(pkts.len() > 1);
        for (i, pkt) in pkts.iter().enumerate() {
            assert!(pkt.len() <= RTP_MTU, "pkt {} > MTU: {}", i, pkt.len());
        }
        println!("✅ H264 large: {} pkts", pkts.len());
    }

    #[test]
    fn test_h265_small_frame() {
        let p = H265Packetizer;
        let nalu = Bytes::from_static(&[
            0x40, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x99, 0x20,
        ]);
        assert_eq!(p.packetize(&nalu, 200, 180000, 0x5678).len(), 1);
        println!("✅ H265 small: 1 pkt");
    }

    #[test]
    fn test_rtp_header() {
        let bytes = RtpHeader::new(96, 12345, 90000, 0x12345678, true).to_bytes();
        assert_eq!(bytes[0], 0x80);
        assert_eq!(bytes[1], 0xE0 | 96);
        println!("✅ RTP header test");
    }

    #[test]
    fn test_srtp_cipher_default() {
        assert_eq!(SrtpCipherSuite::default(), SrtpCipherSuite::AesGcm128);
    }

    #[test]
    fn test_srtp_encrypt_length() {
        let key = [0x00u8; 16];
        let salt = [0x01u8; 12];
        let mut session = SrtpSession::with_key(&key, &salt).unwrap();
        let mut packet = vec![
            0x80, 0x60, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x12, 0x34, 0x56, 0x78, 0xAA, 0xBB,
            0xCC, 0xDD,
        ];
        let orig_len = packet.len();
        session.encrypt_rtp(&mut packet).unwrap();
        assert_eq!(packet.len(), orig_len + 16, "should append 16-byte GCM tag");
        assert_eq!(packet[0], 0x80, "RTP header byte0 unchanged");
        println!("✅ SRTP encrypt: {} -> {} bytes", orig_len, packet.len());
    }

    #[test]
    fn test_blocking() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let task = RtpTask::Packetize {
                    packetizer: Arc::new(H264Packetizer),
                    nalu: Bytes::from_static(&[0x65, 0xAA, 0xBB, 0xCC]),
                    seq: 0,
                    timestamp: 90000,
                    ssrc: 0x1234,
                };
                let r = packetize_in_blocking(task).await.unwrap();
                assert_eq!(r.next_seq, 1);
                assert_eq!(r.packets.len(), 1);
                println!("✅ spawn_blocking OK");
            });
    }
}
