//! / JT1078 UDP 数据报分片重组
//!
//! 基于《全栈Rust车载视频网关架构设计指南》2.2节设计
//!
//! # 问题背景
//! JT1078 UDP数据包可能因MTU限制(通常1500字节)被IP层分片：
//! - 单个视频帧可能被拆分为多个UDP数据包
//! - 网络传输可能导致乱序到达或丢包
//! - 必须在应用层实现完整的重组逻辑
//!
//! # 防御策略
//! - Start=1 首包到达时无条件清空旧缓冲区（防止拼接错误）
//! - 超时自动清理不完整缓冲区（防止内存泄漏）
//! - 最大缓冲区大小限制（防止恶意攻击导致OOM）

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

/// 全局 UdpReassembly 单例（用于所有 UDP 服务器的分片重组）
static GLOBAL_REASSEMBLY: std::sync::OnceLock<Arc<UdpReassembly>> = std::sync::OnceLock::new();

/// 分片重组配置
#[derive(Debug, Clone)]
pub struct ReassemblyConfig {
    /// 缓冲区超时时间（毫秒）- 超时后自动丢弃不完整帧
    pub buffer_timeout_ms: u64,
    /// 单流最大缓冲区大小（字节）- 防止OOM
    pub max_buffer_size_per_stream: usize,
    /// 全局最大缓冲区数量（防止单设备多通道攻击）
    pub max_buffers_global: usize,
    /// 清理间隔（毫秒）
    pub cleanup_interval_ms: u64,
}

impl Default for ReassemblyConfig {
    fn default() -> Self {
        Self {
            // ★ [P1-2 xiaoyu对齐] 分片缓冲超时 5s → 2s（UDP网络瞬断超过2s就不应再hold旧分帧，
            //   避免首屏卡顿。xiaoyu take_rtp_payload 遇到 FIRST 立即清空 buffer，不会永久hold。
            buffer_timeout_ms: 2000,
            max_buffer_size_per_stream: 4 * 1024 * 1024, // 4MB/流
            max_buffers_global: 10000,                   // 最多1万缓冲区
            // 清理间隔 10s → 2s（及时回收过期资源）
            cleanup_interval_ms: 2000,
        }
    }
}

/// 单个流的分片重组状态
#[derive(Debug)]
struct FragmentBuffer {
    /// 已接收的数据片段（按偏移量排序）
    fragments: Vec<Fragment>,
    /// 总期望长度（未知时为None）
    expected_total_len: Option<usize>,
    /// 当前已接收总字节数
    received_bytes: usize,
    /// 创建时间
    created_at: Instant,
    /// 最后活动时间
    last_activity: Instant,
    /// 流标识（用于日志）
    stream_key: String,
    /// 首包帧头（用于重组后添加完整帧头）
    frame_header: Option<Vec<u8>>,
}

/// 单个数据分片
#[derive(Debug, Clone)]
struct Fragment {
    /// 在完整帧中的偏移量
    offset: usize,
    /// 分片数据
    data: Vec<u8>,
}

impl FragmentBuffer {
    fn new(stream_key: String) -> Self {
        Self {
            fragments: Vec::new(),
            expected_total_len: None,
            received_bytes: 0,
            created_at: Instant::now(),
            last_activity: Instant::now(),
            stream_key,
            frame_header: None,
        }
    }

    /// 添加分片到缓冲区
    ///
    /// 返回值：
    /// - `Some(complete_frame)`: 帧组装完成
    /// - `None`: 还需要更多分片
    fn add_fragment(
        &mut self,
        offset: usize,
        data: Vec<u8>,
        total_len: Option<usize>,
    ) -> Option<Vec<u8>> {
        self.last_activity = Instant::now();

        // 更新期望长度
        if let Some(total) = total_len {
            self.expected_total_len = Some(total);
        }

        // 检查是否超过最大限制
        if self.received_bytes + data.len() > 4 * 1024 * 1024 {
            warn!(
                "[Reassembly] Buffer overflow on {}, dropping fragment (offset={}, len={})",
                self.stream_key,
                offset,
                data.len()
            );
            return None;
        }

        // 记录数据长度（在移动前）
        let data_len = data.len();

        // 添加分片（保持排序）
        let fragment = Fragment { offset, data };

        // 找到插入位置（按offset排序）
        let pos = self.fragments.iter().position(|f| f.offset >= offset);
        match pos {
            Some(idx) => self.fragments.insert(idx, fragment),
            None => self.fragments.push(fragment),
        }

        self.received_bytes += data_len;

        // 检查是否已收集完所有分片
        if let Some(total) = self.expected_total_len {
            if self.received_bytes >= total && !self.fragments.is_empty() {
                return self.assemble_frame();
            }
        }

        None
    }

    /// 组装完整帧
    fn assemble_frame(&mut self) -> Option<Vec<u8>> {
        if self.fragments.is_empty() {
            return None;
        }

        // 计算实际总长度
        let min_offset = self.fragments.iter().map(|f| f.offset).min().unwrap_or(0);
        let max_end = self
            .fragments
            .iter()
            .map(|f| f.offset + f.data.len())
            .max()
            .unwrap_or(0);
        let payload_size = max_end - min_offset;

        if payload_size == 0 {
            return None;
        }

        let mut payload = vec![0u8; payload_size];

        // 合并所有分片
        for frag in &self.fragments {
            let start = frag.offset - min_offset;
            if start + frag.data.len() <= payload.len() {
                payload[start..start + frag.data.len()].copy_from_slice(&frag.data);
            } else {
                warn!("[Reassembly] Fragment out of bounds on {}", self.stream_key);
            }
        }

        // [P0修复] 添加帧头，构建完整的JT1078帧
        // handle_jt1078_frame需要完整帧（含"01cd"起始标识）才能正确解析
        let mut full_frame = Vec::new();
        if let Some(ref header) = self.frame_header {
            full_frame.extend_from_slice(header);
        }
        full_frame.extend_from_slice(&payload);

        debug!(
            "[Reassembly] Frame assembled on {} ({} bytes total: {} header + {} payload from {} fragments)",
            self.stream_key,
            full_frame.len(),
            self.frame_header.as_ref().map(|h| h.len()).unwrap_or(0),
            payload.len(),
            self.fragments.len()
        );

        Some(full_frame)
    }

    /// 检查是否已过期
    fn is_expired(&self, timeout_ms: u64) -> bool {
        self.last_activity.elapsed().as_millis() as u64 > timeout_ms
    }

    /// 获取统计信息
    fn stats(&self) -> BufferStats {
        BufferStats {
            stream_key: self.stream_key.clone(),
            fragments_count: self.fragments.len(),
            received_bytes: self.received_bytes,
            expected_total: self.expected_total_len,
            age_ms: self.created_at.elapsed().as_millis() as u64,
            idle_ms: self.last_activity.elapsed().as_millis() as u64,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BufferStats {
    pub stream_key: String,
    pub fragments_count: usize,
    pub received_bytes: usize,
    pub expected_total: Option<usize>,
    pub age_ms: u64,
    pub idle_ms: u64,
}

/// JT1078 UDP 分片重组器
pub struct UdpReassembly {
    /// 所有活跃缓冲区: stream_key -> FragmentBuffer
    buffers: Arc<RwLock<HashMap<String, FragmentBuffer>>>,
    /// 每个流的累计字节偏移（用于分片组装时确定各分片在完整帧中的位置）
    stream_offsets: Arc<RwLock<HashMap<String, usize>>>,
    /// 配置
    config: ReassemblyConfig,
    /// 统计信息
    stats: Arc<RwLock<ReassemblyStats>>,
}

#[derive(Debug, Default, Clone)]
pub struct ReassemblyStats {
    /// 成功重组的帧数
    pub frames_assembled: u64,
    /// 接收的分片总数
    pub fragments_received: u64,
    /// 因超时丢弃的缓冲区数
    pub buffers_expired: u64,
    /// 因溢出丢弃的分片数
    pub fragments_dropped_overflow: u64,
    /// 当前活跃缓冲区数
    pub active_buffers: usize,
    /// 总内存占用（字节）
    pub memory_usage_bytes: usize,
}

impl UdpReassembly {
    /// 获取或初始化全局 UdpReassembly 单例
    pub fn global() -> Arc<UdpReassembly> {
        GLOBAL_REASSEMBLY
            .get_or_init(|| Arc::new(UdpReassembly::with_default_config()))
            .clone()
    }

    /// 创建新的重组器实例
    pub fn new(config: ReassemblyConfig) -> Self {
        Self {
            buffers: Arc::new(RwLock::new(HashMap::new())),
            stream_offsets: Arc::new(RwLock::new(HashMap::new())),
            config,
            stats: Arc::new(RwLock::new(ReassemblyStats::default())),
        }
    }

    /// 使用默认配置创建
    pub fn with_default_config() -> Self {
        Self::new(ReassemblyConfig::default())
    }

    /// 处理收到的UDP数据报
    ///
    /// # 参数
    /// - `stream_key`: 流标识（如 "13800000000_1"）
    /// - `data`: 原始UDP载荷（含JT1078帧头）
    /// - `is_start`: 是否为分包首帧（首包标志位）
    /// - `is_end`: 是否为分包末帧（尾包标志位）
    /// - `_seq_num`: 序列号 — JT1078-2016标准帧头（20字节）无专用序列号字段；
    ///   分包顺序由UDP到达顺序隐式保证（同一路径UDP保序），故不依赖外部序列号
    pub async fn process_datagram(
        &self,
        stream_key: &str,
        data: &[u8],
        is_start: bool,
        is_end: bool,
        _seq_num: u16,
    ) -> Option<Vec<u8>> {
        // 更新统计
        {
            let mut stats = self.stats.write().await;
            stats.fragments_received += 1;
        }

        // ── JT1078 帧头长度计算（非硬编码） ──
        // [国标合规] 统一帧头解析：国标 30B/26B/18B 优先，厂商 20B/17B 回退，
        // 使用帧头实际长度而非硬编码值，避免payload偏移错误导致帧数据错位
        let header_len = crate::protocols::jt1078::parse_wire_header(data)
            .map(|w| w.header_length)
            .unwrap_or_else(|| if data.len() >= 20 { 20 } else { 17 });
        let payload_start = header_len.min(data.len());
        let payload = data[payload_start..].to_vec();

        // 单包帧（无分包标记）：直接返回完整帧数据（含帧头）
        // [P0修复] 之前错误返回payload（去掉帧头），导致后续handle_jt1078_frame无法识别帧格式
        // handle_jt1078_frame需要完整帧（含"01cd"起始标识）才能正确解析
        // [v3修复] 移除 `data.len() <= 1500` 限制 — 单包帧无分包标志时不论大小都完整返回
        //           JT1078-2016 标准中帧大小由 frame_property 字段定义，与 MTU 无关
        // [弱网修复] 无标志数据报存在歧义：可能是单包帧，也可能是多分片帧的中间分片
        //           （JT1078 中间分片首/尾标志均为0）。若该流已有活跃重组缓冲区，
        //           则视为中间分片继续重组；否则按单包帧直接返回
        if !is_start && !is_end && !self.buffers.read().await.contains_key(stream_key) {
            debug!(
                "[Reassembly] Single-packet frame on {} ({} bytes total, {} bytes payload)",
                stream_key,
                data.len(),
                payload.len()
            );
            return Some(data.to_vec());
        }

        let mut buffers = self.buffers.write().await;

        // [核心防御] 首包到达时无条件清空旧缓冲区 + 重置累计偏移
        if is_start {
            // 保存首包帧头（用于重组后构建完整帧）
            let header_len = crate::protocols::jt1078::parse_wire_header(data)
                .map(|w| w.header_length)
                .unwrap_or_else(|| if data.len() >= 20 { 20 } else { 17 });
            let header = if data.len() >= header_len {
                Some(data[..header_len].to_vec())
            } else {
                None
            };

            if let Some(old_buffer) = buffers.remove(stream_key) {
                warn!(
                    "[Reassembly] Start packet received, clearing old buffer on {} (had {} bytes)",
                    stream_key, old_buffer.received_bytes
                );
                let mut stats = self.stats.write().await;
                stats.buffers_expired += 1;
            }

            // 获取或创建新缓冲区，保存帧头
            let new_buffer = buffers.entry(stream_key.to_string()).or_insert_with(|| {
                debug!("[Reassembly] Created new buffer for {}", stream_key);
                FragmentBuffer::new(stream_key.to_string())
            });
            new_buffer.frame_header = header;

            // 重置累计字节偏移（首包从0开始）
            {
                let mut offsets = self.stream_offsets.write().await;
                offsets.insert(stream_key.to_string(), 0);
            }
        }

        // 确定当前分片在完整帧中的偏移（不是header边界，是帧内payload位置）
        let fragment_offset = {
            let mut offsets = self.stream_offsets.write().await;
            let offset = offsets.get(stream_key).copied().unwrap_or(0);
            // 更新累计偏移：下一个分片从当前分片末尾开始
            offsets.insert(stream_key.to_string(), offset + payload.len());
            offset
        };

        // 获取或创建缓冲区
        let buffer = buffers.entry(stream_key.to_string()).or_insert_with(|| {
            debug!("[Reassembly] Created new buffer for {}", stream_key);
            FragmentBuffer::new(stream_key.to_string())
        });

        // 添加分片到缓冲区（使用正确的帧内偏移）
        // [P0修复] 末包到达时以累计偏移推导帧总长，触发组装；
        // 修复前恒传 None 导致 expected_total_len 无法设置，多分片帧永远无法重组
        let total_len = if is_end {
            Some(fragment_offset + payload.len())
        } else {
            None
        };
        let result = buffer.add_fragment(fragment_offset, payload, total_len);

        // 末包到达且组装成功时，清理资源
        if result.is_some() && is_end {
            {
                let mut stats = self.stats.write().await;
                stats.frames_assembled += 1;
            }
            buffers.remove(stream_key);
            {
                let mut offsets = self.stream_offsets.write().await;
                offsets.remove(stream_key);
            }
            debug!(
                "[Reassembly] Complete frame assembled and buffer removed for {}",
                stream_key
            );
        }

        drop(buffers);
        result
    }

    /// 从原始UDP数据解析JT1078分片信息
    ///
    /// 从 UDP 载荷提取流标识与分包标志（统一入口）
    ///
    /// [国标合规] 优先按 JT/T 1078-2016 国标帧头解析：
    /// - 通道号：字节14；SIM：字节8-13 BCD[6]
    /// - 分包标记：字节15低4位（0001=首包 0010=尾包 0011=中间包）
    /// - 包序号：字节6-7 WORD
    /// 国标严格校验不通过时回退厂商 20B 变体（字节5通道、字节7 bit4/bit3 首尾包）。
    pub fn parse_jt1078_header(data: &[u8]) -> Option<(String, bool, bool, u16)> {
        let wire = crate::protocols::jt1078::parse_wire_header(data)?;
        Some((wire.stream_key(), wire.is_start, wire.is_end, wire.sequence))
    }

    /// 强制清空指定流的缓冲区
    pub async fn force_clear(&self, stream_key: &str) -> Option<usize> {
        let mut buffers = self.buffers.write().await;
        let mut offsets = self.stream_offsets.write().await;
        offsets.remove(stream_key);
        buffers.remove(stream_key).map(|b| b.received_bytes)
    }

    /// 清理所有过期缓冲区
    pub async fn cleanup_expired(&self) -> CleanupResult {
        let mut result = CleanupResult::default();
        let timeout = self.config.buffer_timeout_ms;

        let mut buffers = self.buffers.write().await;

        let expired_keys: Vec<String> = buffers
            .iter()
            .filter(|(_, buffer)| buffer.is_expired(timeout))
            .map(|(key, _)| key.clone()) // 修复闭包语法: (key, _) 改为 |(key, _)|
            .collect();

        for key in expired_keys {
            if let Some(buffer) = buffers.remove(&key) {
                result.cleaned_buffers.push((key.clone(), buffer.stats()));
                result.total_bytes_freed += buffer.received_bytes;

                let mut stats = self.stats.write().await;
                stats.buffers_expired += 1;

                warn!(
                    "[Reassembly] Expired buffer cleaned: {} ({} bytes, age={}ms)",
                    key,
                    buffer.received_bytes,
                    buffer.created_at.elapsed().as_millis()
                );
            }
        }

        result.remaining_buffers = buffers.len();

        // 更新统计
        {
            let mut stats = self.stats.write().await;
            stats.active_buffers = buffers.len();
            stats.memory_usage_bytes = buffers.values().map(|b| b.received_bytes).sum();
        }

        result
    }

    /// 获取指定流的缓冲区状态
    pub async fn get_buffer_status(&self, stream_key: &str) -> Option<BufferStats> {
        let buffers = self.buffers.read().await;
        buffers.get(stream_key).map(|b| b.stats())
    }

    /// 获取全局统计信息
    pub async fn get_stats(&self) -> ReassemblyStats {
        let stats = self.stats.read().await;
        stats.clone()
    }

    /// 启动后台清理任务
    ///
    /// # P0 修复
    /// 新增 `shutdown` 参数，调用 `shutdown.store(true, ...)` 后循环退出。
    pub fn start_cleanup_task(
        reassembler: Arc<Self>,
        shutdown: Arc<AtomicBool>,
    ) -> tokio::task::JoinHandle<()> {
        let interval = reassembler.config.cleanup_interval_ms;

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(interval));

            loop {
                ticker.tick().await;

                // P0 修复: 检查 shutdown 信号
                if shutdown.load(Ordering::Relaxed) {
                    info!("[Reassembly-Cleanup] Shutdown signal received, stopping cleanup");
                    break;
                }

                match reassembler.cleanup_expired().await {
                    result if !result.cleaned_buffers.is_empty() => {
                        info!(
                            "[Reassembly-Cleanup] Cleaned {} expired buffers ({} remaining, freed {} bytes)",
                            result.cleaned_buffers.len(),
                            result.remaining_buffers,
                            result.total_bytes_freed
                        );
                    },
                    _ => {},
                }
            }
        })
    }
}

/// 清理结果
#[derive(Debug, Default, Clone)]
pub struct CleanupResult {
    /// 被清理的缓冲区列表：(stream_key, final_stats)
    pub cleaned_buffers: Vec<(String, BufferStats)>,
    /// 释放的总字节数
    pub total_bytes_freed: usize,
    /// 剩余活跃缓冲区数
    pub remaining_buffers: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_single_packet_frame() {
        let reassembler = UdpReassembly::with_default_config();
        let stream_key = "test_sim_1".to_string();

        // 创建一个小的未分包帧（50字节，含17字节头+33字节payload）
        let mut frame_data = vec![0u8; 50];
        frame_data[0..4].copy_from_slice(&[0x30, 0x31, 0x63, 0x64]); // JT1078起始标识

        // 处理单包帧（无分包标记）
        let result = reassembler
            .process_datagram(&stream_key, &frame_data, false, false, 0)
            .await;

        assert!(result.is_some());
        let complete_frame = result.unwrap();
        // [P0修复后] 单包帧返回完整帧（含帧头），handle_jt1078_frame 需要 "01cd" 起始标识
        assert_eq!(complete_frame.len(), 50);
        assert_eq!(&complete_frame[0..4], &[0x30, 0x31, 0x63, 0x64]);

        println!("✅ Single packet frame test passed");
    }

    #[tokio::test]
    async fn test_start_flag_clears_old_buffer() {
        let reassembler = UdpReassembly::with_default_config();
        let stream_key = "test_sim_3".to_string();

        // 发送第1片（Start=1）
        let mut pkt1 = vec![0u8; 517]; // 17字节头 + 500字节payload
        pkt1[0..4].copy_from_slice(&[0x30, 0x31, 0x63, 0x64]);
        pkt1[27] |= 0x80; // Start=1

        reassembler
            .process_datagram(&stream_key, &pkt1, true, false, 1)
            .await;

        // 确认缓冲区存在
        assert!(reassembler.get_buffer_status(&stream_key).await.is_some());

        // 发送新的Start包（模拟网络重传的新帧开始）
        let mut pkt_new = vec![0u8; 517];
        pkt_new[0..4].copy_from_slice(&[0x30, 0x31, 0x63, 0x64]);
        pkt_new[27] |= 0x80; // Start=1

        reassembler
            .process_datagram(&stream_key, &pkt_new, true, false, 10)
            .await;

        // 旧缓冲区应被清除（只包含新包的数据量）
        let status = reassembler.get_buffer_status(&stream_key).await.unwrap();
        assert!(status.received_bytes <= 500);

        println!("✅ Start flag clears old buffer test passed");
    }

    #[tokio::test]
    async fn test_cleanup_expired_buffers() {
        let config = ReassemblyConfig {
            buffer_timeout_ms: 100, // 100ms超时（测试用）
            ..Default::default()
        };
        let reassembler = UdpReassembly::new(config);
        let stream_key = "test_sim_4".to_string();

        // 创建一个不完整的帧
        let mut pkt = vec![0u8; 217]; // 17字节头 + 200字节payload
        pkt[0..4].copy_from_slice(&[0x30, 0x31, 0x63, 0x64]);
        pkt[27] |= 0x80; // Start=1

        reassembler
            .process_datagram(&stream_key, &pkt, true, false, 1)
            .await;

        assert!(reassembler.get_buffer_status(&stream_key).await.is_some());

        // 等待超时
        tokio::time::sleep(Duration::from_millis(150)).await;

        // 执行清理
        let result = reassembler.cleanup_expired().await;
        assert_eq!(result.cleaned_buffers.len(), 1);
        assert_eq!(result.remaining_buffers, 0);

        println!("✅ Expired buffer cleanup test passed");
    }
}
