//! / 视频服务启动模块
// 负责初始化和启动所有视频相关服务

use super::{
    config::VideoConfig,
    gb28181_stream::Gb28181StreamHandler,
    jt1078::stream::Jt1078StreamHandler,
    recording::RecordingManager,
    sip_server::Gb28181SipServer,
    stream_monitor::{AlertLevel, StreamMediaMonitor},
    video_manager::VideoStreamManager,
};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};

/// 视频服务实例
///
/// 统一管理所有视频相关功能,包括:
/// - JT1078协议视频流处理
/// - GB28181协议视频流处理
/// - 视频流转码(HLS、FLV、RTMP等)
/// - 视频录制和回放
/// - WebSocket实时视频推送
///
/// # 功能特性
/// - 支持多种视频协议(JT1078、GB28181、RTMP、RTSP)
/// - 自动视频流转码
/// - 多格式输出(HLS、HTTP-FLV、RTMP)
/// - 实时WebSocket推送
/// - 云端录制和回放
/// - 高并发支持
///
/// # 性能优化
/// - 异步非阻塞设计
/// - 连接池管理
/// - 视频帧批处理
/// - 内存高效管理
///
/// # 示例
/// ```ignore
/// let service = VideoService::from_env()?;
/// service.start().await?;
///
/// // 创建视频流
/// let stream_id = service.stream_manager.create_stream("device001", 1, StreamType::JT1078).await?;
///
/// // 停止服务
/// service.stop().await?;
/// ```
#[derive(Clone)]
pub struct VideoService {
    /// 配置
    pub config: VideoConfig,
    /// 视频流管理器
    pub stream_manager: Arc<VideoStreamManager>,
    /// JT1078流处理器
    pub jt1078_handler: Arc<Jt1078StreamHandler>,
    /// GB28181流处理器
    pub gb28181_handler: Arc<Gb28181StreamHandler>,
    /// GB28181 SIP服务器
    pub sip_server: Arc<Gb28181SipServer>,
    /// 录像管理器
    pub recording_manager: Arc<RecordingManager>,
    /// 流媒体监控器（v3.0: 实时监控设备在线率/延迟/推流成功率等指标）
    pub stream_monitor: Arc<StreamMediaMonitor>,
    /// 服务运行状态
    running: Arc<RwLock<bool>>,
    /// 后台任务句柄（用于优雅关闭）
    background_tasks: Arc<tokio::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    /// P0 修复: 后台循环 shutdown 信号
    shutdown: Arc<AtomicBool>,
}

impl VideoService {
    /// 创建新的视频服务
    ///
    /// # 参数
    /// - `config`: 视频服务配置,包含所有必要的参数
    ///
    /// # 返回
    /// 成功返回初始化好的`VideoService`实例
    ///
    /// # 错误
    /// - 配置验证失败
    /// - 组件初始化失败
    ///
    /// # 示例
    /// ```ignore
    /// let config = VideoConfig {
    ///     jt1078_max_connections: 1000,
    ///     storage_path: "./recordings".to_string(),
    ///     ..Default::default()
    /// };
    /// let service = VideoService::new(config)?;
    /// ```
    pub fn new(config: VideoConfig) -> Result<Self, String> {
        // 验证配置
        config.validate()?;

        // 创建视频流管理器
        let stream_manager = Arc::new(VideoStreamManager::new());

        // 创建JT1078处理器
        // Phase 3: 纯协议解析器，无需容量配置（GOP 缓存由 media_hub::GopCache 统一管理）
        let jt1078_handler = Arc::new(Jt1078StreamHandler::new());

        // 创建GB28181处理器
        let gb28181_handler = Arc::new(Gb28181StreamHandler::new(
            config.gb28181.sip_port,
            config.gb28181.rtp_port_start,
            config.gb28181.rtp_port_end,
        ));

        // 创建GB28181 SIP服务器
        let sip_server = Arc::new(Gb28181SipServer::new(config.gb28181.clone()));

        // 创建录像管理器
        let recording_config = super::recording::RecordingConfig {
            storage_root: config.storage_path.clone(),
            ..Default::default()
        };
        let recording_manager = Arc::new(RecordingManager::new(recording_config));

        // 创建流媒体监控器（v3.0: 绑定视频流管理器以获取实时帧率）
        let stream_monitor = Arc::new(StreamMediaMonitor::with_video_manager(
            std::time::Duration::from_secs(10),
            stream_manager.clone(),
        ));

        Ok(Self {
            config,
            stream_manager,
            jt1078_handler,
            gb28181_handler,
            sip_server,
            recording_manager,
            stream_monitor,
            running: Arc::new(RwLock::new(false)),
            background_tasks: Arc::new(tokio::sync::Mutex::new(Vec::new())),
            shutdown: Arc::new(AtomicBool::new(false)),
        })
    }

    /// 运行时注入数据库连接池，使SIP Server可以回退查询vehicles表自动注册设备
    pub async fn set_db_pool(&self, pool: sqlx::PgPool) {
        self.sip_server.set_db_pool(pool).await;
    }

    /// 从环境变量创建视频服务
    ///
    /// 从以下环境变量读取配置:
    /// - `JT1078_MAX_CONNECTIONS`: 最大JT1078连接数
    /// - `JT1078_BUFFER_SIZE`: JT1078缓冲区大小
    /// - `GB28181_SIP_PORT`: GB28181 SIP端口
    /// - `VIDEO_STORAGE_PATH`: 视频存储路径
    ///
    /// # 返回
    /// 成功返回初始化好的`VideoService`实例
    ///
    /// # 错误
    /// - 环境变量读取失败
    /// - 配置验证失败
    pub fn from_env() -> Result<Self, String> {
        let config = VideoConfig::from_env();
        Self::new(config)
    }

    /// 启动视频服务
    ///
    /// 启动所有视频相关服务,包括:
    /// - JT1078监听器
    /// - GB28181 SIP服务器
    /// - 录像管理器
    /// - 视频流转码器
    ///
    /// # 返回
    /// 成功返回`Ok(())`,服务开始运行
    ///
    /// # 错误
    /// - 服务已经在运行
    /// - 端口绑定失败
    /// - 组件启动失败
    ///
    /// # 示例
    /// ```ignore
    /// service.start().await?;
    /// tracing::info!("Video service started successfully");
    /// ```
    pub async fn start(&self) -> Result<(), String> {
        let mut running = self.running.write().await;
        if *running {
            return Err("Video service is already running".to_string());
        }

        info!("Starting video streaming service...");

        // JT1078监听器由协议处理器(init/protocol_handlers/jt1078.rs)启动，这里跳过
        // 避免端口绑定冲突
        if self.config.jt1078.enabled {
            info!("JT1078 listener is managed by protocol handler, skipping here");
        } else {
            info!("JT1078 is disabled");
        }

        // GB28181 SIP服务器由协议处理器(init/protocol_handlers/gb28181.rs)启动，这里跳过
        // 避免端口绑定冲突
        if self.config.gb28181.enabled {
            info!("GB28181 SIP server is managed by protocol handler, skipping here");
        } else {
            info!("GB28181 is disabled");
        }

        // 启动定时任务
        self.start_background_tasks().await;

        *running = true;
        info!("Video service started successfully");

        Ok(())
    }

    /// 停止视频服务
    pub async fn stop(&self) -> Result<(), String> {
        let mut running = self.running.write().await;
        if !*running {
            return Err("Video service is not running".to_string());
        }

        info!("Stopping video streaming service...");

        // P0 修复: 发送 shutdown 信号给所有后台循环
        self.shutdown.store(true, Ordering::SeqCst);

        // 停止GB28181 SIP服务器
        self.sip_server.stop().await;

        // 停止所有视频流
        self.stream_manager.stop_all_streams().await;

        // P0 修复: 等待后台任务退出（最多 5秒）
        let mut tasks = self.background_tasks.lock().await;
        for handle in tasks.drain(..) {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), handle).await;
        }

        *running = false;
        info!("Video service stopped");

        Ok(())
    }

    /// 检查服务是否在运行
    pub async fn is_running(&self) -> bool {
        *self.running.read().await
    }

    /// 启动后台任务
    async fn start_background_tasks(&self) {
        let shutdown = self.shutdown.clone();

        // 后台任务1: 清理过期流
        let stream_manager = self.stream_manager.clone();
        let interval = tokio::time::Duration::from_secs(60);
        let s1 = shutdown.clone();
        let h1 = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            loop {
                ticker.tick().await;
                if s1.load(Ordering::Relaxed) {
                    break;
                }
                let before = stream_manager.get_statistics().await.total_streams;
                stream_manager.cleanup_inactive_streams().await;
                let after = stream_manager.get_statistics().await.total_streams;
                if before != after {
                    info!(
                        "Cleaned up {} inactive streams (inactivity timeout: {}s)",
                        before - after,
                        interval.as_secs()
                    );
                }
            }
        });

        // 后台任务2: 流媒体监控指标更新 + 告警检测（v3.0: 每10秒更新）
        let monitor = self.stream_monitor.clone();
        let s2 = shutdown.clone();
        let h2 = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(tokio::time::Duration::from_secs(10));
            loop {
                ticker.tick().await;
                if s2.load(Ordering::Relaxed) {
                    break;
                }
                monitor.update_metrics().await;

                let alerts = monitor.get_alerts().await;
                for alert in alerts {
                    match alert.level {
                        AlertLevel::Critical => {
                            warn!(
                                "[Monitor CRITICAL] {}: {} (当前={:.2}, 阈值={:.2})",
                                alert.metric, alert.message, alert.value, alert.threshold
                            );
                        },
                        AlertLevel::Warning => {
                            warn!(
                                "[Monitor WARNING] {}: {} (当前={:.2}, 阈值={:.2})",
                                alert.metric, alert.message, alert.value, alert.threshold
                            );
                        },
                        AlertLevel::Info => {
                            info!("[Monitor INFO] {}: {}", alert.metric, alert.message);
                        },
                    }
                }
            }
        });

        // 后台任务3: 清理过期监控数据（v3.0: 每5分钟）
        let monitor2 = self.stream_monitor.clone();
        let s3 = shutdown.clone();
        let h3 = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(tokio::time::Duration::from_secs(300));
            loop {
                ticker.tick().await;
                if s3.load(Ordering::Relaxed) {
                    break;
                }
                monitor2.cleanup_expired_data().await;
            }
        });

        // 输出统计信息（原task）
        let stream_manager2 = self.stream_manager.clone();
        let s4 = shutdown.clone();
        let h4 = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(tokio::time::Duration::from_secs(300));
            loop {
                ticker.tick().await;
                if s4.load(Ordering::Relaxed) {
                    break;
                }
                let stats = stream_manager2.get_statistics().await;
                info!("Video service statistics: {:?}", stats);
            }
        });

        // P0 修复: 保存句柄以便优雅关闭
        let mut tasks = self.background_tasks.lock().await;
        tasks.push(h1);
        tasks.push(h2);
        tasks.push(h3);
        tasks.push(h4);
    }
}

/// 创建并启动视频服务(便捷函数)
pub async fn create_and_start_video_service() -> Result<Arc<VideoService>, String> {
    let service = Arc::new(VideoService::from_env()?);
    service.start().await?;
    Ok(service)
}
