//! / GCC 拥塞控制与自适应码率模块（Phase 3.3 合并）
//!
//! 合并自：adaptive_bitrate.rs + gcc_congestion.rs + gcc_adaptive.rs
//!
//! # 章节结构
//! 1. **自适应码率** (Adaptive Bitrate) — 根据网络质量动态调整编码参数
//! 2. **GCC 拥塞控制** (GCC Congestion) — TWCC反馈 + AIMD算法 + 卡尔曼滤波
//! 3. **GCC 自适应丢帧** (GCC Adaptive Drop) — P/B帧优先丢弃 + 0x9105联动

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

// ============================================================
// Section 1: 自适应码率 (原 adaptive_bitrate.rs)
// ============================================================

/// 网络质量等级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkQuality {
    /// 优秀（>5Mbps，延迟<100ms）
    Excellent,
    /// 良好（2-5Mbps，延迟100-200ms）
    Good,
    /// 一般（1-2Mbps，延迟200-400ms）
    Fair,
    /// 较差（0.5-1Mbps，延迟400-800ms）
    Poor,
    /// 极差（<0.5Mbps，延迟>800ms）
    VeryPoor,
}

impl NetworkQuality {
    /// 获取推荐码率（kbps）
    pub fn recommended_bitrate(&self) -> u32 {
        match self {
            NetworkQuality::Excellent => 4096,
            NetworkQuality::Good => 2048,
            NetworkQuality::Fair => 1024,
            NetworkQuality::Poor => 512,
            NetworkQuality::VeryPoor => 256,
        }
    }

    /// 获取推荐帧率
    pub fn recommended_framerate(&self) -> u8 {
        match self {
            NetworkQuality::Excellent => 30,
            NetworkQuality::Good => 25,
            NetworkQuality::Fair => 20,
            NetworkQuality::Poor => 15,
            NetworkQuality::VeryPoor => 10,
        }
    }

    /// 获取推荐GOP（关键帧间隔，帧数）
    pub fn recommended_gop(&self) -> u16 {
        match self {
            NetworkQuality::Excellent => 60,
            NetworkQuality::Good => 50,
            NetworkQuality::Fair => 40,
            NetworkQuality::Poor => 30,
            NetworkQuality::VeryPoor => 20,
        }
    }

    /// 获取推荐缓冲区大小（毫秒）
    pub fn recommended_buffer_ms(&self) -> u32 {
        match self {
            NetworkQuality::Excellent => 1000,
            NetworkQuality::Good => 2000,
            NetworkQuality::Fair => 3000,
            NetworkQuality::Poor => 4000,
            NetworkQuality::VeryPoor => 5000,
        }
    }
}

/// 网络测量数据
#[derive(Debug, Clone)]
pub struct NetworkMeasurement {
    /// 测量时间
    pub timestamp: Instant,
    /// 带宽估计（Mbps）
    pub bandwidth_mbps: f64,
    /// 延迟（毫秒）
    pub latency_ms: f64,
    /// 丢包率（百分比）
    pub packet_loss_rate: f64,
    /// 抖动（毫秒）
    pub jitter_ms: f64,
}

/// 码率配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BitrateConfig {
    /// 当前码率（kbps）
    pub current_bitrate: u32,
    /// 最小码率（kbps）
    pub min_bitrate: u32,
    /// 最大码率（kbps）
    pub max_bitrate: u32,
    /// 当前帧率
    pub current_framerate: u8,
    /// 当前GOP
    pub current_gop: u16,
    /// 当前缓冲区大小（毫秒）
    pub buffer_size_ms: u32,
}

impl Default for BitrateConfig {
    fn default() -> Self {
        Self {
            current_bitrate: 2048,
            min_bitrate: 256,
            max_bitrate: 4096,
            current_framerate: 25,
            current_gop: 50,
            buffer_size_ms: 3000,
        }
    }
}

/// 码率调整事件
#[derive(Debug, Clone, Serialize)]
pub struct BitrateAdjustmentEvent {
    /// 事件时间
    pub timestamp: String,
    /// 调整原因
    pub reason: String,
    /// 旧码率
    pub old_bitrate: u32,
    /// 新码率
    pub new_bitrate: u32,
    /// 网络质量
    pub network_quality: NetworkQuality,
}

/// 动态码率调整器
/// 根据网络质量自动调整视频编码参数
pub struct AdaptiveBitrateController {
    /// 网络测量历史（保留最近20个样本）
    measurements: Arc<RwLock<VecDeque<NetworkMeasurement>>>,
    /// 当前码率配置
    config: Arc<RwLock<BitrateConfig>>,
    /// 调整历史
    adjustment_history: Arc<RwLock<Vec<BitrateAdjustmentEvent>>>,
    /// 最后调整时间
    last_adjustment: Arc<RwLock<Instant>>,
    /// 调整间隔（防止频繁调整）
    min_adjust_interval: Duration,
    /// 流ID
    stream_id: String,
}

impl AdaptiveBitrateController {
    /// 创建新的动态码率调整器
    pub fn new(stream_id: String, min_adjust_interval: Duration) -> Self {
        Self {
            measurements: Arc::new(RwLock::new(VecDeque::with_capacity(20))),
            config: Arc::new(RwLock::new(BitrateConfig::default())),
            adjustment_history: Arc::new(RwLock::new(Vec::new())),
            last_adjustment: Arc::new(RwLock::new(Instant::now())),
            min_adjust_interval,
            stream_id,
        }
    }

    /// 记录网络测量数据
    pub async fn record_measurement(&self, measurement: NetworkMeasurement) {
        let mut measurements = self.measurements.write().await;
        let bandwidth = measurement.bandwidth_mbps;
        let latency = measurement.latency_ms;
        measurements.push_back(measurement);

        // 保留最近20个样本
        if measurements.len() > 20 {
            measurements.pop_front();
        }

        debug!(
            "Recorded network measurement for stream {}: bandwidth={:.2}Mbps, latency={:.0}ms",
            self.stream_id, bandwidth, latency
        );

        // 尝试调整码率
        let _ = self.adjust_bitrate().await;
    }

    /// 评估网络质量
    async fn evaluate_network_quality(&self) -> NetworkQuality {
        let measurements = self.measurements.read().await;
        if measurements.is_empty() {
            return NetworkQuality::Good; // 默认良好
        }

        // 计算平均值
        let avg_bandwidth: f64 =
            measurements.iter().map(|m| m.bandwidth_mbps).sum::<f64>() / measurements.len() as f64;
        let avg_latency: f64 =
            measurements.iter().map(|m| m.latency_ms).sum::<f64>() / measurements.len() as f64;
        let avg_packet_loss: f64 = measurements.iter().map(|m| m.packet_loss_rate).sum::<f64>()
            / measurements.len() as f64;

        // 综合评估网络质量
        if avg_bandwidth > 5.0 && avg_latency < 100.0 && avg_packet_loss < 1.0 {
            NetworkQuality::Excellent
        } else if avg_bandwidth > 2.0 && avg_latency < 200.0 && avg_packet_loss < 3.0 {
            NetworkQuality::Good
        } else if avg_bandwidth > 1.0 && avg_latency < 400.0 && avg_packet_loss < 5.0 {
            NetworkQuality::Fair
        } else if avg_bandwidth > 0.5 && avg_latency < 800.0 && avg_packet_loss < 10.0 {
            NetworkQuality::Poor
        } else {
            NetworkQuality::VeryPoor
        }
    }

    /// 执行码率调整
    pub async fn adjust_bitrate(&self) -> Option<BitrateAdjustmentEvent> {
        let now = Instant::now();
        let last_adjustment = *self.last_adjustment.read().await;

        // 检查是否满足调整间隔要求
        if now.duration_since(last_adjustment) < self.min_adjust_interval {
            return None;
        }

        let quality = self.evaluate_network_quality().await;
        let mut config = self.config.write().await;

        let recommended_bitrate = quality.recommended_bitrate();
        let recommended_framerate = quality.recommended_framerate();
        let recommended_gop = quality.recommended_gop();
        let recommended_buffer = quality.recommended_buffer_ms();

        // 检查是否需要调整
        let needs_adjustment = (config.current_bitrate as i32 - recommended_bitrate as i32).abs()
            > 256
            || config.current_framerate != recommended_framerate
            || config.current_gop != recommended_gop;

        if needs_adjustment {
            let old_bitrate = config.current_bitrate;

            // 限制在最小和最大码率范围内
            config.current_bitrate = recommended_bitrate
                .max(config.min_bitrate)
                .min(config.max_bitrate);
            config.current_framerate = recommended_framerate;
            config.current_gop = recommended_gop;
            config.buffer_size_ms = recommended_buffer;

            let event = BitrateAdjustmentEvent {
                timestamp: chrono::Utc::now().to_rfc3339(),
                reason: format!("Network quality: {:?}", quality),
                old_bitrate,
                new_bitrate: config.current_bitrate,
                network_quality: quality,
            };

            // 记录调整历史
            let mut history = self.adjustment_history.write().await;
            history.push(event.clone());

            // 保留最近100条调整记录
            let len = history.len();
            if len > 100 {
                history.drain(0..len - 100);
            }

            let mut last_adjustment = self.last_adjustment.write().await;
            *last_adjustment = now;

            info!(
                "Bitrate adjusted for stream {}: {} -> {} kbps (quality: {:?})",
                self.stream_id, old_bitrate, config.current_bitrate, quality
            );

            Some(event)
        } else {
            None
        }
    }

    /// 获取当前码率配置
    pub async fn get_config(&self) -> BitrateConfig {
        self.config.read().await.clone()
    }

    /// 获取网络质量评估
    pub async fn get_network_quality(&self) -> NetworkQuality {
        self.evaluate_network_quality().await
    }

    /// 获取调整历史
    pub async fn get_adjustment_history(&self) -> Vec<BitrateAdjustmentEvent> {
        self.adjustment_history.read().await.clone()
    }

    /// 手动设置码率
    pub async fn set_bitrate(&self, bitrate: u32) {
        let mut config = self.config.write().await;
        config.current_bitrate = bitrate.max(config.min_bitrate).min(config.max_bitrate);

        info!(
            "Manual bitrate set for stream {}: {} kbps",
            self.stream_id, bitrate
        );
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> AdaptiveBitrateStats {
        let config = self.config.read().await;
        let history = self.adjustment_history.read().await;
        let quality = self.evaluate_network_quality().await;

        AdaptiveBitrateStats {
            stream_id: self.stream_id.clone(),
            current_bitrate: config.current_bitrate,
            min_bitrate: config.min_bitrate,
            max_bitrate: config.max_bitrate,
            current_framerate: config.current_framerate,
            current_gop: config.current_gop,
            network_quality: quality,
            total_adjustments: history.len(),
            last_adjustment_reason: history.last().map(|e| e.reason.clone()),
        }
    }
}

/// 动态码率统计信息
#[derive(Debug, Clone, Serialize)]
pub struct AdaptiveBitrateStats {
    /// 流ID
    pub stream_id: String,
    /// 当前码率
    pub current_bitrate: u32,
    /// 最小码率
    pub min_bitrate: u32,
    /// 最大码率
    pub max_bitrate: u32,
    /// 当前帧率
    pub current_framerate: u8,
    /// 当前GOP
    pub current_gop: u16,
    /// 网络质量
    pub network_quality: NetworkQuality,
    /// 总调整次数
    pub total_adjustments: usize,
    /// 最后调整原因
    pub last_adjustment_reason: Option<String>,
}

/// 创建动态码率调整器（便捷函数）
pub fn create_bitrate_controller(stream_id: String) -> Arc<AdaptiveBitrateController> {
    Arc::new(AdaptiveBitrateController::new(
        stream_id,
        Duration::from_secs(30), // 最小30秒调整一次
    ))
}

// ============================================================
// Section 2: GCC 拥塞控制 (原 gcc_congestion.rs)
// ============================================================

const DEFAULT_START_BITRATE_BPS: u64 = 300_000;
const MIN_BITRATE_BPS: u64 = 30_000;
const MAX_BITRATE_BPS: u64 = 20_000_000;
const QUEUING_DELAY_THRESHOLD_MS: f64 = 50.0;

#[derive(Debug)]
pub struct TwccFeedbackPacket {
    pub base_seq: u16,
    pub reference_timestamp: u32,
    pub feedback_seq: u8,
    pub packet_status_vector: Vec<TwccPacketStatus>,
}

#[derive(Debug, Clone, Copy)]
pub struct TwccPacketStatus {
    pub sequence_delta: u16,
    pub received_timestamp_us: i64,
    pub size_bytes: u16,
}

/// RTCP RTPFB 载荷类型（RFC 4585，TWCC 反馈承载于此）
pub const RTCP_RTPFB_PT: u8 = 205;
/// TWCC 反馈消息 FMT（draft-holmer-rmcat-transport-wide-cc）
pub const TWCC_FMT: u8 = 15;

impl TwccFeedbackPacket {
    /// 编码为 RTCP PSFB 包（PT=205, FMT=15），实现 TWCC 与 RTCP 融合传输
    ///
    /// 布局：固定头(4) + sender_ssrc(4) + media_ssrc(4)
    ///       + base_seq(2) + status_count(2) + reference_time(3, 64ms 单位) + feedback_seq(1)
    ///       + N × {sequence_delta(2) + received_timestamp_us(4) + size_bytes(2)}
    pub fn encode_to_rtcp(&self, sender_ssrc: u32, media_ssrc: u32) -> Vec<u8> {
        let status_count = self.packet_status_vector.len();
        let payload_len = 16 + status_count * 8;
        let mut out = Vec::with_capacity(4 + payload_len);
        // V=2, P=0, FMT=15
        out.push(0x80 | TWCC_FMT);
        out.push(RTCP_RTPFB_PT);
        // length = 总字数 - 1 = 载荷字数
        let words = (payload_len / 4) as u16;
        out.extend_from_slice(&words.to_be_bytes());
        out.extend_from_slice(&sender_ssrc.to_be_bytes());
        out.extend_from_slice(&media_ssrc.to_be_bytes());
        out.extend_from_slice(&self.base_seq.to_be_bytes());
        out.extend_from_slice(&(status_count as u16).to_be_bytes());
        // reference_time：24-bit（64ms 单位）
        let rt = self.reference_timestamp & 0x00FF_FFFF;
        out.push((rt >> 16) as u8);
        out.push((rt >> 8) as u8);
        out.push(rt as u8);
        out.push(self.feedback_seq);
        for status in &self.packet_status_vector {
            out.extend_from_slice(&status.sequence_delta.to_be_bytes());
            out.extend_from_slice(&(status.received_timestamp_us as i32).to_be_bytes());
            out.extend_from_slice(&status.size_bytes.to_be_bytes());
        }
        out
    }

    /// 从 RTCP PSFB 包解码 TWCC 反馈（返回 (sender_ssrc, media_ssrc, 反馈包)）
    pub fn decode_from_rtcp(data: &[u8]) -> Option<(u32, u32, Self)> {
        if data.len() < 4 + 16 {
            return None;
        }
        if data[0] & 0x1F != TWCC_FMT || data[1] != RTCP_RTPFB_PT {
            return None;
        }
        let payload_len = (u16::from_be_bytes([data[2], data[3]]) as usize) * 4;
        if 4 + payload_len > data.len() || payload_len < 16 {
            return None;
        }
        let p = &data[4..];
        let sender_ssrc = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
        let media_ssrc = u32::from_be_bytes([p[4], p[5], p[6], p[7]]);
        let base_seq = u16::from_be_bytes([p[8], p[9]]);
        let status_count = u16::from_be_bytes([p[10], p[11]]) as usize;
        let reference_timestamp = ((p[12] as u32) << 16) | ((p[13] as u32) << 8) | (p[14] as u32);
        let feedback_seq = p[15];
        if payload_len != 16 + status_count * 8 {
            return None;
        }
        let mut packet_status_vector = Vec::with_capacity(status_count);
        let mut offset = 16;
        for _ in 0..status_count {
            let sequence_delta = u16::from_be_bytes([p[offset], p[offset + 1]]);
            let ts = i32::from_be_bytes([
                p[offset + 2],
                p[offset + 3],
                p[offset + 4],
                p[offset + 5],
            ]);
            let size_bytes = u16::from_be_bytes([p[offset + 6], p[offset + 7]]);
            packet_status_vector.push(TwccPacketStatus {
                sequence_delta,
                received_timestamp_us: ts as i64,
                size_bytes,
            });
            offset += 8;
        }
        Some((
            sender_ssrc,
            media_ssrc,
            Self {
                base_seq,
                reference_timestamp,
                feedback_seq,
                packet_status_vector,
            },
        ))
    }
}

struct SentPacketInfo {
    sent_time: Instant,
}

#[derive(Debug, Clone)]
pub struct GccConfig {
    pub start_bitrate_bps: u64,
    pub min_bitrate_bps: u64,
    pub max_bitrate_bps: u64,
    pub additive_increase_factor: f64,
    pub multiplicative_decrease_factor: f64,
    pub twcc_feedback_interval_ms: u64,
    pub queuing_delay_threshold_ms: f64,
}

impl Default for GccConfig {
    fn default() -> Self {
        Self {
            start_bitrate_bps: DEFAULT_START_BITRATE_BPS,
            min_bitrate_bps: MIN_BITRATE_BPS,
            max_bitrate_bps: MAX_BITRATE_BPS,
            additive_increase_factor: 0.04,
            multiplicative_decrease_factor: 0.85,
            twcc_feedback_interval_ms: 100,
            queuing_delay_threshold_ms: QUEUING_DELAY_THRESHOLD_MS,
        }
    }
}

#[derive(Debug, Clone)]
pub enum GccState {
    Startup,
    Steady,
    Congestion,
    Recovery,
}

/// 一维卡尔曼滤波过使用检测器（P3 替代中位数滤波）
#[derive(Debug)]
pub struct OveruseDetector {
    process_noise: f64,
    measurement_noise: f64,
    estimated_delay: f64,
    error_covariance: f64,
    update_count: u64,
}

impl Default for OveruseDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl OveruseDetector {
    pub fn new() -> Self {
        Self {
            process_noise: 0.01,
            measurement_noise: 0.1,
            estimated_delay: 0.0,
            error_covariance: 1.0,
            update_count: 0,
        }
    }
    pub fn update(&mut self, measurement: f64) -> f64 {
        let prior_est = self.estimated_delay;
        let prior_cov = self.error_covariance + self.process_noise;
        let kg = prior_cov / (prior_cov + self.measurement_noise);
        self.estimated_delay = prior_est + kg * (measurement - prior_est);
        self.error_covariance = (1.0 - kg) * prior_cov;
        self.update_count += 1;
        self.estimated_delay
    }
    pub fn get_estimated_delay(&self) -> f64 {
        self.estimated_delay
    }
}

pub struct GccController {
    config: GccConfig,
    state: GccState,
    current_bitrate_bps: u64,
    sent_packets: HashMap<u16, SentPacketInfo>,
    recent_queuing_delay_ms: VecDeque<f64>,
    overuse_detector: OveruseDetector,
    total_packets_sent: u64,
    total_packets_lost: u64,
    total_bytes_sent: u64,
    last_increase_time: Instant,
    last_twcc_receive_time: Option<Instant>,
}

impl GccController {
    pub fn new(config: GccConfig) -> Self {
        info!(
            "[GCC] Initialized with config: start={}bps",
            config.start_bitrate_bps
        );
        Self {
            config: config.clone(),
            state: GccState::Startup,
            current_bitrate_bps: config.start_bitrate_bps,
            sent_packets: HashMap::new(),
            recent_queuing_delay_ms: VecDeque::with_capacity(100),
            overuse_detector: OveruseDetector::new(),
            total_packets_sent: 0,
            total_packets_lost: 0,
            total_bytes_sent: 0,
            last_increase_time: Instant::now(),
            last_twcc_receive_time: None,
        }
    }
    pub fn with_default_config() -> Self {
        Self::new(GccConfig::default())
    }

    pub fn on_packet_sent(&mut self, sequence: u16, _timestamp: u32, size: usize, now: Instant) {
        self.sent_packets
            .insert(sequence, SentPacketInfo { sent_time: now });
        self.total_packets_sent += 1;
        self.total_bytes_sent += size as u64;
        if self.sent_packets.len() > 10000 {
            self.cleanup_old_packets(now);
        }
    }

    pub fn on_twcc_received(&mut self, feedback: &TwccFeedbackPacket) {
        self.last_twcc_receive_time = Some(Instant::now());
        let mut max_delay_ms = 0.0f64;
        let mut valid_samples = 0usize;

        for status in &feedback.packet_status_vector {
            let actual_seq = feedback.base_seq.wrapping_add(status.sequence_delta);
            if let Some(sent_info) = self.sent_packets.get(&actual_seq) {
                let delay_us =
                    status.received_timestamp_us - sent_info.sent_time.elapsed().as_micros() as i64;
                if delay_us > 0 && delay_us < 1_000_000 {
                    let delay_ms = delay_us as f64 / 1000.0;
                    if delay_ms > max_delay_ms {
                        max_delay_ms = delay_ms;
                    }
                    self.recent_queuing_delay_ms.push_back(delay_ms);
                    if self.recent_queuing_delay_ms.len() > 50 {
                        self.recent_queuing_delay_ms.pop_front();
                    }
                    valid_samples += 1;
                } else if delay_us < 0 {
                    // 乱序，忽略
                } else {
                    self.total_packets_lost += 1;
                }
            }
        }
        if valid_samples == 0 {
            return;
        }
        let avg_delay_ms = if !self.recent_queuing_delay_ms.is_empty() {
            let mut sorted: Vec<f64> = self.recent_queuing_delay_ms.iter().cloned().collect();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            sorted[sorted.len() / 2]
        } else {
            0.0
        };

        // 卡尔曼滤波平滑
        let filtered_delay = self.overuse_detector.update(avg_delay_ms);
        debug!(
            "[GCC] TWCC processed: {} packets, raw={}ms, filtered={}ms",
            valid_samples, avg_delay_ms, filtered_delay
        );

        if filtered_delay > self.config.queuing_delay_threshold_ms {
            self.handle_congestion(filtered_delay);
        } else {
            self.try_increase_rate();
        }
    }

    fn handle_congestion(&mut self, measured_delay_ms: f64) {
        match self.state {
            GccState::Startup | GccState::Steady | GccState::Recovery => {
                self.state = GccState::Congestion;
                let old_bitrate = self.current_bitrate_bps;
                self.current_bitrate_bps = (self.current_bitrate_bps as f64
                    * self.config.multiplicative_decrease_factor)
                    as u64;
                self.current_bitrate_bps =
                    std::cmp::max(self.current_bitrate_bps, self.config.min_bitrate_bps);
                warn!(
                    "[GCC] CONGESTION (delay={:.1}ms)! {}kbps → {}kbps",
                    measured_delay_ms,
                    old_bitrate / 1000,
                    self.current_bitrate_bps / 1000
                );
            },
            GccState::Congestion => {
                debug!("[GCC] Still congested");
            },
        }
    }

    fn try_increase_rate(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_increase_time) < Duration::from_millis(200) {
            return;
        }
        self.last_increase_time = now;
        let increase =
            (self.current_bitrate_bps as f64 * self.config.additive_increase_factor) as u64;
        self.current_bitrate_bps += increase;
        self.current_bitrate_bps =
            std::cmp::min(self.current_bitrate_bps, self.config.max_bitrate_bps);
        match self.state {
            GccState::Congestion => {
                self.state = GccState::Recovery;
                info!("[GCC] Recovery mode");
            },
            GccState::Recovery => {
                self.state = GccState::Steady;
            },
            _ => {},
        }
    }

    pub fn get_bitrate_bps(&self) -> u64 {
        self.current_bitrate_bps
    }
    pub fn get_state(&self) -> &GccState {
        &self.state
    }
    pub fn get_overuse_stats(&self) -> (f64, u64) {
        (
            self.overuse_detector.get_estimated_delay(),
            self.overuse_detector.update_count,
        )
    }

    fn cleanup_old_packets(&mut self, now: Instant) {
        let timeout = Duration::from_secs(10);
        let before = self.sent_packets.len();
        self.sent_packets
            .retain(|_, info| now.duration_since(info.sent_time) < timeout);
        debug!(
            "[GCC] Cleaned {} expired packets",
            before - self.sent_packets.len()
        );
    }
}

// ============================================================
// Section 3: GCC 自适应丢帧 (原 gcc_adaptive.rs)
// ============================================================

/// 丢帧控制器状态
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum DropLevel {
    #[default]
    /// 正常（不丢帧）
    Normal,
    /// 轻度拥塞（丢 B 帧）
    DropB,
    /// 中度拥塞（丢 P+B 帧）
    DropPB,
    /// 重度拥塞（丢非IDR帧 + 联动0x9105）
    DropNonKeyframe,
}

/// 丢帧策略控制器
pub struct FrameDropController {
    /// 当前丢帧级别
    drop_level: DropLevel,
    /// 当前视频码率（bps）
    video_bitrate: u64,
    /// 当前可用带宽（bps，由 GCC 提供）
    available_bandwidth: u64,
    /// 连续处于同一级别的时间
    level_duration: std::time::Duration,
    /// 上次级别变更时间
    last_level_change: std::time::Instant,
    /// 上次发送 0x9105 的时间（防刷屏）
    last_9105_sent: Option<std::time::Instant>,
    /// 0x9105 最小间隔（秒）
    jt808_cooldown_secs: u64,
    /// 累计丢弃的帧数
    total_dropped_frames: u64,
    /// 累计丢弃的 I 帧数（非IDR I帧）
    dropped_iframes: u64,
}

/// 丢帧决策结果
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DropDecision {
    /// 正常推送
    Send,
    /// 丢弃此帧
    Drop,
}

impl FrameDropController {
    /// 创建新的丢帧控制器
    pub fn new(video_bitrate: u64) -> Self {
        Self {
            drop_level: DropLevel::Normal,
            video_bitrate,
            available_bandwidth: video_bitrate,
            level_duration: std::time::Duration::ZERO,
            last_level_change: std::time::Instant::now(),
            last_9105_sent: None,
            jt808_cooldown_secs: 10, // 10秒内不重复发送
            total_dropped_frames: 0,
            dropped_iframes: 0,
        }
    }

    /// 更新可用带宽（由 GCC on_twcc_received 调用）
    pub fn update_bandwidth(&mut self, available_bps: u64) {
        let now = std::time::Instant::now();
        self.level_duration = now.duration_since(self.last_level_change);

        // 仅当带宽变化超过 10% 或过去超过 1 秒时重新计算级别
        let ratio = available_bps as f64 / self.video_bitrate.max(1) as f64;

        let new_level = if ratio > 1.2 {
            DropLevel::Normal
        } else if ratio > 0.8 {
            DropLevel::DropB
        } else if ratio > 0.5 {
            DropLevel::DropPB
        } else {
            DropLevel::DropNonKeyframe
        };

        if new_level != self.drop_level {
            info!(
                "[FrameDrop] Level change: {:?} → {:?} (bandwidth={}kbps, ratio={:.1})",
                self.drop_level,
                new_level,
                available_bps / 1000,
                ratio
            );
            self.drop_level = new_level;
            self.last_level_change = now;
        }

        self.available_bandwidth = available_bps;
    }

    /// 判断是否丢弃当前帧（由 MediaHub handle_packet 调用）
    pub fn should_drop(
        &mut self,
        is_keyframe: bool,
        is_pframe: bool,
        is_bframe: bool,
    ) -> DropDecision {
        match self.drop_level {
            DropLevel::Normal => DropDecision::Send,
            DropLevel::DropB => {
                if is_bframe {
                    self.total_dropped_frames += 1;
                    debug!(
                        "[FrameDrop] Drop B-frame (total dropped: {})",
                        self.total_dropped_frames
                    );
                    DropDecision::Drop
                } else {
                    DropDecision::Send
                }
            },
            DropLevel::DropPB => {
                if is_pframe || is_bframe {
                    self.total_dropped_frames += 1;
                    debug!(
                        "[FrameDrop] Drop P/B-frame (total dropped: {})",
                        self.total_dropped_frames
                    );
                    DropDecision::Drop
                } else {
                    DropDecision::Send // I帧永不丢
                }
            },
            DropLevel::DropNonKeyframe => {
                if is_keyframe {
                    DropDecision::Send
                } else {
                    self.total_dropped_frames += 1;
                    if !is_pframe && !is_bframe {
                        self.dropped_iframes += 1;
                    }
                    DropDecision::Drop
                }
            },
        }
    }

    /// 检查是否需要发送 JT808 0x9105（关键帧请求 / 降码率指令）
    pub fn need_jt808_9105(&mut self, terminal_no: &str) -> Option<String> {
        if self.drop_level != DropLevel::DropNonKeyframe {
            return None;
        }

        if let Some(last_time) = self.last_9105_sent {
            if last_time.elapsed().as_secs() < self.jt808_cooldown_secs {
                return None;
            }
        }

        if self.level_duration.as_secs() < 5 {
            return None;
        }

        self.last_9105_sent = Some(std::time::Instant::now());
        warn!(
            "[FrameDrop] Triggering JT808 0x9105 for terminal: {} (drop level={:?})",
            terminal_no, self.drop_level
        );

        Some(terminal_no.to_string())
    }

    /// 构建 JT808 0x9105 指令报文（关键帧请求 / 降码率）
    pub fn build_jt808_9105_command(
        terminal_no: &[u8; 10],
        channel: u8,
        server_ip: &str,
        server_port: u16,
        target_bitrate_bps: u64,
    ) -> Vec<u8> {
        let mut packet = Vec::with_capacity(32);
        packet.push(0x91);
        packet.push(0x05);
        let body_len: u16 = 4 + 2 + 1 + 1 + 1 + 4;
        packet.push((body_len >> 8) as u8);
        packet.push((body_len & 0xFF) as u8);
        packet.extend_from_slice(terminal_no);
        packet.push(0x00);
        packet.push(0x01);
        for octet in server_ip.split('.') {
            packet.push(octet.parse::<u8>().unwrap_or(0));
        }
        packet.push((server_port >> 8) as u8);
        packet.push((server_port & 0xFF) as u8);
        packet.push(channel);
        packet.push(0x00);
        packet.push(0x01);
        packet.push((target_bitrate_bps >> 24) as u8);
        packet.push((target_bitrate_bps >> 16) as u8);
        packet.push((target_bitrate_bps >> 8) as u8);
        packet.push((target_bitrate_bps & 0xFF) as u8);

        debug!(
            "[FrameDrop] Built 0x9105: {} bytes, target_bitrate={}kbps",
            packet.len(),
            target_bitrate_bps / 1000
        );
        packet
    }

    /// 获取统计信息
    pub fn get_stats(&self) -> FrameDropStats {
        FrameDropStats {
            drop_level: self.drop_level,
            total_dropped: self.total_dropped_frames,
            dropped_iframes: self.dropped_iframes,
            video_bitrate_bps: self.video_bitrate,
            available_bandwidth_bps: self.available_bandwidth,
            level_duration_secs: self.level_duration.as_secs(),
        }
    }
}

/// 丢帧统计信息
#[derive(Debug, Clone, Default)]
pub struct FrameDropStats {
    pub drop_level: DropLevel,
    pub total_dropped: u64,
    pub dropped_iframes: u64,
    pub video_bitrate_bps: u64,
    pub available_bandwidth_bps: u64,
    pub level_duration_secs: u64,
}

// ============================================================
// 单元测试
// ============================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_network_quality_bitrate() {
        assert_eq!(NetworkQuality::Excellent.recommended_bitrate(), 4096);
        assert_eq!(NetworkQuality::Good.recommended_bitrate(), 2048);
        assert_eq!(NetworkQuality::Fair.recommended_bitrate(), 1024);
        assert_eq!(NetworkQuality::Poor.recommended_bitrate(), 512);
        assert_eq!(NetworkQuality::VeryPoor.recommended_bitrate(), 256);
    }

    #[tokio::test]
    async fn test_bitrate_controller_creation() {
        let controller =
            AdaptiveBitrateController::new("test_stream".to_string(), Duration::from_secs(10));
        let config = controller.get_config().await;
        assert_eq!(config.current_bitrate, 2048);
    }

    #[test]
    fn test_gcc_initialization() {
        let gcc = GccController::with_default_config();
        assert_eq!(gcc.get_bitrate_bps(), DEFAULT_START_BITRATE_BPS);
    }

    #[test]
    fn test_congestion_detection() {
        let mut gcc = GccController::with_default_config();
        let initial = gcc.get_bitrate_bps();

        // 必须先注册已发送包，否则 TWCC 反馈按 seq 匹配不到发送时间，无有效样本直接返回
        let sent_at = Instant::now();
        for seq in 0..5u16 {
            gcc.on_packet_sent(seq, 0, 1200, sent_at);
        }

        let feedback = TwccFeedbackPacket {
            base_seq: 0,
            reference_timestamp: 90000,
            feedback_seq: 1,
            packet_status_vector: vec![
                TwccPacketStatus {
                    sequence_delta: 0,
                    received_timestamp_us: 80_000,
                    size_bytes: 1200
                };
                5
            ],
        };
        gcc.on_twcc_received(&feedback);
        assert!(
            gcc.get_bitrate_bps() < initial,
            "Bitrate should decrease during congestion"
        );
    }

    #[test]
    fn test_overuse_detector_convergence() {
        let mut detector = OveruseDetector::new();
        for _ in 0..50 {
            detector.update(10.0);
        }
        let est = detector.get_estimated_delay();
        assert!(
            (est - 10.0).abs() < 1.0,
            "Kalman filter should converge to 10ms, got {:.3}ms",
            est
        );
    }

    #[test]
    fn test_drop_normal_no_drop() {
        let mut controller = FrameDropController::new(1_000_000);
        controller.update_bandwidth(2_000_000);
        assert_eq!(
            controller.should_drop(true, false, false),
            DropDecision::Send
        );
        assert_eq!(
            controller.should_drop(false, true, false),
            DropDecision::Send
        );
        assert_eq!(
            controller.should_drop(false, false, true),
            DropDecision::Send
        );
    }

    #[test]
    fn test_drop_b_frames_only() {
        let mut controller = FrameDropController::new(1_000_000);
        controller.update_bandwidth(900_000);
        assert_eq!(
            controller.should_drop(true, false, false),
            DropDecision::Send
        );
        assert_eq!(
            controller.should_drop(false, true, false),
            DropDecision::Send
        );
        assert_eq!(
            controller.should_drop(false, false, true),
            DropDecision::Drop
        );
    }

    #[test]
    fn test_drop_non_keyframe_keeps_idr() {
        let mut controller = FrameDropController::new(1_000_000);
        controller.update_bandwidth(200_000);
        assert_eq!(
            controller.should_drop(true, false, false),
            DropDecision::Send
        );
        assert_eq!(
            controller.should_drop(false, true, false),
            DropDecision::Drop
        );
        let stats = controller.get_stats();
        assert_eq!(stats.total_dropped, 1);
    }

    #[test]
    fn test_need_9105_within_cooldown() {
        let mut controller = FrameDropController::new(1_000_000);
        controller.update_bandwidth(100_000);
        controller.level_duration = std::time::Duration::from_secs(6);
        let result = controller.need_jt808_9105("013212345678");
        assert!(result.is_some());
        let result2 = controller.need_jt808_9105("013212345678");
        assert!(result2.is_none());
    }

    #[test]
    fn test_build_9105_command() {
        let terminal: [u8; 10] = [0x01, 0x32, 0x12, 0x34, 0x56, 0x78, 0x90, 0x12, 0x34, 0x56];
        let packet = FrameDropController::build_jt808_9105_command(
            &terminal,
            1,
            "192.168.1.100",
            9202,
            500_000,
        );
        assert_eq!(packet[0], 0x91);
        assert_eq!(packet[1], 0x05);
        assert!(packet.len() > 20);
    }

    #[test]
    fn test_twcc_rtcp_roundtrip() {
        let feedback = TwccFeedbackPacket {
            base_seq: 1000,
            reference_timestamp: 0x00AB_CDEF,
            feedback_seq: 7,
            packet_status_vector: vec![
                TwccPacketStatus {
                    sequence_delta: 1,
                    received_timestamp_us: 123_456,
                    size_bytes: 1200,
                },
                TwccPacketStatus {
                    sequence_delta: 2,
                    received_timestamp_us: -500,
                    size_bytes: 800,
                },
            ],
        };
        let bytes = feedback.encode_to_rtcp(0xAAAA, 0xBBBB);
        // 首字节：V=2 + FMT=15
        assert_eq!(bytes[0], 0x80 | TWCC_FMT);
        assert_eq!(bytes[1], RTCP_RTPFB_PT);
        assert_eq!(bytes.len() % 4, 0);

        let (sender, media, decoded) = TwccFeedbackPacket::decode_from_rtcp(&bytes)
            .expect("decode TWCC RTCP");
        assert_eq!(sender, 0xAAAA);
        assert_eq!(media, 0xBBBB);
        assert_eq!(decoded.base_seq, feedback.base_seq);
        // reference_timestamp 只保留 24-bit
        assert_eq!(decoded.reference_timestamp, 0x00AB_CDEF);
        assert_eq!(decoded.feedback_seq, 7);
        assert_eq!(decoded.packet_status_vector.len(), 2);
        assert_eq!(decoded.packet_status_vector[1].received_timestamp_us, -500);
        assert_eq!(decoded.packet_status_vector[0].size_bytes, 1200);
    }

    #[test]
    fn test_twcc_rtcp_rejects_invalid() {
        let feedback = TwccFeedbackPacket {
            base_seq: 1,
            reference_timestamp: 2,
            feedback_seq: 3,
            packet_status_vector: vec![],
        };
        let mut bytes = feedback.encode_to_rtcp(1, 2);
        // 错误 PT
        let mut bad = bytes.clone();
        bad[1] = 200;
        assert!(TwccFeedbackPacket::decode_from_rtcp(&bad).is_none());
        // 错误 FMT
        let mut bad = bytes.clone();
        bad[0] = 0x81;
        assert!(TwccFeedbackPacket::decode_from_rtcp(&bad).is_none());
        // 截断
        bytes.truncate(8);
        assert!(TwccFeedbackPacket::decode_from_rtcp(&bytes).is_none());
    }
}
