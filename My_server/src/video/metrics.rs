//! / 视频网关 Prometheus 监控指标
//!
//! # 指标分类
//! - **接入层指标**: UDP/TCP 帧处理统计
//! - **媒体核心层指标**: MediaHub 流管理/GOP缓存
//! - **分发层指标**: WebSocket 订阅/帧推送
//! - **协议层指标**: JT1078/JT808 解析统计
//!
//! # 使用示例
//! ```ignore
//! use crate::video::metrics::VideoGatewayMetrics;
//!
//! // 初始化全局指标
//! let metrics = VideoGatewayMetrics::global();
//!
//! // 记录UDP帧接收
//! metrics.udp_frames_received.inc();
//!
//! // 记录GOP缓存命中
//! metrics.gop_cache_hits.inc();
//!
//! // 导出到 Prometheus endpoint
//! let encoder = prometheus::TextEncoder::new();
//! let metric_families = prometheus::gather();
//! ```

use lazy_static::lazy_static;
use prometheus::{
    register_counter, register_gauge, register_histogram, register_int_counter, register_int_gauge,
    Counter, Gauge, Histogram, HistogramOpts, IntCounter, IntGauge,
};
use std::sync::Arc;

/// 视频网关全局监控指标
#[derive(Debug, Clone)]
pub struct VideoGatewayMetrics {
    // ==================== 接入层指标 ====================
    /// UDP 接收的总帧数
    pub udp_frames_total: IntCounter,

    /// UDP 分片重组成功的帧数
    pub udp_reassembly_success: IntCounter,

    /// UDP 分片重组失败的帧数（超时/缓冲区溢出）
    pub udp_reassembly_failed: IntCounter,

    /// UDP 单包直接透传的帧数（无需重组）
    pub udp_single_packet_passthrough: IntCounter,

    /// 当前活跃的 UDP 分片缓冲区数量
    pub udp_active_buffers: IntGauge,

    /// UDP 丢弃的过大帧（>MTU未分片或超4MB限制）
    pub udp_dropped_oversized: IntCounter,

    /// TCP 连接总数（当前活跃）
    pub tcp_active_connections: IntGauge,

    /// TCP 解码的总JT808帧数
    pub tcp_jt808_frames_decoded: IntCounter,

    /// TCP 解码错误次数（校验失败/超长帧等）
    pub tcp_decode_errors: IntCounter,

    /// TCP 解码的JT1078视频帧数
    pub tcp_jt1078_frames_decoded: IntCounter,

    // ==================== 媒体核心层指标 ====================
    /// MediaHub 当前活跃流数量
    pub mediahub_active_streams: IntGauge,

    /// MediaHub 总订阅者数量
    pub mediahub_total_subscribers: IntGauge,

    /// handle_packet 调用总次数
    pub mediahub_packets_processed: IntCounter,

    /// GOP缓存命中次数（新订阅者秒获关键帧）
    pub gop_cache_hits: IntCounter,

    /// GOP缓存未命中次数（需等待下一个I帧）
    pub gop_cache_misses: IntCounter,

    /// GOP缓存平均大小（帧数）
    pub gop_avg_size: Gauge,

    /// 流超时清理次数（30s无数据自动淘汰）
    pub stream_timeout_cleanups: IntCounter,

    /// 最大流数达到拒绝次数
    pub max_streams_reached: IntCounter,

    // ==================== 分发层指标 ====================
    /// WebSocket 当前连接数
    pub ws_active_connections: IntGauge,

    /// WebSocket 视频帧推送总次数
    pub ws_frames_pushed: IntCounter,

    /// WebSocket 错误推送次数（连接断开/序列化失败）
    pub ws_push_errors: IntCounter,

    /// WebSocket 二进制字节发送总量
    pub ws_bytes_sent: Counter,

    /// 帧从接收到推送到客户端的端到端延迟（毫秒）
    pub frame_e2e_latency_ms: Histogram,

    // ==================== 协议层指标 ====================
    /// JT1078 I帧数量
    pub jt1078_iframe_count: IntCounter,

    /// JT1078 P帧数量
    pub jt1078_pframe_count: IntCounter,

    /// JT1078 B帧数量
    pub jt1078_bframe_count: IntCounter,

    /// JT1078 音频帧数量
    pub jt1078_audio_frame_count: IntCounter,

    /// JT1078 帧解析错误（长度不足/类型未知）
    pub jt1078_parse_errors: IntCounter,

    // ==================== 系统资源指标 ====================
    /// 视频内存使用量（字节）- 所有流的GOP缓存+缓冲区总和
    pub video_memory_usage_bytes: IntGauge,

    /// 帧处理线程池队列深度
    pub frame_processing_queue_depth: IntGauge,

    // ==================== QoS 观测层指标 (P1 #6+#10) ====================
    /// JT1078 帧端到端处理延迟（从 TCP/UDP 收到到 MediaHub 分发完成，毫秒）
    pub jt1078_e2e_processing_latency_ms: Histogram,

    /// JT1078 I 帧处理延迟（端到端，毫秒）
    pub jt1078_iframe_processing_latency_ms: Histogram,

    /// JT1078 帧聚合比特率（kbps，按 5 秒窗口）
    pub jt1078_aggregate_bitrate_kbps: Gauge,

    /// NALU 类型分布（按类型统计各类型出现次数）
    pub nalu_type_distribution: IntCounter,

    /// H.264 SPS/PPS 参数集缓存命中次数
    pub h264_sps_pps_cache_hits: IntCounter,

    /// H.264 裸 NALU（无起始码）解析成功次数
    pub h264_raw_nalu_parse_success: IntCounter,

    /// H.264 裸 NALU（无起始码）解析失败次数
    pub h264_raw_nalu_parse_failed: IntCounter,

    /// TCP 通道背压事件计数（发送被阻塞）
    pub tcp_backpressure_events: IntCounter,

    /// TCP 通道当前积压帧数
    pub tcp_pending_frames: IntGauge,

    /// JT1078 标准分包重组成功次数
    pub jt1078_standard_fragment_reassembly_success: IntCounter,

    /// JT1078 标准分包重组失败次数（超时/缺失）
    pub jt1078_standard_fragment_reassembly_failed: IntCounter,
}

impl VideoGatewayMetrics {
    /// 创建新的指标集并注册到默认 Registry
    pub fn new() -> Result<Self, prometheus::Error> {
        // 定义直方图桶边界（对数分布覆盖1ms~10s）
        let latency_buckets = vec![
            1.0, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0,
        ];

        // 使用 prometheus 内置宏注册所有指标
        let _reg = prometheus::Registry::new(); // 使用默认 registry

        Ok(Self {
            udp_frames_total: register_int_counter!(
                "video_gateway_udp_frames_total",
                "Total UDP frames received"
            )?,
            udp_reassembly_success: register_int_counter!(
                "video_gateway_udp_reassembly_success_total",
                "Successfully reassembled UDP frames"
            )?,
            udp_reassembly_failed: register_int_counter!(
                "video_gateway_udp_reassembly_failed_total",
                "Failed UDP reassembly attempts (timeout/overflow)"
            )?,
            udp_single_packet_passthrough: register_int_counter!(
                "video_gateway_udp_single_packet_passthrough_total",
                "Single-packet frames passed without reassembly"
            )?,
            udp_active_buffers: register_int_gauge!(
                "video_gateway_udp_active_buffers",
                "Currently active UDP fragment buffers"
            )?,
            udp_dropped_oversized: register_int_counter!(
                "video_gateway_udp_dropped_oversized_total",
                "Oversize UDP frames dropped (>4MB or >MTU)"
            )?,
            tcp_active_connections: register_int_gauge!(
                "video_gateway_tcp_active_connections",
                "Active TCP connections to gateway"
            )?,
            tcp_jt808_frames_decoded: register_int_counter!(
                "video_gateway_tcp_jt808_frames_decoded_total",
                "JT808 frames decoded from TCP"
            )?,
            tcp_decode_errors: register_int_counter!(
                "video_gateway_tcp_decode_errors_total",
                "TCP frame decode errors (checksum/oversize)"
            )?,
            tcp_jt1078_frames_decoded: register_int_counter!(
                "video_gateway_tcp_jt1078_frames_decoded_total",
                "JT1078 video frames decoded from TCP"
            )?,
            mediahub_active_streams: register_int_gauge!(
                "video_gateway_mediahub_active_streams",
                "Number of active streams in MediaHub"
            )?,
            mediahub_total_subscribers: register_int_gauge!(
                "video_gateway_mediahub_total_subscribers",
                "Total subscribers across all streams"
            )?,
            mediahub_packets_processed: register_int_counter!(
                "video_gateway_mediahub_packets_processed_total",
                "Total packets processed by MediaHub"
            )?,
            gop_cache_hits: register_int_counter!(
                "video_gateway_gop_cache_hits_total",
                "GOP cache hits (subscribers got instant I-frame)"
            )?,
            gop_cache_misses: register_int_counter!(
                "video_gateway_gop_cache_misses_total",
                "GOP cache misses (subscriber must wait for next I-frame)"
            )?,
            gop_avg_size: register_gauge!(
                "video_gateway_gop_avg_size",
                "Average GOP cache size in frames"
            )?,
            stream_timeout_cleanups: register_int_counter!(
                "video_gateway_stream_timeout_cleanups_total",
                "Stream cleanups due to timeout (30s inactivity)"
            )?,
            max_streams_reached: register_int_counter!(
                "video_gateway_max_streams_reached_total",
                "Times max streams limit was reached and new stream rejected"
            )?,
            ws_active_connections: register_int_gauge!(
                "video_gateway_ws_active_connections",
                "Active WebSocket video connections"
            )?,
            ws_frames_pushed: register_int_counter!(
                "video_gateway_ws_frames_pushed_total",
                "Video frames pushed to WebSocket clients"
            )?,
            ws_push_errors: register_int_counter!(
                "video_gateway_ws_push_errors_total",
                "WebSocket push errors (disconnect/serialize failure)"
            )?,
            ws_bytes_sent: register_counter!(
                "video_gateway_ws_bytes_sent_total",
                "Total bytes sent over WebSocket (binary video data)"
            )?,
            frame_e2e_latency_ms: register_histogram!(HistogramOpts::new(
                "video_gateway_frame_e2e_latency_ms",
                "End-to-end frame latency from receive to client push (milliseconds)"
            )
            .buckets(latency_buckets.clone()))?,
            jt1078_iframe_count: register_int_counter!(
                "video_gateway_jt1078_iframes_total",
                "JT1078 I-frame (keyframe) count"
            )?,
            jt1078_pframe_count: register_int_counter!(
                "video_gateway_jt1078_pframes_total",
                "JT1078 P-frame count"
            )?,
            jt1078_bframe_count: register_int_counter!(
                "video_gateway_jt1078_bframes_total",
                "JT1078 B-frame count"
            )?,
            jt1078_audio_frame_count: register_int_counter!(
                "video_gateway_jt1078_audio_frames_total",
                "JT1078 audio frame count"
            )?,
            jt1078_parse_errors: register_int_counter!(
                "video_gateway_jt1078_parse_errors_total",
                "JT1078 frame parse errors (invalid length/unknown type)"
            )?,
            video_memory_usage_bytes: register_int_gauge!(
                "video_gateway_video_memory_usage_bytes",
                "Total video memory usage (GOP caches + buffers) in bytes"
            )?,
            frame_processing_queue_depth: register_int_gauge!(
                "video_gateway_frame_processing_queue_depth",
                "Frame processing task queue depth"
            )?,

            // QoS 观测层 — 处理延迟直方图 (1ms~10s)
            jt1078_e2e_processing_latency_ms: register_histogram!(HistogramOpts::new(
                "video_gateway_jt1078_e2e_processing_latency_ms",
                "JT1078 frame end-to-end processing latency (ms)"
            )
            .buckets(latency_buckets.clone()))?,
            jt1078_iframe_processing_latency_ms: register_histogram!(HistogramOpts::new(
                "video_gateway_jt1078_iframe_processing_latency_ms",
                "JT1078 I-frame end-to-end processing latency (ms)"
            )
            .buckets(latency_buckets.clone()))?,
            jt1078_aggregate_bitrate_kbps: register_gauge!(
                "video_gateway_jt1078_aggregate_bitrate_kbps",
                "JT1078 aggregate bitrate (kbps, 5s window)"
            )?,
            nalu_type_distribution: register_int_counter!(
                "video_gateway_nalu_type_distribution_total",
                "NALU type distribution (counts by type)"
            )?,
            h264_sps_pps_cache_hits: register_int_counter!(
                "video_gateway_h264_sps_pps_cache_hits_total",
                "H.264 SPS/PPS cache hits"
            )?,
            h264_raw_nalu_parse_success: register_int_counter!(
                "video_gateway_h264_raw_nalu_parse_success_total",
                "H.264 raw NALU parse successes (no start code)"
            )?,
            h264_raw_nalu_parse_failed: register_int_counter!(
                "video_gateway_h264_raw_nalu_parse_failed_total",
                "H.264 raw NALU parse failures"
            )?,
            tcp_backpressure_events: register_int_counter!(
                "video_gateway_tcp_backpressure_events_total",
                "TCP channel backpressure events (send blocked)"
            )?,
            tcp_pending_frames: register_int_gauge!(
                "video_gateway_tcp_pending_frames",
                "TCP channel pending frames count"
            )?,
            jt1078_standard_fragment_reassembly_success: register_int_counter!(
                "video_gateway_jt1078_std_frag_reassembly_success_total",
                "JT1078 standard fragment reassembly successes"
            )?,
            jt1078_standard_fragment_reassembly_failed: register_int_counter!(
                "video_gateway_jt1078_std_frag_reassembly_failed_total",
                "JT1078 standard fragment reassembly failures"
            )?,
        })
    }

    /// 获取全局单例（懒初始化）
    pub fn global() -> Arc<Self> {
        lazy_static! {
            static ref INSTANCE: Arc<VideoGatewayMetrics> = {
                match VideoGatewayMetrics::new() {
                    Ok(metrics) => Arc::new(metrics),
                    Err(e) => {
                        tracing::error!(
                            "[Metrics] Failed to initialize VideoGatewayMetrics: {}",
                            e
                        );
                        std::process::exit(1);
                    },
                }
            };
        }
        INSTANCE.clone()
    }

    /// 更新 MediaHub 统计指标（应在定期任务中调用，建议每5秒）
    pub async fn update_from_hub(&self, stats: &crate::video::media_hub::MediaHubStats) {
        self.mediahub_active_streams
            .set(stats.active_streams as i64);
        self.mediahub_total_subscribers
            .set(stats.total_subscribers as i64);

        // 计算总内存使用（估算：每帧平均1KB）
        let estimated_memory = stats.total_frames * 1024;
        self.video_memory_usage_bytes.set(estimated_memory as i64);
    }

    /// 记录JT1078帧类型分布
    pub fn record_jt1078_frame_type(&self, data_type: &crate::video::media_hub::VideoDataType) {
        match data_type {
            crate::video::media_hub::VideoDataType::IFrame => {
                self.jt1078_iframe_count.inc();
                self.nalu_type_distribution.inc(); // I帧 = IDR NALU
            },
            crate::video::media_hub::VideoDataType::PFrame => {
                self.jt1078_pframe_count.inc();
                self.nalu_type_distribution.inc();
            },
            crate::video::media_hub::VideoDataType::BFrame => {
                self.jt1078_bframe_count.inc();
                self.nalu_type_distribution.inc();
            },
            _ => {
                self.jt1078_audio_frame_count.inc();
            },
        }
    }

    /// 记录 JT1078 帧端到端处理延迟
    pub fn record_jt1078_e2e_latency(&self, latency_ms: f64) {
        self.jt1078_e2e_processing_latency_ms.observe(latency_ms);
    }

    /// 记录 JT1078 I 帧端到端处理延迟
    pub fn record_jt1078_iframe_e2e_latency(&self, latency_ms: f64) {
        self.jt1078_iframe_processing_latency_ms.observe(latency_ms);
    }

    /// 记录 JT1078 聚合比特率
    pub fn record_jt1078_bitrate(&self, bitrate_kbps: f64) {
        self.jt1078_aggregate_bitrate_kbps.set(bitrate_kbps);
    }

    /// 记录 TCP 通道背压事件
    pub fn record_tcp_backpressure(&self) {
        self.tcp_backpressure_events.inc();
    }

    /// 更新 TCP 积压帧数
    pub fn update_tcp_pending_frames(&self, count: u64) {
        self.tcp_pending_frames.set(count as i64);
    }

    /// 记录 H.264 SPS/PPS 缓存命中
    pub fn record_sps_pps_cache_hit(&self) {
        self.h264_sps_pps_cache_hits.inc();
    }

    /// 记录 H.264 裸 NALU 解析结果
    pub fn record_raw_nalu_parse(&self, success: bool) {
        if success {
            self.h264_raw_nalu_parse_success.inc();
        } else {
            self.h264_raw_nalu_parse_failed.inc();
        }
    }

    /// 记录 JT1078 标准分包重组结果
    pub fn record_standard_fragment_reassembly(&self, success: bool) {
        if success {
            self.jt1078_standard_fragment_reassembly_success.inc();
        } else {
            self.jt1078_standard_fragment_reassembly_failed.inc();
        }
    }

    /// 重置所有计数器（用于测试或重启后清零）
    pub fn reset_all_counters(&self) {
        self.udp_frames_total.reset();
        self.udp_reassembly_success.reset();
        self.udp_reassembly_failed.reset();
        self.udp_single_packet_passthrough.reset();
        self.udp_dropped_oversized.reset();
        self.tcp_jt808_frames_decoded.reset();
        self.tcp_decode_errors.reset();
        self.tcp_jt1078_frames_decoded.reset();
        self.mediahub_packets_processed.reset();
        self.gop_cache_hits.reset();
        self.gop_cache_misses.reset();
        self.stream_timeout_cleanups.reset();
        self.max_streams_reached.reset();
        self.ws_frames_pushed.reset();
        self.ws_push_errors.reset();
        self.jt1078_iframe_count.reset();
        self.jt1078_pframe_count.reset();
        self.jt1078_bframe_count.reset();
        self.jt1078_audio_frame_count.reset();
        self.jt1078_parse_errors.reset();
        self.nalu_type_distribution.reset();
        self.h264_sps_pps_cache_hits.reset();
        self.h264_raw_nalu_parse_success.reset();
        self.h264_raw_nalu_parse_failed.reset();
        self.tcp_backpressure_events.reset();
        self.jt1078_standard_fragment_reassembly_success.reset();
        self.jt1078_standard_fragment_reassembly_failed.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    // 注意：prometheus 全局注册表不允许重复注册同名指标，`new()` 只能调用一次；
    // 测试统一复用 `global()` 单例，并用 #[serial] 串行 + 相对增量断言避免并行竞争

    #[test]
    #[serial]
    fn test_metrics_initialization() {
        let metrics = VideoGatewayMetrics::global();

        // 重置后验证初始值
        metrics.reset_all_counters();
        metrics.mediahub_active_streams.set(0);
        assert_eq!(metrics.udp_frames_total.get(), 0);
        assert_eq!(metrics.mediahub_active_streams.get(), 0);
        assert!(metrics.gop_avg_size.get() >= 0.0);
    }

    #[tokio::test]
    #[serial]
    async fn test_metrics_update_from_hub() {
        let metrics = VideoGatewayMetrics::global();

        let hub_stats = crate::video::media_hub::MediaHubStats {
            active_streams: 10,
            total_bytes: 1000000,
            total_frames: 5000,
            total_subscribers: 25,
            streams_stats: std::collections::HashMap::new(),
            uptime_secs: 3600,
        };

        metrics.update_from_hub(&hub_stats).await;

        // gauge 类指标为绝对赋值，可直接断言精确值
        assert_eq!(metrics.mediahub_active_streams.get(), 10);
        assert_eq!(metrics.mediahub_total_subscribers.get(), 25);
        assert_eq!(metrics.video_memory_usage_bytes.get(), 5000 * 1024); // ~5MB估算
    }

    #[test]
    #[serial]
    fn test_record_jt1078_frame_type() {
        let metrics = VideoGatewayMetrics::global();

        // 相对增量断言，避免与其他测试共享全局计数器时的绝对值竞争
        let i0 = metrics.jt1078_iframe_count.get();
        let p0 = metrics.jt1078_pframe_count.get();
        let a0 = metrics.jt1078_audio_frame_count.get();
        let b0 = metrics.jt1078_bframe_count.get();

        metrics.record_jt1078_frame_type(&crate::video::media_hub::VideoDataType::IFrame);
        metrics.record_jt1078_frame_type(&crate::video::media_hub::VideoDataType::PFrame);
        metrics.record_jt1078_frame_type(&crate::video::media_hub::VideoDataType::AudioFrame);

        assert_eq!(metrics.jt1078_iframe_count.get(), i0 + 1);
        assert_eq!(metrics.jt1078_pframe_count.get(), p0 + 1);
        assert_eq!(metrics.jt1078_audio_frame_count.get(), a0 + 1);
        assert_eq!(metrics.jt1078_bframe_count.get(), b0); // 未记录
    }

    #[test]
    #[serial]
    fn test_reset_counters() {
        let metrics = VideoGatewayMetrics::global();

        metrics.udp_frames_total.inc_by(100);
        metrics.ws_frames_pushed.inc_by(200);

        metrics.reset_all_counters();

        assert_eq!(metrics.udp_frames_total.get(), 0);
        assert_eq!(metrics.ws_frames_pushed.get(), 0);
    }
}
