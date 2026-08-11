//! / JT1078/JT808 TCP 零拷贝Codec
//!
//! 基于《全栈Rust车载视频网关架构设计指南》2.1节设计
//! 使用 tokio_util::codec::Decoder 实现高效的TCP粘包/拆包处理
//!
//! # 设计原则
//! - 零拷贝: 使用 BytesMut::split_to() 切分数据，避免内存复制
//! - 安全性: 最大帧长度限制(2MB)，防止恶意数据导致OOM
//! - 高性能: 最小化系统调用和内存分配

use bytes::{Buf, BytesMut};
use std::io;
use tokio_util::codec::Decoder;
use tracing::{debug, warn};

/// 在字节流中查找子序列（用于 JT1078 magic 重同步）
fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// JT808 帧解码器
///
/// 处理JT808协议的TCP粘包问题
/// JT808帧格式:
/// ```text
/// 0x7E [消息体] [校验码] 0x7E
/// ```
/// 其中消息体中的0x7E需转义为0x7D 0x5E，0x7D转义为0x7D 0x5D
pub struct Jt808Codec {
    max_frame_length: usize,
}

impl Default for Jt808Codec {
    fn default() -> Self {
        Self::new()
    }
}

impl Jt808Codec {
    pub fn new() -> Self {
        Self {
            max_frame_length: 2 * 1024 * 1024,
        }
    }

    pub fn with_max_length(max_length: usize) -> Self {
        Self {
            max_frame_length: max_length,
        }
    }
}

impl Decoder for Jt808Codec {
    type Item = Vec<u8>;
    type Error = io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        const JT1078_MAGIC: [u8; 4] = [0x30, 0x31, 0x63, 0x64];

        if src.is_empty() {
            return Ok(None);
        }

        // [失步恢复] 缓冲区不是 JT1078 magic 开头时，比较 magic 与 0x7E 谁先出现：
        // magic 更近说明中间是视频载荷垃圾（H.264 载荷含 0x7E 字节），优先按 magic 重同步，
        // 避免 0x7E…0x7E 区间吞掉后续完整 JT1078 视频帧
        let at_magic = src.len() >= 4 && src[..4] == JT1078_MAGIC;
        if !at_magic {
            let magic_pos = find_subsequence(src, &JT1078_MAGIC);
            let seven_e_pos = src.iter().position(|&b| b == 0x7E);
            match (magic_pos, seven_e_pos) {
                // magic 存在且先于 0x7E（或没有 0x7E）：丢弃 magic 之前的垃圾
                (Some(m), None) => {
                    if m > 0 {
                        debug!(
                            "[Jt808Codec] Resync to JT1078 magic at +{}, dropping {} bytes",
                            m, m
                        );
                        src.advance(m);
                    }
                },
                (Some(m), Some(p)) if m < p => {
                    debug!("[Jt808Codec] Resync to JT1078 magic at +{} (before 0x7E at +{}), dropping {} bytes", m, p, m);
                    src.advance(m);
                },
                // 0x7E 在前（或无 magic）：走 JT808 路径
                (_, Some(p)) => {
                    if p > 0 {
                        debug!(
                            "[Jt808Codec] Discarding {} bytes before 0x7E: {:02x?}",
                            p,
                            &src[..std::cmp::min(p, 32)]
                        );
                        src.advance(p);
                    }
                },
                (None, None) => {
                    // 既无 magic 也无 0x7E：保留末尾 3 字节（可能是不完整 magic 前缀），其余丢弃
                    if src.len() > 3 {
                        let drop = src.len() - 3;
                        debug!("[Jt808Codec] No frame marker, dropping {} bytes", drop);
                        src.advance(drop);
                    }
                    return Ok(None);
                },
            }
        }

        // JT1078 帧检测：起始标识符 0x30316364 ("01cd")
        // JT1078 帧不走 0x7E 分隔，需要按帧头中的体长度提取
        if src.len() >= 4 && src[..4] == JT1078_MAGIC {
            // 最小可解析帧头：厂商 17B / 国标透传 18B；不足时等待更多数据
            if src.len() < 17 {
                return Ok(None);
            }

            // [国标合规] 统一帧头解析：JT/T 1078-2016 国标 30B/26B/18B 优先，
            // 厂商 20B/18B/17B 变体回退，获取实际帧头长度和body长度
            let wire = match crate::protocols::jt1078::parse_wire_header(&src) {
                Some(w) => w,
                None => {
                    // 数据不足以判定时等待更多（国标帧头最长需 30B）
                    if src.len() < 30 {
                        return Ok(None);
                    }
                    // 帧头解析失败：不盲目跳4字节，重同步到下一个 magic
                    let next = find_subsequence(&src[1..], &JT1078_MAGIC).map(|i| i + 1);
                    let skip = next.unwrap_or(1);
                    warn!(
                        "[Jt808Codec] JT1078 帧头解析失败 (src_len={})，重同步跳过 {} 字节",
                        src.len(),
                        skip
                    );
                    src.advance(skip);
                    return Ok(None);
                },
            };

            let header_length = wire.header_length;
            let body_length = wire.body_length;
            let total_length = header_length + body_length;

            debug!(
                "[Jt808Codec] JT1078 detect({:?}): src_len={} body_len={} total={} hdr={}B",
                wire.variant, src.len(), body_length, total_length, header_length
            );

            if total_length > self.max_frame_length {
                warn!(
                    "[Jt808Codec] JT1078 frame too large: {} (max={}), skipping 4 bytes",
                    total_length, self.max_frame_length
                );
                src.advance(4);
                return Ok(None);
            }

            if src.len() < total_length {
                debug!(
                    "[Jt808Codec] JT1078 waiting more data: have={} need={}",
                    src.len(),
                    total_length
                );
                return Ok(None);
            }

            let frame_data = src.split_to(total_length);
            debug!(
                "[Jt808Codec] Extracted JT1078 frame: {} bytes (body_len={}, header={}B) head={:02x?}",
                frame_data.len(), body_length, header_length,
                &frame_data[..std::cmp::min(frame_data.len(), 24)]
            );
            return Ok(Some(frame_data.to_vec()));
        }

        // JT808 帧提取：0x7E 起始/结束标识符
        if let Some(start_pos) = src.iter().position(|&b| b == 0x7E) {
            if start_pos > 0 {
                debug!(
                    "[Jt808Codec] Discarding {} bytes before 0x7E: {:02x?}",
                    start_pos,
                    &src[..std::cmp::min(start_pos, 32)]
                );
                src.advance(start_pos);
            }
        } else {
            // 没有 0x7E 也不是 JT1078 帧：检查是否为RTP包
            // RTP包特征: 版本号=2 (bit7-6=10), CSRC计数<=15 (bit5-0)
            if src.len() >= 12 {
                let rtp_version = (src[0] >> 6) & 0x03;
                let has_marker = (src[1] >> 7) & 0x01 == 1;
                let payload_type = src[1] & 0x7F;
                let seq_num = u16::from_be_bytes([src[2], src[3]]);

                if rtp_version == 2 && payload_type <= 127 {
                    // RTP包：提取完整包（根据RTP头长度字段计算）
                    let csrc_count = src[0] & 0x0F;
                    let rtp_header_len = 12 + (csrc_count * 4);

                    if src.len() >= rtp_header_len as usize {
                        // TCP流中的RTP包：需要估算长度
                        // 最小RTP包：12字节头 + 1字节载荷
                        // 对于视频，典型RTP包大小为1000-1500字节
                        let min_frame_len = (rtp_header_len + 1) as usize;
                        let estimate_len = std::cmp::min(src.len(), 2000); // 最大2KB估算

                        if src.len() >= min_frame_len {
                            let frame_data = src.split_to(estimate_len);
                            debug!(
                                "[Jt808Codec] Extracted RTP frame: {} bytes, version={}, pt={}, seq={}, marker={}",
                                frame_data.len(), rtp_version, payload_type, seq_num, has_marker
                            );
                            return Ok(Some(frame_data.to_vec()));
                        }
                    }
                }
            }

            // 不是RTP包：保留数据等待更多（可能是部分JT1078头）
            if src.len() < 4 {
                return Ok(None);
            }
            // 数据既不是JT1078也不含0x7E也不是RTP，丢弃第一个字节继续扫描
            debug!(
                "[Jt808Codec] Unknown data (no 0x7E, not JT1078, not RTP): {:02x?}, advancing 1 byte",
                &src[..std::cmp::min(src.len(), 16)]
            );
            src.advance(1);
            return Ok(None);
        }

        // [关键修复] JT808 最短合法帧 = 心跳(空消息体): 7E + 消息头12B + 校验1B + 7E = 15 字节
        // 原阈值 16 导致 15B 心跳帧永远无法解码，堆积在缓冲区直到下一帧到达才被顺带解出：
        // 心跳应答滞后一帧(实测 30s+ 静默无应答)，真实终端判定链路死亡断线重连 → 车辆全离线
        if src.len() < 15 {
            return Ok(None);
        }

        // 从位置1开始查找下一个0x7E作为结束标记
        let mut end_pos = None;
        for i in 1..src.len() {
            if src[i] == 0x7E {
                end_pos = Some(i);
                break;
            }
        }

        let end_pos = match end_pos {
            Some(p) => p,
            None => {
                // [失步恢复] 无闭合 0x7E 时，若后方存在 JT1078 magic，
                // 说明起始 0x7E 是视频载荷噪声，立即重同步到 magic，
                // 否则 decode 持续返回 None 导致缓冲区无限堆积（实测堆积58MB+）
                if let Some(m) = find_subsequence(&src[1..], &JT1078_MAGIC) {
                    let abs = m + 1;
                    debug!(
                        "[Jt808Codec] No closing 0x7E but JT1078 magic at +{}, resyncing (buf={} bytes)",
                        abs,
                        src.len()
                    );
                    src.advance(abs);
                } else if src.len() > 8192 {
                    // JT808 帧最长约 1KB，0x7E 起始后 8KB 仍无闭合标识必为视频载荷垃圾
                    debug!(
                        "[Jt808Codec] 0x7E start with {} bytes buffered, no closing 0x7E/magic, dropping start byte",
                        src.len()
                    );
                    src.advance(1);
                }
                return Ok(None);
            },
        };

        // [失步恢复] 若 0x7E…0x7E 区间内部存在 JT1078 magic，
        // 说明起始 0x7E 是视频载荷中的噪声字节，不能按 JT808 帧切（会吞掉视频帧）
        // 重同步到 magic 位置，交由 JT1078 路径处理
        if let Some(m) = find_subsequence(&src[1..end_pos], &JT1078_MAGIC) {
            let abs = m + 1;
            debug!(
                "[Jt808Codec] JT1078 magic inside 0x7E region (at +{}), resyncing instead of emitting garbage JT808 frame",
                abs
            );
            src.advance(abs);
            return Ok(None);
        }

        // [最大帧长保护] 拒绝超大帧，防止恶意数据触发 OOM
        if end_pos + 1 > self.max_frame_length {
            warn!(
                "[Jt808Codec] JT808 frame too large: {} bytes (max={}), rejecting",
                end_pos + 1,
                self.max_frame_length
            );
            src.advance(end_pos + 1);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("JT808 frame too large: {}", end_pos + 1),
            ));
        }

        // [静默丢弃] 快速校验和预过滤：若 0x7E…0x7E 候选帧校验和不匹配，
        // 说明是视频载荷噪声，直接丢弃避免产生 ChecksumError 垃圾日志
        let candidate = &src[..end_pos + 1];
        let is_valid_jt808 = match crate::protocols::jt808::version::unescape(candidate) {
            Ok(unescaped) if unescaped.len() >= 3 => {
                let checksum_idx = unescaped.len() - 2;
                crate::protocols::jt808::version::verify_checksum(
                    &unescaped[1..checksum_idx],
                    unescaped[checksum_idx],
                )
            },
            _ => false,
        };
        // [静默丢弃→警告] 校验和不匹配仍允许帧通过，交由下游JT808Parser二次验证。
        // 之前此处静默丢弃导致大量合法JT808帧(如GPS位置上报)被吞掉，终端GPS数据无法入库。
        if !is_valid_jt808 {
            warn!(
                "[Jt808Codec] Checksum mismatch on {}-byte candidate (first 20: {:02x?}), allowing frame through for downstream validation",
                candidate.len(),
                &candidate[..std::cmp::min(20, candidate.len())]
            );
            // 不再提前 return，让帧继续走下游处理
        }

        if end_pos < 14 {
            warn!(
                "[Jt808Codec] Frame too short: {} bytes, skipping",
                end_pos + 1
            );
            src.advance(end_pos + 1);
            return Ok(None);
        }

        let frame_data = src.split_to(end_pos + 1);
        debug!(
            "[Jt808Codec] Extracted JT808 frame: {} bytes",
            frame_data.len()
        );

        Ok(Some(frame_data.to_vec()))
    }
}

/// JT1078 视频帧解码器（TCP传输模式）
///
/// JT1078帧格式（32字节固定头部）:
/// ```text
/// 字节0-3:   起始标识符 "01cd" (0x30316364)
/// 字节4:     数据类型(V字段)
/// 字节5:     逻辑通道号
/// 字节6-7:   帧属性
/// 字节8-11:  时间戳
/// 字节12:    上次I帧间隔
/// 字节13-14: 上次I帧序号
/// 字节15-16: 当前帧序号
/// 字节17+:   视频数据负载
/// ```
pub struct Jt1078TcpCodec {
    /// 最大帧长度
    max_frame_length: usize,
}

impl Default for Jt1078TcpCodec {
    fn default() -> Self {
        Self::new()
    }
}

impl Jt1078TcpCodec {
    /// 创建新的JT1078解码器
    pub fn new() -> Self {
        Self {
            max_frame_length: 5 * 1024 * 1024, // 5MB（视频帧可能较大）
        }
    }

    /// 创建自定义最大帧长度的解码器
    pub fn with_max_length(max_length: usize) -> Self {
        Self {
            max_frame_length: max_length,
        }
    }
}

impl Decoder for Jt1078TcpCodec {
    type Item = Jt1078FrameData;
    type Error = io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        // JT1078最小帧长：32字节头部 + 1字节数据
        const MIN_FRAME_SIZE: usize = 33;

        if src.len() < MIN_FRAME_SIZE {
            return Ok(None);
        }

        // 检查起始标识符
        if src[0..4] != [0x30, 0x31, 0x63, 0x64] {
            // 不是有效的JT1078帧，尝试跳过无效数据
            if let Some(pos) = src.iter().position(|&b| b == 0x30) {
                src.advance(pos);
            } else {
                src.clear();
            }
            return Ok(None);
        }

        // 读取帧头（32字节）
        let _start_flag = u32::from_be_bytes([src[0], src[1], src[2], src[3]]);
        let data_type = src[4];
        let channel_id = src[5] & 0x1F; // 低5位为通道号
        let frame_property = u16::from_be_bytes([src[6], src[7]]);

        // 从帧属性中提取包体长度（如果可用）
        let body_len_field = frame_property as usize;

        // 计算实际帧长度：32字节头 + 剩余数据
        let _actual_payload_len = src.len().saturating_sub(32);

        // 如果帧属性中有长度信息，使用它来验证
        let expected_total = if body_len_field > 0 {
            32 + body_len_field
        } else {
            // 无长度字段，假设当前缓冲区就是完整帧
            src.len()
        };

        // 安全性检查
        if expected_total > self.max_frame_length {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("JT1078 frame too large: {}", expected_total),
            ));
        }

        // 检查是否已收到完整帧
        if src.len() < expected_total {
            return Ok(None);
        }

        // 零拷贝提取完整帧
        let frame_bytes = src.split_to(expected_total);

        // 解析载荷
        let payload = frame_bytes[32..].to_vec();

        let frame_data = Jt1078FrameData {
            terminal_no: String::new(), // 需要外部映射
            channel_id,
            data_type: VideoDataType::from(data_type),
            // 注意：split_to 后 src 已是剩余缓冲区，必须从 frame_bytes 读取帧头字段
            sequence: u16::from_be_bytes([frame_bytes[15], frame_bytes[16]]),
            timestamp: u32::from_be_bytes([
                frame_bytes[8],
                frame_bytes[9],
                frame_bytes[10],
                frame_bytes[11],
            ]),
            is_keyframe: matches!(VideoDataType::from(data_type), VideoDataType::IFrame),
            payload: bytes::Bytes::from(payload),
            raw_size: frame_bytes.len(),
        };

        debug!(
            "[Jt1078TcpCodec] Decoded frame: ch={}, type={:?}, payload={}bytes",
            frame_data.channel_id,
            frame_data.data_type,
            frame_data.payload.len()
        );

        Ok(Some(frame_data))
    }
}

/// 解码后的JT1078视频帧数据
#[derive(Debug, Clone)]
pub struct Jt1078FrameData {
    /// 设备ID（需要外部通过IP→Phone映射填充）
    pub terminal_no: String,
    /// 逻辑通道号
    pub channel_id: u8,
    /// 数据类型
    pub data_type: VideoDataType,
    /// 序列号
    pub sequence: u16,
    /// 时间戳
    pub timestamp: u32,
    /// 是否为关键帧
    pub is_keyframe: bool,
    /// 视频数据载荷
    pub payload: bytes::Bytes,
    /// 原始帧大小（字节）
    pub raw_size: usize,
}

/// 视频数据类型（统一类型：以 protocols::jt1078::VideoDataType 为唯一真源）
pub use crate::protocols::jt1078::VideoDataType;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_jt808_codec_basic() {
        let mut codec = Jt808Codec::new();
        let mut buf = BytesMut::new();

        // 构造一个简单的JT808测试帧
        // 0x7E [header 16B] [body] [checksum] 0x7E
        let mut frame = vec![0x7E];
        frame.extend_from_slice(&[0x00, 0x10]); // 消息体属性：16字节
        frame.extend_from_slice(b"1234567890"); // 终端ID（10字节BCD）
        frame.extend_from_slice(&[0x00, 0x01]); // 消息流水号
        frame.extend_from_slice(&[0x00]); // 分包标志
        frame.extend_from_slice(&vec![0xAAu8; 16]); // 消息体（16字节）
        frame.push(0xAB); // 校验码（模拟值）
        frame.push(0x7E); // 结束标识

        buf.extend_from_slice(&frame);

        let decoded = codec.decode(&mut buf).unwrap();

        assert!(decoded.is_some(), "Should decode a complete JT808 frame");
        let frame_data = decoded.unwrap();
        // codec 返回含起始/结束 0x7E 的完整帧: 1 + 2 + 10 + 2 + 1 + 16 + 1 + 1 = 34
        assert_eq!(frame_data.len(), 34);

        println!("✅ JT808 codec basic test passed");
    }

    /// [回归] 15 字节心跳帧（空消息体）必须立即解码
    /// 修复前: src.len() < 16 阈值导致心跳帧卡死缓冲区，应答滞后一帧
    #[tokio::test]
    async fn test_jt808_heartbeat_min_frame_15_bytes() {
        let mut codec = Jt808Codec::new();
        let mut buf = BytesMut::new();

        // 心跳 0x0002 空体帧: 7E + msgid(2)+attr(2)+phone(6)+seq(2) + XOR + 7E = 15B
        let payload: Vec<u8> = vec![
            0x00, 0x02, // 消息ID 0x0002
            0x00, 0x00, // 属性: 体长 0
            0x09, 0x99, 0x99, 0x99, 0x99, 0x99, // SIM BCD
            0x00, 0x01, // 流水号
        ];
        let cs = payload.iter().fold(0u8, |a, &b| a ^ b);
        let mut frame = vec![0x7E];
        frame.extend_from_slice(&payload);
        frame.push(cs);
        frame.push(0x7E);
        assert_eq!(frame.len(), 15);

        buf.extend_from_slice(&frame);
        let decoded = codec.decode(&mut buf).unwrap();
        assert!(
            decoded.is_some(),
            "15-byte heartbeat frame must decode immediately"
        );
        assert_eq!(decoded.unwrap().len(), 15);
        assert!(buf.is_empty());

        println!("✅ JT808 heartbeat min-frame test passed");
    }

    #[test]
    fn test_jt1078_tcp_codec() {
        let mut codec = Jt1078TcpCodec::new();
        let mut buf = BytesMut::new();

        // 构造JT1078测试帧（32字节固定头 + 1字节载荷 = 33字节最小帧）
        let mut frame = vec![0x30, 0x31, 0x63, 0x64]; // 起始标识
        frame.push(0x00); // 数据类型：I帧
        frame.push(0x01); // 通道1
        frame.extend_from_slice(&[0x00, 0x01]); // 帧属性：包体长度=1
        frame.extend_from_slice(&[0x00, 0x00, 0x03, 0xE8]); // 时间戳=1000
        frame.extend_from_slice(&[0x00]); // 上次I帧间隔
        frame.extend_from_slice(&[0x00, 0x00]); // 上次I帧序号
        frame.extend_from_slice(&[0x00, 0x01]); // 当前帧序号=1
        frame.extend_from_slice(&[0u8; 15]); // 填充至32字节帧头
        frame.push(0xFF); // 1字节数据载荷

        buf.extend_from_slice(&frame);

        let decoded = codec.decode(&mut buf).unwrap();

        assert!(decoded.is_some());
        let jt1078_frame = decoded.unwrap();
        assert_eq!(jt1078_frame.channel_id, 1);
        assert_eq!(jt1078_frame.data_type, VideoDataType::IFrame);
        assert!(jt1078_frame.is_keyframe);
        assert_eq!(jt1078_frame.sequence, 1);
        assert_eq!(jt1078_frame.timestamp, 1000);
        assert_eq!(jt1078_frame.payload.len(), 1);

        println!("✅ JT1078 TCP codec test passed");
    }

    #[test]
    fn test_max_length_protection() {
        let mut codec = Jt808Codec::with_max_length(100); // 添加 mut 修饰符
        let mut buf = BytesMut::new();

        // 构造一个超大的假帧
        let mut frame = vec![0x7E];
        frame.extend_from_slice(&[0xFF, 0xFF]); // 消息体属性：超过最大长度
        frame.extend_from_slice(&vec![0u8; 200]); // 大量数据
        frame.push(0x00); // 校验码
        frame.push(0x7E);

        buf.extend_from_slice(&frame);

        let result = codec.decode(&mut buf);

        assert!(result.is_err(), "Should reject oversized frames");

        println!("✅ Max length protection test passed");
    }
}
