//! / JT808协议数据模型

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::version::Jt808Version;

/// JT808协议帧（版本感知）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JT808Frame {
    pub msg_id: u16,
    pub msg_attr: u16,
    pub phone: String,
    /// 手机号原始BCD字节（6或10字节，应答帧直接回写用，不做二次编码）
    #[serde(skip_serializing)] // BCD字节在JSON序列化中无意义
    pub phone_bcd: Vec<u8>,
    pub flow_no: u16,
    pub body: Vec<u8>,
    pub checksum: u8,
    /// 检测到的协议版本
    pub version: Jt808Version,
    /// 是否是分包（用于消息重组）
    pub is_packet: bool,
    /// 消息体是否加密（JT808-2019 属性 bit10=1，国密 SM4-ECB）
    /// 加密帧经 [`crate::protocols::jt808::parser::encryption::decrypt_frame`] 解密后置回 false
    #[serde(default)]
    pub is_encrypted: bool,
}

/// 0x0200 位置信息汇报消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocationReport {
    pub alarm_flag: u32,
    pub status: u32,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub speed: f64,
    pub direction: f64,
    pub timestamp: DateTime<Utc>,
    pub sensor_data: SensorData,
}

/// 传感器数据(从JT808附加数据提取)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorData {
    /// 设备ID
    pub terminal_no: String,

    /// 油量 (L)
    pub fuel: Option<f64>,

    /// 水温 (°C)
    pub water_temp: Option<f64>,

    /// 油温 (°C)
    pub oil_temp: Option<f64>,

    /// 发动机转速 (RPM)
    pub engine_rpm: Option<i32>,

    /// 载重 (kg)
    pub load_weight: Option<f64>,

    /// 总重 (kg) - 单位:1kg
    pub total_weight_kg: Option<f64>,

    /// 总重 (0.1kg) - 单位:0.1kg
    pub total_weight_01kg: Option<f64>,

    /// 里程 (km)
    pub mileage: Option<f64>,

    /// IO状态(车门、货箱等)
    pub io_status: Option<u32>,

    /// 模拟量(自定义传感器)
    pub analog_inputs: Vec<(u8, f64)>,

    /// 传感器数据(序号+数值)
    pub sensors: Vec<(u8, f64)>,

    /// 报警列表
    pub alarms: Vec<AlarmType>,

    /// ADAS 高级驾驶辅助报警（Phase 1.1，附加信息 ID=0x64）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adas_alarm: Option<AdasAlarm>,

    /// DMS 驾驶员状态监测报警（Phase 1.1，附加信息 ID=0x65）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dms_alarm: Option<DmsAlarm>,

    /// 盲区监测报警（Phase 1.1，附加信息 ID=0x67）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blind_spot_alarm: Option<BlindSpotAlarm>,

    /// 数据采集时间
    pub timestamp: DateTime<Utc>,
}

impl SensorData {
    pub fn new() -> Self {
        Self {
            terminal_no: String::new(),
            fuel: None,
            water_temp: None,
            oil_temp: None,
            engine_rpm: None,
            load_weight: None,
            total_weight_kg: None,
            total_weight_01kg: None,
            mileage: None,
            io_status: None,
            analog_inputs: Vec::new(),
            sensors: Vec::new(),
            alarms: Vec::new(),
            adas_alarm: None,
            dms_alarm: None,
            blind_spot_alarm: None,
            timestamp: Utc::now(),
        }
    }
}

impl Default for SensorData {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================
// Phase 1.1: JT808-2019 扩展消息数据模型
// ============================================================

/// 单条 CAN 总线数据（0x0705）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanBusItem {
    /// CAN 通道 ID
    pub channel: u8,
    /// CAN 帧 ID（低 29 位有效）
    pub frame_id: u32,
    /// 是否扩展格式（bit31=1 时数据长度可变）
    pub extended: bool,
    /// CAN 数据（标准格式固定 8 字节，扩展格式由长度字段决定）
    pub data: Vec<u8>,
}

/// 0x0705 CAN 总线数据上传
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanBusReport {
    /// CAN 总线数据采集时间（ms）
    pub collect_time_ms: u32,
    /// CAN 数据组
    pub items: Vec<CanBusItem>,
}

/// 0x0700 行驶记录仪数据上传（GB/T 19056）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrivingRecordUpload {
    /// 数据块命令字（0x82=采集指令响应, 0x83=事件记录, 0x84=事故记录）
    pub command_word: u8,
    /// 数据块内容（GB/T 19056 定义的数据结构）
    pub data: Vec<u8>,
}

/// ADAS 高级驾驶辅助报警（主动安全附件协议，0x0200 附加信息 ID=0x64）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdasAlarm {
    /// 报警 ID（同一报警前后 ID 一致）
    pub alarm_id: u32,
    /// 标志状态（bit0: 0=报警开始 1=报警结束等）
    pub status_flag: u8,
    /// 报警类型（0=前向碰撞 1=车道偏离 2=车距过近 3=行人碰撞
    /// 4=频繁变道 5=道路标识超限 6=障碍物 7-10=预留 11=超速）
    pub alarm_type: u8,
    /// 前向碰撞报警 TTA（0.1s，仅报警类型 0/3 有效）
    pub collision_tta: Option<u8>,
    /// 车道偏离类型（仅报警类型 1 有效）
    pub lane_departure_type: Option<u8>,
    /// 车距过近报警 TTA（0.1s，仅报警类型 2 有效）
    pub close_distance_tta: Option<u8>,
    /// 车距过近报警距离（0.5m，仅报警类型 2 有效）
    pub close_distance: Option<u8>,
    /// 未能解析的扩展字段原始字节（各报警类型专属字段）
    pub extra: Vec<u8>,
}

/// DMS 驾驶员状态监测报警（主动安全附件协议，0x0200 附加信息 ID=0x65）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DmsAlarm {
    /// 报警 ID
    pub alarm_id: u32,
    /// 标志状态
    pub status_flag: u8,
    /// 报警类型（1=疲劳驾驶 2=接打电话 3=抽烟 4=分神驾驶
    /// 5=驾驶员异常 6-14=预留 15=超速）
    pub alarm_type: u8,
    /// 疲劳程度（仅报警类型 1 有效，1-10 级）
    pub fatigue_level: Option<u8>,
    /// 未能解析的扩展字段原始字节
    pub extra: Vec<u8>,
}

/// 盲区监测报警（主动安全附件协议，0x0200 附加信息 ID=0x67）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlindSpotAlarm {
    /// 报警 ID
    pub alarm_id: u32,
    /// 标志状态
    pub status_flag: u8,
    /// 报警类型（1=后方接近报警 2=侧方接近报警）
    pub alarm_type: u8,
    /// 后向接近报警相对时间（0.1s，仅报警类型 1 有效）
    pub rear_relative_time: Option<u8>,
    /// 后向接近报警相对距离（0.1m，仅报警类型 1 有效）
    pub rear_relative_distance: Option<u8>,
    /// 未能解析的扩展字段原始字节
    pub extra: Vec<u8>,
}

/// 报警类型
///
/// 对应 JT/T 808 标准 0x0200 位置报告中报警标志位（4字节/32位）：
/// - bit0  (0x00000001): 紧急报警（SOS按钮触发）
/// - bit1  (0x00000002): 超速报警
/// - bit2  (0x00000004): 疲劳驾驶
/// - bit3  (0x00000008): 危险预警（2019）/ 预留（2011）
/// - bit4  (0x00000010): GNSS模块故障
/// - bit5  (0x00000020): GNSS天线未接或被剪断
/// - bit6  (0x00000040): GNSS天线短路
/// - bit7  (0x00000080): 终端主电源欠压
/// - bit8  (0x00000100): 终端主电源掉电
/// - bit9  (0x00000200): 终端LCD/显示器故障
/// - bit10 (0x00000400): 非法位移
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AlarmType {
    /// 紧急报警（SOS） — bit0
    Emergency,
    /// 超速报警 — bit1
    Overspeed,
    /// 疲劳驾驶 — bit2
    FatigueDriving,
    /// 危险预警 — bit3
    DangerWarning,
    /// GNSS模块故障 — bit4
    GnssModuleFault,
    /// GNSS天线未接或被剪断 — bit5
    GnssAntennaFault,
    /// GNSS天线短路 — bit6
    GnssAntennaShort,
    /// 终端主电源欠压 — bit7
    PowerUnderVoltage,
    /// 终端主电源掉电/断电 — bit8
    PowerOff,
    /// 终端LCD/显示器故障 — bit9
    LcdFault,
    /// 非法位移 — bit10
    IllegalDisplacement,
    /// GPS丢失（兼容旧版，由状态位推断）
    GpsLost,
    /// 自定义报警
    Custom(String),
}

/// GPS状态枚举
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum GpsStatus {
    Valid,   // 有效
    Invalid, // 无效
    Unknown, // 未知
}

/// 附加数据项ID定义
#[allow(dead_code)]
pub enum AdditionalDataItem {
    Mileage = 0x01,     // 里程
    Fuel = 0x02,        // 油量
    Temperature = 0x03, // 温度
    Speed1 = 0x04,      // 速度
    VideoStatus = 0x05, // 录像状态
    Overspeed = 0x11,   // 超速报警
    IOStatus = 0x25,    // IO状态
    Analog = 0x2E,      // 模拟量
    LoadWeight = 0x31,  // 载重
}

/// 数据来源
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum DataSource {
    JT808Terminal, // JT808终端直接上传
    LegacyServer,  // 旧服务器
    ThirdPartyA,   // 第三方平台A
    ThirdPartyB,   // 第三方平台B
}

/// 车辆实时状态(聚合数据)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleRealtimeStatus {
    /// 车辆基础信息
    pub vehicle: VehicleBaseInfo,

    /// GPS/北斗定位数据
    pub gps: GpsData,

    /// 传感器数据
    pub sensors: SensorData,

    /// 数据来源标识
    pub source: DataSource,

    /// 数据接收时间
    pub received_at: DateTime<Utc>,
}

/// 车辆基础信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleBaseInfo {
    pub vehicle_id: String,
    pub plate_number: String,
    pub terminal_no: String,
    pub vehicle_type: String,
    pub phone: String,
    pub sim_card: String,
}

/// GPS/北斗定位数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpsData {
    pub terminal_no: String,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub speed: f64,
    pub direction: f64,
    pub timestamp: DateTime<Utc>,
    pub satellite_count: i32,
    pub gps_status: GpsStatus,
}

/// 轨迹点(包含传感器数据)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VehicleTrackPoint {
    pub vehicle_id: String,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: Option<f64>,
    pub direction: Option<f64>,
    pub timestamp: DateTime<Utc>,
    pub sensor_data: Option<serde_json::Value>,
}

/// 0x0301 事件报告消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventReport {
    pub event_id: u8,
    pub event_content: Vec<u8>,
}

/// 0x0302 提问应答消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuestionAnswer {
    pub question_id: u16,
    pub answer: Vec<u8>,
}

/// 0x0100 终端注册消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalRegister {
    pub province_id: u16,
    pub city_id: u16,
    pub manufacturer_id: String,
    pub terminal_model: String,
    pub terminal_id: String,
    pub plate_color: u8,
    pub plate_number: String,
}

/// 0x0900 终端注销消息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalDeregister {
    pub deregister_type: u8,
}

/// 0x0102 终端鉴权请求（P1 结构化解析）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthRequest {
    /// 鉴权码
    pub auth_code: String,
    /// IMEI号（部分终端，附加字段）
    pub imei: Option<String>,
    /// 软件版本号
    pub software_version: Option<String>,
}

/// 0x0800 多媒体事件信息上传
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaEventReport {
    /// 多媒体ID（用于后续检索）
    pub media_id: u32,
    /// 媒体类型: 0=图像, 1=音频, 2=视频
    pub media_type: u8,
    /// 格式: 0=JPEG, 1=TIF, 2=MP4, 3=H.264
    pub format: u8,
    /// 事件项ID: 0=平台查询, 1=定时, 2=报警触发, 3=主动上传
    pub event_id: u8,
    /// 逻辑通道号（1-8）
    pub channel_id: u8,
    /// 报警标志（4字节 V2011/V2013；8字节 V2019）
    pub alarm_flag: u64,
    /// 位置信息（可选，V2019附加）
    pub location: Option<LocationReport>,
}

/// 0x0001 通用应答
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralResponse {
    pub resp_msg_id: u16,
    pub resp_flow_no: u16,
    pub result: u8,
}

/// JT808消息体解析结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Jt808BodyData {
    LocationReport(LocationReport),
    EventReport(EventReport),
    QuestionAnswer(QuestionAnswer),
    TerminalRegister(TerminalRegister),
    TerminalDeregister(TerminalDeregister),
    AuthRequest(AuthRequest),
    MediaEventReport(MediaEventReport),
    GeneralResponse(GeneralResponse),
    /// Phase 1.1: 0x0705 CAN 总线数据上传
    CanBusReport(CanBusReport),
    /// Phase 1.1: 0x0700 行驶记录仪数据上传
    DrivingRecordUpload(DrivingRecordUpload),
    Heartbeat,
    Raw(Vec<u8>),
}

/// 解析错误
///
/// Phase5-D4: 迁移至 thiserror，与 SessionError/CommandError 保持一致。
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("Invalid frame header")]
    InvalidFrameHeader,
    #[error("Checksum error")]
    ChecksumError,
    #[error("Invalid escape sequence")]
    InvalidEscape,
    #[error("Invalid date time")]
    InvalidDateTime,
    #[error("Invalid BCD encoding")]
    InvalidBCD,
    #[error("Invalid data length")]
    InvalidLength,
    #[error("Unknown command")]
    UnknownCommand,
    #[error("Invalid encryption key length: expected 32 hex chars, got {0}")]
    InvalidKeyLength(usize),
    #[error("Encrypted body decrypt failed: {0}")]
    DecryptFailed(String),
    #[error("No SM4 key available for encrypted JT808 frame")]
    KeyUnavailable,
}

// ============================================================
// Phase5-D4: 统一 IoT 协议错误层次
// ============================================================

/// JT808 协议栈统一错误类型
///
/// 封装解析、会话、指令、存储四层错误，防止基础设施细节泄漏到领域层。
/// 上层代码应使用此类型而非直接依赖 `sqlx::Error` 等具体实现。
#[derive(Debug, thiserror::Error)]
pub enum IotProtocolError {
    /// 协议解析错误
    #[error("Parse error: {0}")]
    Parse(#[from] ParseError),

    /// 会话管理错误
    #[error("Session error: {0}")]
    Session(#[from] super::session::SessionError),

    /// 指令处理错误
    #[error("Command error: {0}")]
    Command(#[from] super::command::CommandError),

    /// 存储层错误
    #[error("Storage error: {0}")]
    Storage(#[from] super::storage::Jt808StorageError),
}
