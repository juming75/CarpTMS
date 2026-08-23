//! / 日志配置模块
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::fs;
use tokio::sync::RwLock;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};
use uuid::Uuid;

// 日志配置选项
pub struct LogConfig {
    pub log_directory: PathBuf,
    pub rotation: Rotation,
    pub enable_json: bool,
    pub enable_console: bool,
    pub log_level: String,
    pub max_log_files: usize,
    pub enable_sampling: bool,
    pub sampling_ratio: f64,
    pub enable_request_tracing: bool,
    pub enable_structured_logging: bool,
    pub enable_performance_logging: bool,
    pub max_file_size_mb: u64,
    /// ⚠️ 日志总容量上限（字节），超过则从最旧日志文件开始删除，直到低于上限。
    /// 默认 5_000_000_000 (5 GB)
    pub max_total_log_bytes: u64,
    /// ⚠️ 容量清理时保留的最少天数（即使超过 max_total_log_bytes 也不删除这几天的日志）
    /// 默认 2 天
    pub min_keep_days: u32,
}

/// 日志上下文管理器
#[derive(Debug, Clone)]
pub struct LogContextManager {
    context: Arc<RwLock<Option<LogContext>>>,
}

/// 日志上下文
#[derive(Debug, Clone)]
pub struct LogContext {
    pub request_id: String,
    pub user_id: Option<String>,
    pub endpoint: Option<String>,
    pub method: Option<String>,
    pub client_ip: Option<String>,
    pub correlation_id: Option<String>,
}

impl LogContext {
    /// 创建新的日志上下文
    pub fn new() -> Self {
        Self {
            request_id: Uuid::new_v4().to_string(),
            user_id: None,
            endpoint: None,
            method: None,
            client_ip: None,
            correlation_id: None,
        }
    }

    /// 从请求ID创建日志上下文
    pub fn with_request_id(request_id: &str) -> Self {
        Self {
            request_id: request_id.to_string(),
            user_id: None,
            endpoint: None,
            method: None,
            client_ip: None,
            correlation_id: None,
        }
    }
}

impl Default for LogContext {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for LogContextManager {
    fn default() -> Self {
        Self {
            context: Arc::new(RwLock::new(None)),
        }
    }
}

impl LogContextManager {
    /// 创建新的日志上下文管理器
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置日志上下文
    pub async fn set_context(&self, context: LogContext) {
        let mut ctx = self.context.write().await;
        *ctx = Some(context);
    }

    /// 获取当前日志上下文
    pub async fn get_context(&self) -> Option<LogContext> {
        let ctx = self.context.read().await;
        ctx.clone()
    }

    /// 清除日志上下文
    pub async fn clear_context(&self) {
        let mut ctx = self.context.write().await;
        *ctx = None;
    }

    /// 创建带上下文的日志记录器
    pub async fn create_span(&self, _name: &str) -> tracing::Span {
        let context = self.get_context().await;
        if let Some(ctx) = context {
            tracing::info_span!(
                "request",
                request_id = ctx.request_id,
                user_id = ctx.user_id.unwrap_or("unknown".to_string()),
                endpoint = ctx.endpoint.unwrap_or("unknown".to_string()),
                method = ctx.method.unwrap_or("unknown".to_string()),
                client_ip = ctx.client_ip.unwrap_or("unknown".to_string()),
                correlation_id = ctx.correlation_id.unwrap_or("unknown".to_string()),
            )
        } else {
            tracing::info_span!("request")
        }
    }
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            log_directory: PathBuf::from("./logs"),
            rotation: Rotation::DAILY,
            enable_json: true,
            enable_console: true,
            log_level: "info".to_string(),
            // ⚠️ 强制规则：日志只保留最近 3 天（用户规范）
            max_log_files: 3,
            enable_sampling: false,
            sampling_ratio: 1.0,
            enable_request_tracing: true,
            enable_structured_logging: true,
            enable_performance_logging: false,
            // ⚠️ 降低单文件上限防止单个日志过大
            max_file_size_mb: 200,
            // ⚠️ 日志总容量上限 5GB，超过则从最旧文件开始删除（循环覆盖）
            max_total_log_bytes: 5_000_000_000,
            // ⚠️ 最少保留最近 2 天日志（极端情况下不能全删光）
            min_keep_days: 2,
        }
    }
}

/// 初始化日志系统
pub async fn init_logging(config: LogConfig) -> io::Result<()> {
    // 创建日志目录
    fs::create_dir_all(&config.log_directory).await?;

    // 创建滚动日志文件输出
    let rotation = config.rotation;
    let log_directory = config.log_directory;
    let file_appender = RollingFileAppender::new(rotation.clone(), &log_directory, "tms-server");
    // [Phase1-生产修复] 非阻塞写入：同步 RollingFileAppender 会在磁盘变慢时
    // 阻塞 tokio worker（每条日志一次同步写 + 全局锁），导致 8988 业务循环
    // 事件出队滞后 ~10s、actix worker 饿死（/api/ports/stats 挂起）。
    // non_blocking 内部用专用线程写盘，缓冲区满时丢弃日志而非阻塞业务线程。
    let (file_writer, _file_guard) = tracing_appender::non_blocking(file_appender);

    // 创建错误日志文件输出
    let error_appender =
        RollingFileAppender::new(rotation.clone(), &log_directory, "tms-server-error");
    let (error_writer, _error_guard) = tracing_appender::non_blocking(error_appender);

    // WorkerGuard 必须存活整个进程生命周期，否则后台写线程退出导致日志丢失
    Box::leak(Box::new(_file_guard));
    Box::leak(Box::new(_error_guard));

    // 创建性能日志文件输出(如果启用)
    let performance_writer = if config.enable_performance_logging {
        let appender = RollingFileAppender::new(
            rotation.clone(),
            &log_directory,
            "tms-server-performance",
        );
        let (writer, guard) = tracing_appender::non_blocking(appender);
        Box::leak(Box::new(guard));
        Some(writer)
    } else {
        None
    };

    // 创建基础日志格式
    let file_layer = if config.enable_json {
        tracing_subscriber::fmt::layer()
            .with_writer(file_writer)
            .with_ansi(false)
            .with_level(true)
            .with_target(true)
            .with_thread_ids(true)
            .with_thread_names(true)
            .with_span_events(FmtSpan::ACTIVE) // P4.3: 将 span 字段（trace_id等）注入每个日志事件
            .json()
            .boxed()
    } else {
        tracing_subscriber::fmt::layer()
            .with_writer(file_writer)
            .with_ansi(false)
            .with_level(true)
            .with_target(true)
            .with_thread_ids(true)
            .with_thread_names(true)
            .pretty()
            .boxed()
    };

    // 创建错误日志格式
    let error_layer = if config.enable_json {
        tracing_subscriber::fmt::layer()
            .with_writer(error_writer)
            .with_ansi(false)
            .with_level(true)
            .with_target(true)
            .with_thread_ids(true)
            .with_thread_names(true)
            .json()
            .with_filter(tracing_subscriber::filter::LevelFilter::ERROR)
            .boxed()
    } else {
        tracing_subscriber::fmt::layer()
            .with_writer(error_writer)
            .with_ansi(false)
            .with_level(true)
            .with_target(true)
            .with_thread_ids(true)
            .with_thread_names(true)
            .pretty()
            .with_filter(tracing_subscriber::filter::LevelFilter::ERROR)
            .boxed()
    };

    // 创建性能日志格式(如果启用)
    let performance_layer = performance_writer.map(|writer| {
        tracing_subscriber::fmt::layer()
            .with_writer(writer)
            .with_ansi(false)
            .with_level(true)
            .with_target(true)
            .boxed()
    });

    // 创建控制台输出层
    let console_layer = tracing_subscriber::fmt::layer().with_ansi(true).boxed();

    // 创建环境过滤器
    // ⚠️ 用户规范：优先使用 RUST_LOG 环境变量（包含模块级精细配置）
    //   - 全局默认 warn，仅5类有价值模块提升至 info
    //   - 若环境变量未设置，则使用 config.log_level 作为兜底
    let env_filter = if let Ok(rust_log_val) = std::env::var("RUST_LOG") {
        // 环境变量已设置（包含模块级精细过滤），直接使用
        EnvFilter::new(rust_log_val)
    } else {
        // 兜底：使用 config.log_level + actix_web/sqlx 默认值
        EnvFilter::new(format!(
            "{},actix_web={},sqlx={}",
            config.log_level,
            if config.log_level == "debug" {
                "debug"
            } else {
                "warn"
            },
            if config.log_level == "debug" {
                "debug"
            } else {
                "warn"
            }
        ))
    };

    // 创建订阅者（Phase 4.3: 添加 TraceContextLayer 实现全链路 trace_id）
    // 注意：performance_layer 和 console_layer 为 None 时不应 fallback 到默认 fmt layer，
    // 否则会创建无 writer 的 layer（默认写 stdout），导致每条日志在 stdout 上重复输出2次。
    // tracing_subscriber 对 Option<L> 实现了 Layer<S>，None 时自动跳过。
    let subscriber = tracing_subscriber::registry()
        .with(env_filter)
        .with(crate::monitoring::tracing::TraceContextLayer)
        .with(file_layer)
        .with(error_layer)
        .with(performance_layer)
        .with(if config.enable_console { Some(console_layer) } else { None })
        // 内存环形日志缓冲区：供 /api/admin/logs 实时日志流端点读取
        .with(crate::monitoring::log_buffer::LogBufferLayer);

    // 初始化订阅者
    subscriber.try_init().map_err(io::Error::other)?;

    // 启动日志清理后台任务（每小时检查一次）—— 用新的"总容量 5GB 上限 + keep days 兜底"替代原来的 cleanup_old_logs
    let log_dir = log_directory.clone();
    let max_total_bytes = config.max_total_log_bytes;
    let min_keep_days = config.min_keep_days;
    // 原 3 天 / 单文件 200MB 策略仍然在 enforce_log_retention 内部通过"日期判断 + max_size_mb 截断"组合生效
    let max_files_compat = config.max_log_files;
    let max_size_mb_compat = config.max_file_size_mb;
    tokio::spawn(async move {
        // 启动时先立刻执行一次，避免启动瞬间磁盘已爆满
        match enforce_log_retention(
            log_dir.to_string_lossy().as_ref(),
            max_total_bytes,
            min_keep_days,
        )
        .await
        {
            Ok(()) => {}
            Err(e) => tracing::warn!(
                "[LogRetention] Initial enforce (startup) failed, will retry in worker: {}",
                e
            ),
        }
        // 原逻辑：兼容 300s 后开始周期性执行
        tokio::time::sleep(Duration::from_secs(300)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        loop {
            interval.tick().await;
            // 1) 新的容量治理（5GB）
            if let Err(e) = enforce_log_retention(
                log_dir.to_string_lossy().as_ref(),
                max_total_bytes,
                min_keep_days,
            )
            .await
            {
                tracing::warn!("[LogRetention] Worker tick failed: {}", e);
            }
            // 2) 兼容原 3 天 + 单文件 200MB 截断逻辑（不冲突，做双保险兜底）
            if let Err(e) = cleanup_old_logs(&log_dir, max_files_compat, max_size_mb_compat).await
            {
                tracing::warn!("[LogCleanup] Legacy cleanup failed: {}", e);
            }
        }
    });

    // 记录初始化信息
    tracing::info!("Logging initialized successfully");
    tracing::info!("Log directory: {:?}", log_directory);
    tracing::info!("Rotation: {:?}", rotation);
    tracing::info!("JSON format: {:?}", config.enable_json);
    tracing::info!("Console output: {:?}", config.enable_console);
    tracing::info!("Log level: {:?}", config.log_level);
    tracing::info!(
        "Max log files: {} days, Max file size: {} MB",
        config.max_log_files,
        config.max_file_size_mb
    );
    tracing::info!("Request tracing: {:?}", config.enable_request_tracing);
    tracing::info!("Structured logging: {:?}", config.enable_structured_logging);
    tracing::info!(
        "Performance logging: {:?}",
        config.enable_performance_logging
    );

    Ok(())
}

/// 从环境变量加载日志配置
pub fn load_log_config_from_env() -> LogConfig {
    let mut config = LogConfig::default();

    // 从环境变量加载日志目录
    if let Ok(dir) = std::env::var("LOG_DIRECTORY") {
        config.log_directory = PathBuf::from(dir);
    }

    // 从环境变量加载日志轮转策略
    if let Ok(rotation) = std::env::var("LOG_ROTATION") {
        config.rotation = match rotation.to_lowercase().as_str() {
            "hourly" => Rotation::HOURLY,
            "daily" => Rotation::DAILY,
            "never" => Rotation::NEVER,
            _ => Rotation::DAILY,
        };
    }

    // 从环境变量加载是否启用JSON格式
    if let Ok(enable_json) = std::env::var("LOG_JSON") {
        config.enable_json = enable_json.to_lowercase() == "true";
    }

    // 从环境变量加载是否启用控制台输出
    if let Ok(enable_console) = std::env::var("LOG_CONSOLE") {
        config.enable_console = enable_console.to_lowercase() == "true";
    }

    // 从环境变量加载日志级别
    if let Ok(log_level) = std::env::var("LOG_LEVEL") {
        config.log_level = log_level;
    }

    // 从环境变量加载最大日志文件数
    if let Ok(max_files) = std::env::var("LOG_MAX_FILES") {
        if let Ok(max_files) = max_files.parse::<usize>() {
            config.max_log_files = max_files;
        }
    }

    // 从环境变量加载是否启用采样
    if let Ok(enable_sampling) = std::env::var("LOG_SAMPLING_ENABLED") {
        config.enable_sampling = enable_sampling.to_lowercase() == "true";
    }

    // 从环境变量加载采样率
    if let Ok(sampling_ratio) = std::env::var("LOG_SAMPLING_RATIO") {
        if let Ok(sampling_ratio) = sampling_ratio.parse::<f64>() {
            config.sampling_ratio = sampling_ratio;
        }
    }

    // 从环境变量加载请求追踪设置
    if let Ok(enable_tracing) = std::env::var("LOG_ENABLE_REQUEST_TRACING") {
        config.enable_request_tracing = enable_tracing.to_lowercase() == "true";
    }

    // 从环境变量加载结构化日志设置
    if let Ok(enable_structured) = std::env::var("LOG_ENABLE_STRUCTURED_LOGGING") {
        config.enable_structured_logging = enable_structured.to_lowercase() == "true";
    }

    // 从环境变量加载性能日志设置
    if let Ok(enable_performance) = std::env::var("LOG_ENABLE_PERFORMANCE_LOGGING") {
        config.enable_performance_logging = enable_performance.to_lowercase() == "true";
    }

    // 从环境变量加载单文件最大大小(MB)
    if let Ok(max_size) = std::env::var("LOG_MAX_FILE_SIZE_MB") {
        if let Ok(max_size) = max_size.parse::<u64>() {
            config.max_file_size_mb = max_size;
        }
    }

    // 从环境变量加载日志总容量上限(GB) — 可选，默认 5GB（5_000_000_000 bytes）
    if let Ok(max_gb) = std::env::var("LOG_MAX_TOTAL_GB") {
        if let Ok(gb) = max_gb.parse::<f64>() {
            config.max_total_log_bytes = ((gb.max(0.1)) * 1_000_000_000.0) as u64;
        }
    }
    // 从环境变量加载日志总容量上限(字节) — 比 GB 优先级更高
    if let Ok(max_bytes) = std::env::var("LOG_MAX_TOTAL_BYTES") {
        if let Ok(b) = max_bytes.parse::<u64>() {
            config.max_total_log_bytes = b;
        }
    }
    // 从环境变量加载最小保留天数(容量清理时也不删除最近几天)
    if let Ok(days) = std::env::var("LOG_MIN_KEEP_DAYS") {
        if let Ok(d) = days.parse::<u32>() {
            config.min_keep_days = d.max(1);
        }
    }

    config
}

/// 便捷的日志记录函数
pub mod logging {

    /// 记录信息级日志
    #[macro_export]
    macro_rules! info {
        ($($arg:tt)*) => {
            tracing::info!($($arg)*);
        };
    }

    /// 记录调试级日志
    #[macro_export]
    macro_rules! debug {
        ($($arg:tt)*) => {
            tracing::debug!($($arg)*);
        };
    }

    /// 记录警告级日志
    #[macro_export]
    macro_rules! warn {
        ($($arg:tt)*) => {
            tracing::warn!($($arg)*);
        };
    }

    /// 记录错误级日志
    #[macro_export]
    macro_rules! error {
        ($($arg:tt)*) => {
            tracing::error!($($arg)*);
        };
    }

    /// 记录跟踪级日志
    #[macro_export]
    macro_rules! trace {
        ($($arg:tt)*) => {
            tracing::trace!($($arg)*);
        };
    }

    /// 记录性能日志
    pub fn performance(message: &str, duration_ms: u64, operation: &str) {
        tracing::info!(
            message,
            duration_ms = duration_ms,
            operation = operation,
            log_type = "performance"
        );
    }

    /// 记录请求日志
    pub fn request(method: &str, path: &str, status: u16, duration_ms: u64, client_ip: &str) {
        tracing::info!(
            "Request completed: {} {} {} {}ms {} {}",
            method,
            path,
            status,
            duration_ms,
            client_ip,
            "request"
        );
    }

    /// 记录数据库操作日志
    pub fn database_operation(operation: &str, table: &str, duration_ms: u64, success: bool) {
        tracing::info!(
            "Database operation: {} {} {}ms {} {}",
            operation,
            table,
            duration_ms,
            success,
            "database"
        );
    }

    /// 记录缓存操作日志
    pub fn cache_operation(operation: &str, key: &str, duration_ms: u64, success: bool) {
        tracing::info!(
            "Cache operation: {} {} {}ms {} {}",
            operation,
            key,
            duration_ms,
            success,
            "cache"
        );
    }
}

/// 发送调试事件到 Trae Debug Server（仅当 DEBUG_SERVER_URL 设置时）
/// 用于 video-center-connecting 调试会话，验证 JT1078 视频流链路
pub fn debug_event(hypothesis_id: &str, message: &str, payload: serde_json::Value) {
    use std::sync::OnceLock;
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

    let Ok(url) = std::env::var("DEBUG_SERVER_URL") else {
        return;
    };
    let session_id = std::env::var("DEBUG_SESSION_ID").unwrap_or_default();
    let event = serde_json::json!({
        "sessionId": session_id,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "hypothesisId": hypothesis_id,
        "message": message,
        "payload": payload,
    });

    let client = CLIENT.get_or_init(reqwest::Client::new);
    let client = client.clone();
    let hypothesis_id = hypothesis_id.to_string();
    tokio::spawn(async move {
        let _ = client
            .post(&url)
            .json(&event)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .map_err(|e| {
                tracing::debug!(
                    "[debug-event] failed to send hypothesis {}: {}",
                    hypothesis_id,
                    e
                );
            });
    });
}

/// 清理旧日志文件 + 视频/GPS 临时数据 （用户规范：日志3天，视频2天，GPS历史5天）
///
/// [BUG FIX] 此前实现会把过大的 tms-server.YYYY-MM-DD 文件 rename 为
/// tms-server.YYYY-MM-DD.YYYYMMDD-HHMMSS，下次清理又会 rename 成"时间戳+时间戳"
/// 的巨大累积文件，累计导致 65GB+ 的异常日志无法回收。
/// 现改为：
/// 1. 从文件名解析 YYYY-MM-DD 或 YYYYMMDD 生成"实际日志日期"，超过 keep_days 一律删除
/// 2. 不做任何 rename —— RollingFileAppender 自己会 DAILY/HOURLY rotate
/// 3. 当前正在写入的"今天日志"超过 max_size_mb 时，仅截断（fs::OpenOptions 写 0），
///    让 RollingFileAppender 继续写入新句柄而不会产生"多时间戳垃圾文件"
/// 4. 额外清理同级视频目录（只保留 2 天），避免单独 cron 漏配
async fn cleanup_old_logs(log_dir: &PathBuf, keep_days: usize, max_size_mb: u64) -> io::Result<()> {
    use chrono::{Local, NaiveDate};

    let today = Local::now().date_naive();
    let keep_date_cutoff = today - chrono::Duration::days(std::cmp::max(keep_days, 1) as i64 - 1);

    /// 从文件名提取日期（支持 tms-server.2026-08-05 或 stdout-20260803T... 或带多时间戳后缀）
    fn parse_date_from_name(name: &str) -> Option<NaiveDate> {
        fn regex_captures<'a>(s: &'a str, re: &str) -> Option<regex::Captures<'a>> {
            regex::Regex::new(re).ok().and_then(|r| r.captures(s))
        }
        // pattern 1: YYYY-MM-DD
        if let Some(caps) = regex_captures(name, r"(\d{4})-(\d{2})-(\d{2})") {
            let y: i32 = caps[1].parse().ok()?;
            let m: u32 = caps[2].parse().ok()?;
            let d: u32 = caps[3].parse().ok()?;
            if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
                return Some(dt);
            }
        }
        // pattern 2: YYYYMMDD (possibly followed by T)
        if let Some(caps) = regex_captures(name, r"(\d{4})(\d{2})(\d{2})") {
            let y: i32 = caps[1].parse().ok()?;
            let m: u32 = caps[2].parse().ok()?;
            let d: u32 = caps[3].parse().ok()?;
            if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
                return Some(dt);
            }
        }
        None
    }

    // ---------- A. 日志目录清理 ----------
    if log_dir.exists() {
        let mut entries = fs::read_dir(log_dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

            // 跳过非日志文件（只处理 tms-server* 、tms-server-error* 、stdout-* 、carptms.*）
            let is_log_file = file_name.starts_with("tms-server")
                || file_name.starts_with("stdout-")
                || file_name.starts_with("carptms.")
                || file_name.ends_with(".log");
            if !is_log_file {
                continue;
            }

            let mut should_delete = false;
            // 策略1：按文件名中的日期判断
            if let Some(d) = parse_date_from_name(file_name) {
                if d < keep_date_cutoff {
                    should_delete = true;
                }
            }
            // 策略2：文件名无日期时，按 mtime 判断（>= keep_days + 1 保险）
            if !should_delete {
                if let Ok(md) = entry.metadata().await {
                    if let Ok(mtime) = md.modified() {
                        let age_days = mtime.elapsed().map(|d| d.as_secs() / 86400).unwrap_or(0);
                        if age_days > keep_days as u64 {
                            should_delete = true;
                        }
                    }
                }
            }
            // 策略3：超大"当前日志文件"——直接截断（不 rename，避免多时间戳累积）
            if !should_delete {
                if let Ok(md) = entry.metadata().await {
                    let size_mb = md.len() / (1024 * 1024);
                    if size_mb > max_size_mb {
                        // 仅对"包含今天日期"或"当前写入文件（tms-server 无日期后缀）"执行截断
                        let is_current = {
                            let d_opt = parse_date_from_name(file_name);
                            d_opt.map(|d| d == today).unwrap_or(true)
                        };
                        if is_current {
                            tracing::warn!(
                                "[LogCleanup] Truncating oversized current log {:?} ({}MB > {}MB)",
                                path,
                                size_mb,
                                max_size_mb
                            );
                            // 用 create=true/truncate=true 打开即截断（RollingFileAppender会继续append新句柄）
                            let _ = fs::OpenOptions::new()
                                .write(true)
                                .create(true)
                                .truncate(true)
                                .open(&path)
                                .await;
                            continue;
                        } else {
                            // 非今天的超大历史文件：直接删
                            should_delete = true;
                        }
                    }
                }
            }

            if should_delete {
                tracing::info!("[LogCleanup] Removing {:?}", file_name);
                let _ = fs::remove_file(&path).await;
            }
        }
    }

    // ---------- B. 视频目录清理（只保留最近 2 天，用户规范）----------
    let video_keep_cutoff = today - chrono::Duration::days(1); // >= 前天
    let video_dirs = [
        log_dir
            .parent()
            .map(|p| p.join("video"))
            .unwrap_or_else(|| PathBuf::from("./video")),
        log_dir
            .parent()
            .map(|p| p.join("videos"))
            .unwrap_or_else(|| PathBuf::from("./videos")),
        log_dir
            .parent()
            .map(|p| p.join("hls"))
            .unwrap_or_else(|| PathBuf::from("./hls")),
        log_dir
            .parent()
            .map(|p| p.join("recordings"))
            .unwrap_or_else(|| PathBuf::from("./recordings")),
        PathBuf::from("D:\\CarpTMS\\video"),
        PathBuf::from("D:\\CarpTMS\\videos"),
    ];
    for vd in &video_dirs {
        if !vd.exists() {
            continue;
        }
        if let Ok(mut readdir) = fs::read_dir(vd).await {
            while let Ok(Some(entry)) = readdir.next_entry().await {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_video = matches!(
                    ext.as_str(),
                    "flv"
                        | "mp4"
                        | "ts"
                        | "m3u8"
                        | "h264"
                        | "aac"
                        | "mkv"
                        | "webm"
                        | "jpg"
                        | "jpeg"
                        | "png"
                );
                if !is_video {
                    continue;
                }
                let mut del = false;
                if let Ok(md) = entry.metadata().await {
                    if let Ok(mtime) = md.modified() {
                        let days = mtime.elapsed().map(|d| d.as_secs() / 86400).unwrap_or(0);
                        if days > 2 {
                            del = true;
                        }
                    }
                }
                // 文件名日期判断兜底
                if !del {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        if let Some(d) = parse_date_from_name(name) {
                            if d < video_keep_cutoff {
                                del = true;
                            }
                        }
                    }
                }
                if del {
                    let _ = fs::remove_file(&p).await;
                }
            }
        }
    }

    Ok(())
}

// ============================================================
// [LogRetention] 日志总容量治理（5GB 上限 + 最旧优先清理）
// ============================================================

/// 从文件名提取日期（支持 tms-server.2026-08-05 或 YYYYMMDD 等）
/// 解析失败返回 None，调用方用 mtime 兜底。
pub(crate) fn parse_date_from_log_name(name: &str) -> Option<chrono::NaiveDate> {
    use chrono::NaiveDate;
    // pattern 1: YYYY-MM-DD
    if let Some(caps) = regex_captures_internal(name, r"(\d{4})-(\d{2})-(\d{2})") {
        let y: i32 = caps[1].parse().ok()?;
        let m: u32 = caps[2].parse().ok()?;
        let d: u32 = caps[3].parse().ok()?;
        if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
            return Some(dt);
        }
    }
    // pattern 2: YYYYMMDD (possibly followed by T)
    if let Some(caps) = regex_captures_internal(name, r"(\d{4})(\d{2})(\d{2})") {
        let y: i32 = caps[1].parse().ok()?;
        let m: u32 = caps[2].parse().ok()?;
        let d: u32 = caps[3].parse().ok()?;
        if let Some(dt) = NaiveDate::from_ymd_opt(y, m, d) {
            return Some(dt);
        }
    }
    None
}

fn regex_captures_internal<'a>(s: &'a str, re: &str) -> Option<regex::Captures<'a>> {
    regex::Regex::new(re).ok().and_then(|r| r.captures(s))
}

struct LogFileEntry {
    path: PathBuf,
    size: u64,
    /// date 优先用文件名提取，失败则用 mtime 转成的日期
    date: chrono::NaiveDate,
    mtime: std::time::SystemTime,
}

/// 日志容量治理 — 扫描目录下所有日志文件，
/// 总容量超过 max_bytes 时从**最旧**日志开始删除，直到低于上限；
/// 最近 keep_days 天的日志永远不删除（极端磁盘不足时的兜底保留）。
///
/// # 匹配的文件
/// - 文件名以 `tms-server` 开头（含 tms-server.2026-08-13、tms-server-error.2026-08-13、tms-server-performance.* 等）
/// - 文件名以 `.log` 结尾（兼容历史遗留文件）
///
/// # 不删除的保留保护
/// 1. 日期 >= today - keep_days + 1 的文件永远跳过；
/// 2. 如果所有候选（非保护）文件都删完后仍超上限，会 warn 并停止，不再进一步删最近几天的。
pub async fn enforce_log_retention(
    log_dir: &str,
    max_bytes: u64,
    keep_days: u32,
) -> io::Result<()> {
    use chrono::{Local, NaiveDate};

    let dir = PathBuf::from(log_dir);
    if !dir.exists() {
        // 目录不存在视为 OK — 启动早期目录还没建
        tracing::info!(
            "[LogRetention] Directory {:?} does not exist, skip retention (max={} bytes, keep_days={})",
            dir, max_bytes, keep_days
        );
        return Ok(());
    }

    let today = Local::now().date_naive();
    let keep_cutoff = today - chrono::Duration::days(std::cmp::max(keep_days, 1) as i64 - 1);

    // 1) 扫描 + 分类
    let mut entries: Vec<LogFileEntry> = Vec::new();
    let mut rd = fs::read_dir(&dir).await?;
    while let Some(entry) = rd.next_entry().await? {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let is_our_log = file_name.starts_with("tms-server") || file_name.ends_with(".log");
        if !is_our_log {
            continue;
        }

        let md = match entry.metadata().await {
            Ok(m) => m,
            Err(_) => continue,
        };
        let size = md.len();
        let mtime = md.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        let date: NaiveDate = parse_date_from_log_name(file_name).unwrap_or_else(|| {
            // mtime → 本地日期兜底（SystemTime -> chrono::DateTime<Local>）
            use std::time::{SystemTime, UNIX_EPOCH};
            let dur = mtime.duration_since(UNIX_EPOCH).unwrap_or_default();
            let secs = dur.as_secs() as i64;
            chrono::DateTime::<Local>::from(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64))
                .date_naive()
        });

        entries.push(LogFileEntry { path, size, date, mtime });
    }

    let total_files = entries.len();
    let total_size_before: u64 = entries.iter().map(|e| e.size).sum();
    tracing::info!(
        "[LogRetention] Scanned dir={:?} total_files={} total_before={} bytes max={} bytes keep_days={} keep_cutoff={}",
        dir, total_files, total_size_before, max_bytes, keep_days, keep_cutoff
    );

    if total_size_before <= max_bytes {
        tracing::info!(
            "[LogRetention] Done. no deletion needed ({} <= {})",
            total_size_before, max_bytes
        );
        return Ok(());
    }

    // 2) 排序：按 date 升序（最旧先删），同日期内按 mtime 升序
    entries.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.mtime.cmp(&b.mtime))
            .then_with(|| a.path.cmp(&b.path))
    });

    // 3) 逐个删最旧文件，直到 <= max_bytes；但 keep_cutoff 之前（date < keep_cutoff）的文件才允许被删
    let mut deleted_count = 0usize;
    let mut freed_bytes = 0u64;
    let mut remaining_total = total_size_before;
    let mut kept_recent_files = 0usize;

    for entry in entries.iter() {
        if remaining_total <= max_bytes {
            kept_recent_files += 1;
            continue;
        }
        // 保留保护：date >= keep_cutoff 不删除（即便超限）
        if entry.date >= keep_cutoff {
            kept_recent_files += 1;
            continue;
        }
        // 执行删除
        match fs::remove_file(&entry.path).await {
            Ok(()) => {
                deleted_count += 1;
                freed_bytes = freed_bytes.saturating_add(entry.size);
                remaining_total = remaining_total.saturating_sub(entry.size);
                tracing::info!(
                    "[LogRetention] Deleted file={:?} size={} bytes date={} (remaining_total={} / max={})",
                    entry.path.file_name().unwrap_or_default(),
                    entry.size,
                    entry.date,
                    remaining_total,
                    max_bytes
                );
            },
            Err(e) => {
                tracing::warn!(
                    "[LogRetention] Skip delete {:?}: {}",
                    entry.path.file_name().unwrap_or_default(),
                    e
                );
            },
        }
    }

    if remaining_total > max_bytes {
        tracing::warn!(
            "[LogRetention] Capacity still exceeded after deleting all eligible older files: {} > {} bytes. kept_recent_files={} (last {} days protected). Consider raising LOG_MAX_TOTAL_BYTES or reducing LOG_MIN_KEEP_DAYS.",
            remaining_total, max_bytes, kept_recent_files, keep_days
        );
    }

    tracing::info!(
        "[LogRetention] Done. deleted_files={} freed_bytes={} remaining_total={} kept_recent_files={} (last {} days protected)",
        deleted_count, freed_bytes, remaining_total, kept_recent_files, keep_days
    );
    Ok(())
}

/// 后台定时日志容量治理 worker。启动后先 sleep 5s 错开高峰期，然后每小时执行一次。
/// 返回 JoinHandle，持有它不影响 runtime 行为，仅方便外部 abort。
pub fn spawn_log_retention_worker(
    log_dir: String,
    max_bytes: u64,
    keep_days: u32,
    interval_secs: Option<u64>,
) -> tokio::task::JoinHandle<()> {
    let interval = Duration::from_secs(interval_secs.unwrap_or(3600).max(60));
    tokio::spawn(async move {
        // 错开启动高峰期，前 5 秒日志系统还在写初始化信息
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mut ticker = tokio::time::interval(interval);
        loop {
            ticker.tick().await;
            match enforce_log_retention(&log_dir, max_bytes, keep_days).await {
                Ok(()) => {}
                Err(e) => tracing::warn!("[LogRetention] Worker tick failed: {}", e),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    // 测试日志配置默认值
    #[test]
    fn test_log_config_default() {
        let config = LogConfig::default();
        assert_eq!(config.log_directory, PathBuf::from("./logs"));
        assert_eq!(config.rotation, Rotation::DAILY);
        assert!(config.enable_json); // 默认启用JSON格式
        assert!(config.enable_console);
        assert_eq!(config.log_level, "info");
        // 强制规则：日志只保留最近 3 天（用户规范）
        assert_eq!(config.max_log_files, 3);
        assert!(!config.enable_sampling);
        assert_eq!(config.sampling_ratio, 1.0);
    }

    // 测试从环境变量加载日志配置
    //
    // SAFETY: std::env::set_var/remove_var 在 Rust 1.83+ 中为 unsafe。
    // 安全性保证：此测试仅操作 LOG_* 专用环境变量，
    // 不与其他并发线程共享这些变量，测试结束后立即清理。
    #[test]
    #[allow(unsafe_code)]
    fn test_load_log_config_from_env() {
        // 设置环境变量
        unsafe {
            env::set_var("LOG_DIRECTORY", "/tmp/test_logs");
            env::set_var("LOG_ROTATION", "hourly");
            env::set_var("LOG_JSON", "true");
            env::set_var("LOG_CONSOLE", "false");
        }

        let config = load_log_config_from_env();

        assert_eq!(config.log_directory, PathBuf::from("/tmp/test_logs"));
        assert_eq!(config.rotation, Rotation::HOURLY);
        assert!(config.enable_json);
        assert!(!config.enable_console);

        // 清理环境变量
        unsafe {
            env::remove_var("LOG_DIRECTORY");
            env::remove_var("LOG_ROTATION");
            env::remove_var("LOG_JSON");
            env::remove_var("LOG_CONSOLE");
        }
    }

    // 测试日志初始化
    #[tokio::test]
    async fn test_init_logging() {
        let config = LogConfig {
            log_directory: PathBuf::from("./test_logs"),
            rotation: Rotation::DAILY,
            enable_json: false,
            enable_console: true,
            log_level: "info".to_string(),
            max_log_files: 30,
            max_file_size_mb: 500,
            enable_sampling: false,
            sampling_ratio: 1.0,
            enable_performance_logging: false,
            enable_request_tracing: false,
            enable_structured_logging: false,
            max_total_log_bytes: 5_000_000_000,
            min_keep_days: 2,
        };

        // 执行测试:初始化日志系统
        let result = init_logging(config).await;

        // 验证:日志系统应该成功初始化
        assert!(result.is_ok());

        // 清理测试日志目录
        std::fs::remove_dir_all("./test_logs").unwrap_or(());
    }

    // 测试 enforce_log_retention: 超过 5GB 上限从最旧文件开始删除，
    // 最近 keep_days 天的文件保留不删。
    //
    // 用稀疏大文件（File::set_len）构造，秒造"6GB+"大文件不走真写磁盘。
    #[tokio::test]
    async fn test_enforce_log_retention_capacity_limit() {
        use chrono::{Duration, Local, NaiveDate};
        use std::fs::File;

        let tmp = tempfile::tempdir().expect("tempdir create failed");
        let dir_path = tmp.path().to_path_buf();

        // 构造最近 6 天的"日志文件"，每天 1 个 tms-server + 1 个 tms-server-error
        // 每个 1.1 GB → 6 * 2 * 1.1 GB = 13.2 GB 远超 5GB
        let today = Local::now().date_naive();
        const FILE_SIZE: u64 = 1_100_000_000; // 1.1 GB (sparse)
        for days_ago in 0i64..6 {
            let d: NaiveDate = today - Duration::days(days_ago);
            for prefix in ["tms-server", "tms-server-error"] {
                let fname = format!("{}.{}", prefix, d.format("%Y-%m-%d"));
                let fpath = dir_path.join(&fname);
                let f = File::create(&fpath).expect("create log file");
                f.set_len(FILE_SIZE).expect("sparse set_len failed");
                // 调整 mtime 让 mtime 兜底也能对应日期（保险）
                // 这里不强制设 mtime，Windows/Linux sparse 文件 mtime 用当前时间也可以，
                // 主逻辑是"parse date from name"。
            }
        }

        // 非 tms-server 文件：不应被删
        let untouched = dir_path.join("readme.txt");
        File::create(&untouched).expect("create readme");

        // 执行：max=5GB, keep_days=2
        enforce_log_retention(dir_path.to_str().unwrap(), 5_000_000_000, 2)
            .await
            .expect("enforce_log_retention failed");

        // 断言 1) readme 未被删
        assert!(untouched.exists(), "non-log file should not be touched");

        // 断言 2) 最近 2 天对应的 4 个文件（today 和 yesterday 的 tms-server + error）全部存在
        for days_ago in 0i64..2 {
            let d = today - Duration::days(days_ago);
            for prefix in ["tms-server", "tms-server-error"] {
                let fname = format!("{}.{}", prefix, d.format("%Y-%m-%d"));
                let fpath = dir_path.join(&fname);
                assert!(
                    fpath.exists(),
                    "最近 {} 天的日志应该被保留: {}",
                    days_ago, fname
                );
            }
        }

        // 断言 3) 剩余总大小 < 5GB（严格 <= 加上 keep_days 保护可能刚好比上限高一点，取 5.2GB 以内宽松 assert）
        let mut remaining: u64 = 0;
        let mut remaining_count = 0usize;
        for e in std::fs::read_dir(&dir_path).unwrap() {
            let e = e.unwrap();
            let ft = e.file_type().unwrap();
            if ft.is_file() {
                let name = e.file_name().into_string().unwrap();
                if name.starts_with("tms-server") || name.ends_with(".log") {
                    remaining = remaining.saturating_add(e.metadata().unwrap().len());
                    remaining_count += 1;
                }
            }
        }
        // keep_days=2: 最近 2 天共 4 * 1.1GB = 4.4GB → 严格 < 5GB
        assert!(
            remaining <= 5_000_000_000,
            "删除后剩余容量应 <= 5GB，实际 = {} bytes, 剩余文件数 = {}",
            remaining,
            remaining_count
        );
    }

    // 测试 parse_date_from_log_name 支持两种日期格式
    #[test]
    fn test_parse_date_from_log_name() {
        use chrono::NaiveDate;

        assert_eq!(
            parse_date_from_log_name("tms-server.2026-08-13"),
            Some(NaiveDate::from_ymd_opt(2026, 8, 13).unwrap())
        );
        assert_eq!(
            parse_date_from_log_name("tms-server-error.2026-08-12"),
            Some(NaiveDate::from_ymd_opt(2026, 8, 12).unwrap())
        );
        assert_eq!(
            parse_date_from_log_name("some-file-20260811T000000-extra.log"),
            Some(NaiveDate::from_ymd_opt(2026, 8, 11).unwrap())
        );
        assert_eq!(parse_date_from_log_name("no-date-here"), None);
    }
}
