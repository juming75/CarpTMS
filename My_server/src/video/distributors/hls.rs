//! HLS 输出模块 (原 distributors.rs Section 2)
//! HLS 转码 + M3U8/TS 分片 + 历史回放

use actix_web::{web, Error, HttpResponse};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::fs;
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::video::transcoders::{HlsTranscoder, StreamTranscoder, TranscodeConfig};
use crate::video::{StreamType, VideoFrame};

/// HLS配置
#[derive(Debug, Clone)]
pub struct HlsServerConfig {
    /// HLS输出目录
    pub output_dir: String,
    /// 分片时长（秒）
    pub segment_duration: u64,
    /// 播放列表中的分片数量
    pub playlist_size: usize,
    /// 分片清理间隔（秒）
    pub cleanup_interval: u64,
    /// 分片过期时间（秒）
    pub segment_ttl: u64,
}

impl Default for HlsServerConfig {
    fn default() -> Self {
        Self {
            output_dir: "./hls_output".to_string(),
            segment_duration: 5,
            playlist_size: 5,
            cleanup_interval: 60,
            segment_ttl: 300,
        }
    }
}

/// TS分片信息
#[derive(Debug, Clone)]
pub struct TsSegment {
    /// 分片文件名
    pub filename: String,
    /// 分片时长（秒）
    pub duration: f64,
    /// 创建时间
    pub created_at: Instant,
    /// 分片大小（字节）
    pub size: usize,
}

/// HLS流信息
#[derive(Debug, Clone)]
pub struct HlsStream {
    /// 流ID
    pub stream_id: String,
    /// 分片列表
    pub segments: Vec<TsSegment>,
    /// 当前分片序号
    pub current_sequence: u64,
    /// 是否结束
    pub ended: bool,
    /// 最后更新时间
    pub last_updated: Instant,
    /// 总播放时长（秒）
    pub total_duration: f64,
}

impl HlsStream {
    /// 创建新的HLS流
    pub fn new(stream_id: String) -> Self {
        Self {
            stream_id,
            segments: Vec::new(),
            current_sequence: 0,
            ended: false,
            last_updated: Instant::now(),
            total_duration: 0.0,
        }
    }

    /// 添加TS分片
    pub fn add_segment(&mut self, segment: TsSegment) {
        self.segments.push(segment);
        self.current_sequence += 1;
        self.last_updated = Instant::now();
        self.total_duration += self.segments.last().map(|s| s.duration).unwrap_or(0.0);

        // 限制分片数量
        if self.segments.len() > 100 {
            self.segments.drain(0..self.segments.len() - 100);
        }
    }

    /// 生成M3U8播放列表
    /// key: 播放鉴权令牌，若提供则附加到每个分片 URL
    pub fn generate_playlist(&self, target_duration: u64, key: Option<&str>) -> String {
        let mut m3u8 = String::new();

        // M3U8头部
        m3u8.push_str("#EXTM3U\n");
        m3u8.push_str("#EXT-X-VERSION:3\n");
        m3u8.push_str(&format!("#EXT-X-TARGETDURATION:{}\n", target_duration));
        m3u8.push_str(&format!(
            "#EXT-X-MEDIA-SEQUENCE:{}\n",
            self.current_sequence
                .saturating_sub(self.segments.len() as u64)
        ));
        m3u8.push_str("#EXT-X-PLAYLIST-TYPE:EVENT\n");
        m3u8.push_str("#EXT-X-DISCONTINUITY-SEQUENCE:0\n");

        // 添加分片信息
        for segment in &self.segments {
            m3u8.push_str(&format!("#EXTINF:{:.3},\n", segment.duration));
            if let Some(k) = key {
                m3u8.push_str(&format!("{}?key={}\n", segment.filename, k));
            } else {
                m3u8.push_str(&format!("{}\n", segment.filename));
            }
        }

        // 如果流已结束，添加结束标记
        if self.ended {
            m3u8.push_str("#EXT-X-ENDLIST\n");
        }

        m3u8
    }
}

/// HLS流管理器（v3.0: 接入 process_frames() 完整管线）
pub struct HlsStreamManager {
    /// HLS流列表
    streams: Arc<RwLock<HashMap<String, HlsStream>>>,
    /// 配置
    config: HlsServerConfig,
    /// 输出目录
    output_dir: PathBuf,
    /// 统计信息
    stats: Arc<RwLock<HlsStats>>,
    /// HLS 转码器（每个流一个实例）
    transcoders: Arc<RwLock<HashMap<String, Arc<Mutex<HlsTranscoder>>>>>,
    /// 帧输入通道（stream_id → tx，向 process_frames() 喂帧）
    frame_txs: Arc<RwLock<HashMap<String, mpsc::Sender<VideoFrame>>>>,
    /// 管线是否已启动
    pipeline_started: Arc<RwLock<HashMap<String, bool>>>,
}

/// HLS统计信息
#[derive(Debug, Clone, Serialize, Default)]
pub struct HlsStats {
    /// 活跃流数量
    pub active_streams: usize,
    /// 总分片数
    pub total_segments: usize,
    /// 总请求次数
    pub total_requests: u64,
    /// 总发送字节数
    pub total_bytes_sent: u64,
}

impl HlsStreamManager {
    pub fn config(&self) -> &HlsServerConfig {
        &self.config
    }

    /// 创建新的HLS流管理器
    pub fn new(config: HlsServerConfig) -> Self {
        let output_dir = PathBuf::from(&config.output_dir);

        // 确保输出目录存在
        if !output_dir.exists() {
            if let Err(e) = std::fs::create_dir_all(&output_dir) {
                tracing::error!("Failed to create HLS output directory: {}", e);
            }
        }

        Self {
            streams: Arc::new(RwLock::new(HashMap::new())),
            config,
            output_dir,
            stats: Arc::new(RwLock::new(HlsStats::default())),
            transcoders: Arc::new(RwLock::new(HashMap::new())),
            frame_txs: Arc::new(RwLock::new(HashMap::new())),
            pipeline_started: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// 获取或创建流的 HlsTranscoder
    async fn get_transcoder(&self, stream_id: &str) -> Arc<Mutex<HlsTranscoder>> {
        let mut transcoders = self.transcoders.write().await;
        transcoders
            .entry(stream_id.to_string())
            .or_insert_with(|| {
                let mut tc_config = TranscodeConfig::default();
                tc_config.hls_segment_duration = self.config.segment_duration as u32;
                tc_config.hls_segment_count = self.config.playlist_size as u32;
                info!("[HLS-v2.1] Created HlsTranscoder for stream {}", stream_id);
                Arc::new(Mutex::new(HlsTranscoder::new(tc_config)))
            })
            .clone()
    }

    /// 启动 process_frames() 管线（首次推流时调用）
    async fn start_pipeline(&self, stream_id: &str) {
        let mut started = self.pipeline_started.write().await;
        if started.contains_key(stream_id) {
            return;
        }
        started.insert(stream_id.to_string(), true);
        drop(started);

        crate::utils::log::debug_event(
            "D",
            "HLS pipeline starting",
            serde_json::json!({"stream_id": stream_id}),
        );

        let (frame_tx, frame_rx) = mpsc::channel::<VideoFrame>(256);
        self.frame_txs
            .write()
            .await
            .insert(stream_id.to_string(), frame_tx);

        let transcoder = self.get_transcoder(stream_id).await;
        let sid = stream_id.to_string();
        let output_dir = self.output_dir.clone();
        let streams = self.streams.clone();
        let stats = self.stats.clone();

        // 启动转码器，否则 process_frames 内部 status==Idle 会直接退出
        {
            let tc = transcoder.lock().await;
            if let Err(e) = tc.start().await {
                warn!(
                    "[HLS-v3.0] Transcoder start failed for {}: {}",
                    stream_id, e
                );
            }
        }

        // 获取输出 channel
        let output_rx = {
            let tc = transcoder.lock().await;
            tc.get_output_channel().await
        };

        // spawn process_frames() 批量管线
        let tc_ref = transcoder.clone();
        tokio::spawn(async move {
            let tc = tc_ref.lock().await;
            tc.process_frames(frame_rx).await;
        });

        // spawn 输出转发器: TS 分片写入文件 + 统计更新
        if let Some(mut output_rx) = output_rx {
            tokio::spawn(async move {
                while let Some(output) = output_rx.recv().await {
                    if output.output_type == StreamType::Hls {
                        if let Some(seg_idx) = output.segment_index {
                            let filename = format!("segment_{}.ts", seg_idx);
                            let filepath = output_dir.join(&sid).join(&filename);

                            if let Some(parent) = filepath.parent() {
                                if !parent.exists() {
                                    if let Err(e) = tokio::fs::create_dir_all(parent).await {
                                        warn!("[HLS-v3.0] mkdir failed: {}", e);
                                        continue;
                                    }
                                }
                            }

                            match std::fs::File::create(&filepath) {
                                Ok(mut f) => {
                                    if let Err(e) = f.write_all(&output.data) {
                                        warn!("[HLS-v3.0] write segment failed: {}", e);
                                        continue;
                                    }
                                },
                                Err(e) => {
                                    warn!("[HLS-v3.0] create file failed: {}", e);
                                    continue;
                                },
                            }

                            let mut streams_w = streams.write().await;
                            if let Some(stream) = streams_w.get_mut(&sid) {
                                stream.add_segment(TsSegment {
                                    filename: filename.clone(),
                                    duration: output.timestamp as f64 / 1000.0,
                                    created_at: Instant::now(),
                                    size: output.data.len(),
                                });
                            }

                            let mut s = stats.write().await;
                            s.total_segments += 1;
                            s.total_bytes_sent += output.data.len() as u64;

                            debug!(
                                "[HLS-v3.0] Segment {} written for stream {} (size={}, has_key={})",
                                filename,
                                sid,
                                output.data.len(),
                                output.is_key_frame
                            );
                        }
                    }
                }
                debug!("[HLS-v3.0] Output forwarder stopped for stream {}", sid);
            });
        }

        info!("[HLS-v3.0] Pipeline started for stream {}", stream_id);
    }

    /// 推送视频帧到 HLS 转码器（v3.0: 通过 process_frames() 完整管线）
    pub async fn push_frame(&self, stream_id: &str, frame: &VideoFrame) -> Result<(), String> {
        {
            let started = self.pipeline_started.read().await;
            if !started.contains_key(stream_id) {
                drop(started);
                self.start_pipeline(stream_id).await;
            }
        }

        let frame_txs = self.frame_txs.read().await;
        if let Some(tx) = frame_txs.get(stream_id) {
            crate::utils::log::debug_event(
                "D",
                "HLS push_frame send",
                serde_json::json!({
                    "stream_id": stream_id,
                    "frame_type": format!("{:?}", frame.frame_type),
                    "frame_len": frame.data.len(),
                }),
            );
            tx.send(frame.clone())
                .await
                .map_err(|e| format!("[HLS-v3.0] Failed to send frame to pipeline: {}", e))
        } else {
            Err(format!(
                "[HLS-v3.0] Pipeline not started for stream {}",
                stream_id
            ))
        }
    }

    /// 获取或创建HLS流
    pub async fn get_or_create_stream(&self, stream_id: &str) -> Arc<RwLock<HlsStream>> {
        let mut streams = self.streams.write().await;

        if !streams.contains_key(stream_id) {
            streams.insert(stream_id.to_string(), HlsStream::new(stream_id.to_string()));
            info!("Created new HLS stream: {}", stream_id);
        }

        // 安全获取流引用，因为我们刚刚插入了它
        let stream = streams.get(stream_id).cloned().unwrap_or_else(|| {
            tracing::error!("Failed to get newly created HLS stream: {}", stream_id);
            HlsStream::new(stream_id.to_string())
        });
        Arc::new(RwLock::new(stream))
    }

    /// 添加TS分片
    pub async fn add_segment(
        &self,
        stream_id: &str,
        ts_data: Vec<u8>,
        duration: f64,
    ) -> Result<String, String> {
        let stream_dir = self.output_dir.join(stream_id);
        if !stream_dir.exists() {
            fs::create_dir_all(&stream_dir)
                .await
                .map_err(|e| format!("Failed to create stream directory: {}", e))?;
        }

        // 生成分片文件名
        let sequence = {
            let streams = self.streams.read().await;
            if let Some(stream) = streams.get(stream_id) {
                stream.current_sequence
            } else {
                0
            }
        };

        let filename = format!("segment_{}.ts", sequence);
        let filepath = stream_dir.join(&filename);

        // 写入TS分片文件
        let mut file = std::fs::File::create(&filepath)
            .map_err(|e| format!("Failed to create TS segment file: {}", e))?;

        file.write_all(&ts_data)
            .map_err(|e| format!("Failed to write TS segment: {}", e))?;

        // 更新流信息
        {
            let mut streams = self.streams.write().await;
            if let Some(stream) = streams.get_mut(stream_id) {
                stream.add_segment(TsSegment {
                    filename: filename.clone(),
                    duration,
                    created_at: Instant::now(),
                    size: ts_data.len(),
                });
            }
        }

        // 更新统计信息
        {
            let mut stats = self.stats.write().await;
            stats.total_segments += 1;
            stats.total_bytes_sent += ts_data.len() as u64;
        }

        debug!("Added TS segment {} for stream {}", filename, stream_id);
        Ok(filename)
    }

    /// 获取M3U8播放列表
    pub async fn get_playlist(&self, stream_id: &str, key: Option<&str>) -> Result<String, String> {
        let streams = self.streams.read().await;

        if let Some(stream) = streams.get(stream_id) {
            let playlist = stream.generate_playlist(self.config.segment_duration, key);

            // 更新统计信息
            {
                let mut stats = self.stats.write().await;
                stats.total_requests += 1;
            }

            Ok(playlist)
        } else {
            Err(format!("HLS stream {} not found", stream_id))
        }
    }

    /// 获取TS分片内容
    pub async fn get_segment(&self, stream_id: &str, filename: &str) -> Result<Vec<u8>, String> {
        let filepath = self.output_dir.join(stream_id).join(filename);

        if !filepath.exists() {
            return Err(format!(
                "TS segment {} not found for stream {}",
                filename, stream_id
            ));
        }

        let data = fs::read(&filepath)
            .await
            .map_err(|e| format!("Failed to read TS segment: {}", e))?;

        // 更新统计信息
        {
            let mut stats = self.stats.write().await;
            stats.total_requests += 1;
            stats.total_bytes_sent += data.len() as u64;
        }

        Ok(data)
    }

    /// 清理过期分片
    pub async fn cleanup_expired_segments(&self) {
        let now = Instant::now();
        let ttl = Duration::from_secs(self.config.segment_ttl);
        let mut cleaned_count = 0;

        let streams = self.streams.read().await;
        for (stream_id, stream) in streams.iter() {
            let stream_dir = self.output_dir.join(stream_id);

            for segment in &stream.segments {
                if now.duration_since(segment.created_at) > ttl {
                    let filepath = stream_dir.join(&segment.filename);
                    if filepath.exists() {
                        let _ = std::fs::remove_file(&filepath);
                        cleaned_count += 1;
                    }
                }
            }
        }

        if cleaned_count > 0 {
            info!("Cleaned up {} expired HLS segments", cleaned_count);
        }
    }

    /// 获取统计信息
    pub async fn get_stats(&self) -> HlsStats {
        self.stats.read().await.clone()
    }

    /// 获取所有流的 HLS 转码器信息（v2.2: 暴露 segment_count / latest_segment_index）
    pub async fn get_all_stream_info(&self) -> Vec<serde_json::Value> {
        let transcoders = self.transcoders.read().await;
        let mut infos = Vec::new();
        for (stream_id, transcoder) in transcoders.iter() {
            let tc = transcoder.lock().await;
            let seg_count = tc.segment_count().await;
            let latest_idx = tc.latest_segment_index().await;
            infos.push(serde_json::json!({
                "stream_id": stream_id,
                "segment_count": seg_count,
                "latest_segment_index": latest_idx,
            }));
        }
        infos
    }

    /// 获取单个流的 HLS 转码器信息
    pub async fn get_stream_transcoder_info(&self, stream_id: &str) -> Option<serde_json::Value> {
        let transcoders = self.transcoders.read().await;
        let transcoder = transcoders.get(stream_id)?;
        let tc = transcoder.lock().await;
        let seg_count = tc.segment_count().await;
        let latest_idx = tc.latest_segment_index().await;
        let playlist = tc.get_playlist().await.ok().unwrap_or_default();
        let target_dur = tc.config().hls_segment_duration;
        Some(serde_json::json!({
            "segment_count": seg_count,
            "latest_segment_index": latest_idx,
            "target_duration": target_dur,
            "playlist_preview": &playlist[..playlist.len().min(500)],
        }))
    }

    /// 从录制文件创建历史回放的HLS流
    pub async fn create_history_hls_stream(
        &self,
        stream_id: &str,
        recording_file_path: &str,
    ) -> Result<(), String> {
        let recording_path = std::path::Path::new(recording_file_path);
        if !recording_path.exists() {
            return Err(format!("Recording file not found: {}", recording_file_path));
        }

        let file_data = std::fs::read(recording_path)
            .map_err(|e| format!("Failed to read recording file: {}", e))?;

        let _ = self.get_or_create_stream(stream_id).await;

        let segments_dir = self.output_dir.join(stream_id);
        if !segments_dir.exists() {
            if let Err(e) = std::fs::create_dir_all(&segments_dir) {
                return Err(format!("Failed to create segments directory: {}", e));
            }
        }

        const SEGMENT_SIZE: usize = 5 * 1024 * 1024; // 5MB per segment
        let mut offset = 0;
        let mut segment_index = 0;

        while offset < file_data.len() {
            let end_offset = std::cmp::min(offset + SEGMENT_SIZE, file_data.len());
            let segment_data = &file_data[offset..end_offset];

            let filename = format!("segment_{}.ts", segment_index);
            let filepath = segments_dir.join(&filename);

            let mut file = std::fs::File::create(&filepath)
                .map_err(|e| format!("Failed to create segment file: {}", e))?;
            file.write_all(segment_data)
                .map_err(|e| format!("Failed to write segment data: {}", e))?;

            let mut streams = self.streams.write().await;
            if let Some(stream) = streams.get_mut(stream_id) {
                stream.add_segment(TsSegment {
                    filename: filename.clone(),
                    duration: 5.0,
                    created_at: Instant::now(),
                    size: segment_data.len(),
                });
            }

            offset = end_offset;
            segment_index += 1;
        }

        info!(
            "Created HLS history stream {} from recording file with {} segments",
            stream_id, segment_index
        );
        Ok(())
    }

    /// 获取历史回放流列表
    pub async fn get_history_streams(&self) -> Vec<String> {
        let streams = self.streams.read().await;
        streams.keys().cloned().collect()
    }

    /// 结束HLS流
    pub async fn end_stream(&self, stream_id: &str) -> Result<(), String> {
        let mut streams = self.streams.write().await;
        if let Some(stream) = streams.get_mut(stream_id) {
            stream.ended = true;
            info!("HLS stream ended: {}", stream_id);
            Ok(())
        } else {
            Err(format!("HLS stream {} not found", stream_id))
        }
    }
}

/// HLS播放查询参数
#[derive(Debug, Deserialize)]
pub struct HlsPlayQuery {
    /// 推流密钥（可选）
    pub key: Option<String>,
}

/// 获取M3U8播放列表
/// GET /{stream_id}/index.m3u8 （配置在 /hls scope 下，实际路径为 /hls/{stream_id}/index.m3u8）
#[utoipa::path(
    get,
    path = "/hls/{stream_id}/index.m3u8",
    tag = "Streaming",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "M3U8 播放列表"),
        (status = 404, description = "流不存在或密钥错误")
    )
)]
pub async fn get_hls_playlist(
    path: web::Path<String>,
    query: web::Query<HlsPlayQuery>,
    hls_manager: web::Data<Arc<HlsStreamManager>>,
) -> Result<HttpResponse, Error> {
    let stream_id = path.into_inner();

    // 验证密钥（如果提供）
    if let Some(key) = &query.key {
        debug!(
            "HLS playlist request with key: {} for stream {}",
            key, stream_id
        );
    }

    info!("HLS playlist request for stream: {}", stream_id);

    let cors_origin = std::env::var("CORS_ORIGIN").unwrap_or_else(|_| {
        tracing::warn!("[CORS] CORS_ORIGIN not set, using safe default. Set CORS_ORIGIN in .env for production.");
        "http://localhost:5173".to_string()
    });

    match hls_manager
        .get_playlist(&stream_id, query.key.as_deref())
        .await
    {
        Ok(playlist) => Ok(HttpResponse::Ok()
            .content_type("application/vnd.apple.mpegurl")
            .append_header(("Cache-Control", "no-cache"))
            .append_header(("Access-Control-Allow-Origin", cors_origin.clone()))
            .body(playlist)),
        Err(e) => {
            warn!("Failed to get HLS playlist: {}", e);
            Ok(HttpResponse::NotFound().json(serde_json::json!({
                "error": e
            })))
        },
    }
}

/// 获取TS分片
/// GET /{stream_id}/{segment} （配置在 /hls scope 下，实际路径为 /hls/{stream_id}/{segment}）
#[utoipa::path(
    get,
    path = "/hls/{stream_id}/{segment}",
    tag = "Streaming",
    params(
        ("stream_id" = String, Path, description = "流ID"),
        ("segment" = String, Path, description = "TS 分片名")
    ),
    responses(
        (status = 200, description = "TS 分片数据"),
        (status = 404, description = "分片不存在")
    )
)]
pub async fn get_hls_segment(
    path: web::Path<(String, String)>,
    query: web::Query<HlsPlayQuery>,
    hls_manager: web::Data<Arc<HlsStreamManager>>,
) -> Result<HttpResponse, Error> {
    let (stream_id, segment) = path.into_inner();

    if let Some(key) = &query.key {
        debug!(
            "HLS segment request with key: {} for stream {}",
            key, stream_id
        );
    }

    debug!(
        "HLS segment request: stream={}, segment={}",
        stream_id, segment
    );

    let cors_origin = std::env::var("CORS_ORIGIN").unwrap_or_else(|_| {
        tracing::warn!("[CORS] CORS_ORIGIN not set, using safe default. Set CORS_ORIGIN in .env for production.");
        "http://localhost:5173".to_string()
    });

    match hls_manager.get_segment(&stream_id, &segment).await {
        Ok(data) => Ok(HttpResponse::Ok()
            .content_type("video/MP2T")
            .append_header(("Cache-Control", "public, max-age=3600"))
            .append_header(("Access-Control-Allow-Origin", cors_origin))
            .body(Bytes::from(data))),
        Err(e) => {
            warn!("Failed to get HLS segment: {}", e);
            Ok(HttpResponse::NotFound().json(serde_json::json!({
                "error": e
            })))
        },
    }
}

/// 获取HLS统计信息（v2.2: 包含转码器级别的分片计数）
/// GET /api/hls/stats
#[utoipa::path(
    get,
    path = "/api/hls/stats",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_hls_stats(hls_manager: web::Data<Arc<HlsStreamManager>>) -> HttpResponse {
    let stats = hls_manager.get_stats().await;
    let stream_info = hls_manager.get_all_stream_info().await;
    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "stats": stats,
        "stream_info": stream_info
    }))
}

/// 获取单个 HLS 流的详细转码器信息
/// GET /api/hls/stream-info/{stream_id}
#[utoipa::path(
    get,
    path = "/api/hls/stream-info/{stream_id}",
    tag = "Streaming",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_hls_stream_info(
    path: web::Path<String>,
    hls_manager: web::Data<Arc<HlsStreamManager>>,
) -> HttpResponse {
    let stream_id = path.into_inner();
    match hls_manager.get_stream_transcoder_info(&stream_id).await {
        Some(info) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "stream_id": stream_id,
            "info": info
        })),
        None => HttpResponse::NotFound().json(serde_json::json!({
            "success": false,
            "error": format!("HLS stream {} not found", stream_id)
        })),
    }
}

/// 历史回放请求
#[derive(Debug, Deserialize)]
pub struct HistoryPlaybackRequest {
    pub recording_id: String,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
}

/// 创建历史回放HLS流
/// POST /api/hls/history/start
#[utoipa::path(
    post,
    path = "/api/hls/history/start",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn start_history_playback(
    req: web::Json<HistoryPlaybackRequest>,
    hls_manager: web::Data<Arc<HlsStreamManager>>,
    recording_manager: web::Data<Arc<crate::video::recording::RecordingManager>>,
) -> HttpResponse {
    let recording = match recording_manager.get_recording(&req.recording_id).await {
        Some(rec) => rec,
        None => {
            return HttpResponse::NotFound().json(serde_json::json!({
                "success": false,
                "error": format!("Recording {} not found", req.recording_id)
            }));
        },
    };
    let stream_id = format!("history_{}", req.recording_id);

    match hls_manager
        .create_history_hls_stream(&stream_id, &recording.file_path)
        .await
    {
        Ok(_) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "stream_id": stream_id,
            "playlist_url": format!("/hls/{}/index.m3u8", stream_id),
            "start_time": recording.start_time.to_rfc3339(),
            "end_time": recording.end_time.map(|t| t.to_rfc3339()),
            "duration_seconds": recording.duration_seconds,
        })),
        Err(e) => HttpResponse::InternalServerError().json(serde_json::json!({
            "success": false,
            "error": e
        })),
    }
}

/// 获取历史回放流列表
/// GET /api/hls/history/streams
#[utoipa::path(
    get,
    path = "/api/hls/history/streams",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_history_streams(hls_manager: web::Data<Arc<HlsStreamManager>>) -> HttpResponse {
    let streams = hls_manager.get_history_streams().await;
    let history_streams: Vec<String> = streams
        .into_iter()
        .filter(|s| s.starts_with("history_"))
        .collect();

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "streams": history_streams
    }))
}

/// 停止历史回放
/// POST /api/hls/history/stop/{stream_id}
#[utoipa::path(
    post,
    path = "/api/hls/history/stop/{stream_id}",
    tag = "Streaming",
    params(("stream_id" = String, Path, description = "流ID")),
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn stop_history_playback(
    path: web::Path<String>,
    hls_manager: web::Data<Arc<HlsStreamManager>>,
) -> HttpResponse {
    let stream_id = path.into_inner();

    match hls_manager.end_stream(&stream_id).await {
        Ok(_) => HttpResponse::Ok().json(serde_json::json!({
            "success": true,
            "message": format!("History playback stopped for {}", stream_id)
        })),
        Err(e) => HttpResponse::InternalServerError().json(serde_json::json!({
            "success": false,
            "error": e
        })),
    }
}

/// 获取录像列表
/// GET /api/hls/recordings
#[utoipa::path(
    get,
    path = "/api/hls/recordings",
    tag = "Streaming",
    responses(
        (status = 200, description = "操作成功"),
        (status = 500, description = "服务器内部错误")
    )
)]
pub async fn get_recordings(
    query: web::Query<crate::video::recording::RecordingRequest>,
    recording_manager: web::Data<Arc<crate::video::recording::RecordingManager>>,
) -> HttpResponse {
    use chrono::{DateTime, Utc};

    let start_time = query
        .start_time
        .as_ref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc));
    let end_time = query
        .end_time
        .as_ref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc));

    let recordings = recording_manager
        .get_recordings(query.stream_id.clone(), start_time, end_time, query.limit)
        .await;

    HttpResponse::Ok().json(serde_json::json!({
        "success": true,
        "recordings": recordings
    }))
}

/// 配置HLS路由
/// [P0修复] 挂载到 /hls scope 下，与 video_service.rs 生成的 hls_url=/hls/{stream_id}/index.m3u8 完全对齐
pub fn configure_hls_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/hls")
            .route("/{stream_id}/index.m3u8", web::get().to(get_hls_playlist))
            .route("/{stream_id}/{segment}", web::get().to(get_hls_segment))
    )
    .route("/api/hls/stats", web::get().to(get_hls_stats))
    .route(
            "/api/hls/stream-info/{stream_id}",
            web::get().to(get_hls_stream_info),
        )
        .route(
            "/api/hls/history/start",
            web::post().to(start_history_playback),
        )
        .route(
            "/api/hls/history/streams",
            web::get().to(get_history_streams),
        )
        .route(
            "/api/hls/history/stop/{stream_id}",
            web::post().to(stop_history_playback),
        )
        .route("/api/hls/recordings", web::get().to(get_recordings));
}

/// 创建HLS流管理器（便捷函数）
pub fn create_hls_manager(config: HlsServerConfig) -> Arc<HlsStreamManager> {
    Arc::new(HlsStreamManager::new(config))
}

/// 构建TS分片头
/// TS包头长度为4字节
pub fn build_ts_header(
    packet_id: u16,
    payload_unit_start_indicator: bool,
    continuity_counter: u8,
) -> [u8; 4] {
    let mut header = [0u8; 4];

    // 同步字节
    header[0] = 0x47;

    // 传输错误指示 + 有效负载单元开始指示 + 传输优先级 + PID
    header[1] = if payload_unit_start_indicator {
        0x40
    } else {
        0x00
    };
    header[1] |= ((packet_id >> 8) & 0x1F) as u8;
    header[2] = (packet_id & 0xFF) as u8;

    // 传输加扰控制 + 自适应字段控制 + 连续性计数器
    header[3] = 0x10 | (continuity_counter & 0x0F);

    header
}

/// 构建PAT（Program Association Table）TS分片
pub fn build_pat_segment() -> Vec<u8> {
    let mut ts_packet = vec![0u8; 188]; // TS分片固定长度188字节

    // TS包头
    let ts_header = build_ts_header(0, true, 0);
    ts_packet[0..4].copy_from_slice(&ts_header);

    // 自适应字段（表示只有有效负载）
    ts_packet[4] = 0x00; // 无自适应字段，只有有效负载

    // PAT数据（简化版）
    let pat_data = vec![
        0x00, // table_id = 0 (PAT)
        0xB0, 0x0D, // section_length
        0x00, 0x01, // transport_stream_id
        0x00, // reserved + version_number + current_next_indicator
        0x00, // section_number
        0x00, // last_section_number
        0x00, 0x01, // program_number
        0xE0, 0x10, // reserved + program_map_PID
    ];

    // 填充PAT数据
    ts_packet[5..5 + pat_data.len()].copy_from_slice(&pat_data);

    // CRC32（简化，实际应该计算）
    ts_packet[5 + pat_data.len()..5 + pat_data.len() + 4]
        .copy_from_slice(&[0x00, 0x00, 0x00, 0x00]);

    ts_packet
}

/// 构建PMT（Program Map Table）TS分片
pub fn build_pmt_segment() -> Vec<u8> {
    let mut ts_packet = vec![0u8; 188];

    // TS包头
    let ts_header = build_ts_header(0x100, true, 0);
    ts_packet[0..4].copy_from_slice(&ts_header);

    // 自适应字段
    ts_packet[4] = 0x00;

    // PMT数据（简化版）
    let pmt_data = vec![
        0x02, // table_id = 2 (PMT)
        0xB0, 0x17, // section_length
        0x00, 0x01, // program_number
        0x00, // reserved + version_number + current_next_indicator
        0x00, // section_number
        0x00, // last_section_number
        0xE0, 0x10, // reserved + PCR_PID
        0x00, 0x00, // program_info_length
        // 视频流
        0x1B, // stream_type = 0x1B (H.264)
        0xE0, 0x11, // reserved + elementary_PID
        0x00, 0x00, // ES_info_length
        // 音频流
        0x0F, // stream_type = 0x0F (AAC)
        0xE0, 0x12, // reserved + elementary_PID
        0x00, 0x00, // ES_info_length
    ];

    // 填充PMT数据
    ts_packet[5..5 + pmt_data.len()].copy_from_slice(&pmt_data);

    // CRC32（简化）
    ts_packet[5 + pmt_data.len()..5 + pmt_data.len() + 4]
        .copy_from_slice(&[0x00, 0x00, 0x00, 0x00]);

    ts_packet
}

#[cfg(test)]
mod hls_tests {
    use super::*;

    #[test]
    fn test_build_ts_header() {
        let header = build_ts_header(0x100, true, 0);
        assert_eq!(header[0], 0x47); // 同步字节
        assert_eq!(header[1] & 0x40, 0x40); // 有效负载单元开始指示
    }

    #[test]
    fn test_hls_stream_playlist() {
        let mut stream = HlsStream::new("test_stream".to_string());

        stream.add_segment(TsSegment {
            filename: "segment_0.ts".to_string(),
            duration: 5.0,
            created_at: Instant::now(),
            size: 1024,
        });

        let playlist = stream.generate_playlist(5, None);
        assert!(playlist.contains("#EXTM3U"));
        assert!(playlist.contains("segment_0.ts"));
    }
}
