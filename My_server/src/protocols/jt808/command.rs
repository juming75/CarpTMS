//! / JT808 指令下发
// 支持向车载终端发送各种控制指令

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{debug, info};

use super::version::Jt808Version;

/// JT808 指令ID
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jt808CommandId {
    /// 终端通用应答
    TerminalAck = 0x8001,
    /// 终端注册应答
    RegisterAck = 0x8100,
    /// 终端鉴权
    Auth = 0x8102,
    /// 设置终端参数
    SetParams = 0x8103,
    /// 查询终端参数
    QueryParams = 0x8104,
    /// 终端控制
    TerminalControl = 0x8105,
    /// 位置信息查询
    QueryLocation = 0x8201,
    /// 文本信息下发
    SendText = 0x8300,
    /// 事件设置 (JT/T 808 国标 0x8301)
    SetEvents = 0x8301,
    /// 设置车辆识别号（厂商自定义；国标 0x8800 为多媒体数据上传应答）
    SetVehicleId = 0x8800,
    /// 电话回拨 (JT/T 808 国标 0x8400)
    PhoneDial = 0x8400,
    /// 设置电话本 (JT/T 808 国标 0x8401)
    SetPhonebook = 0x8401,
    /// 摄像头立即拍摄 (JT/T 808 国标 0x8801)
    TakePhoto = 0x8801,
    /// 录音开始 (JT/T 808 国标 0x8804)
    AudioStart = 0x8804,
    /// 录音结束（厂商扩展；国标 0x8805 为单条存储多媒体数据检索上传命令）
    AudioStop = 0x8805,
    /// 实时音视频传输请求
    PlayVideo = 0x9101,
}

/// JT808 指令状态
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandStatus {
    /// 待发送
    Pending,
    /// 已发送
    Sent,
    /// 已确认
    Acknowledged,
    /// 超时
    Timeout,
    /// 失败
    Failed,
}

/// JT808 指令记录
#[derive(Debug, Clone)]
pub struct Jt808Command {
    /// 命令ID
    pub cmd_id: Jt808CommandId,
    /// 命令名称
    pub cmd_name: String,
    /// 参数
    pub params: HashMap<String, serde_json::Value>,
    /// 状态
    pub status: CommandStatus,
    /// 发送时间
    pub sent_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 确认时间
    pub ack_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 重试次数
    pub retry_count: u32,
    /// 响应数据
    pub response_data: Option<Vec<u8>>,
}

/// 指令结果
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("Command generation failed: {0}")]
    GenerationFailed(String),

    #[error("Command send failed: {0}")]
    SendFailed(String),

    #[error("Command timeout")]
    Timeout,

    #[error("Command rejected by device: {0}")]
    Rejected(String),
}

/// 发送指令消息
#[derive(Clone)]
pub struct SendCommand {
    pub terminal_no: String,
    pub cmd_id: Jt808CommandId,
    pub params: HashMap<String, serde_json::Value>,
}

/// 指令回调
pub type CommandCallback = Box<dyn Fn(Result<Vec<u8>, CommandError>) + Send + Sync>;

/// JT808 指令队列
///
/// 廉价可克隆 handle：克隆实例共享同一底层队列（`queues` 为 Arc），
/// 由启动流程显式创建唯一实例并通过依赖注入传递（无全局单例）。
#[derive(Clone)]
pub struct Jt808CommandQueue {
    /// 指令队列:terminal_no -> Vec<Command>
    queues: Arc<RwLock<HashMap<String, Vec<Jt808Command>>>>,
    /// 超时时间(秒)
    timeout_seconds: u64,
    /// 最大重试次数
    max_retries: u32,
}

impl Jt808CommandQueue {
    /// 创建新的指令队列
    ///
    /// # 架构说明
    /// 0x0001 消费链和指令管理必须共用同一个队列实例，否则
    /// `update_command_status()` 操作的是空队列（指令状态无法追踪）。
    /// 唯一实例由 `finalize_infrastructure` 创建，经 `start_jt808_gateway`
    /// 注入协议处理器，并通过 `InfraProducts` 纳入 ServiceContainer。
    pub fn new() -> Self {
        Self {
            queues: Arc::new(RwLock::new(HashMap::new())),
            timeout_seconds: 30,
            max_retries: 3,
        }
    }

    /// 配置队列
    pub fn with_timeout(mut self, timeout: u64) -> Self {
        self.timeout_seconds = timeout;
        self
    }

    pub fn with_max_retries(mut self, retries: u32) -> Self {
        self.max_retries = retries;
        self
    }

    /// 添加指令到队列
    pub async fn add_command(&self, terminal_no: &str, command: Jt808Command) {
        let mut queues = self.queues.write().await;
        queues
            .entry(terminal_no.to_string())
            .or_insert_with(Vec::new)
            .push(command);
        info!("Command queued for device {}", terminal_no);
    }

    /// 获取设备的待发送指令
    pub async fn get_pending_commands(&self, terminal_no: &str) -> Vec<Jt808Command> {
        let queues = self.queues.read().await;
        queues.get(terminal_no).cloned().unwrap_or_default()
    }

    /// 更新指令状态
    pub async fn update_command_status(
        &self,
        terminal_no: &str,
        cmd_id: Jt808CommandId,
        status: CommandStatus,
        response_data: Option<Vec<u8>>,
    ) {
        let mut queues = self.queues.write().await;
        if let Some(cmds) = queues.get_mut(terminal_no) {
            for cmd in cmds.iter_mut() {
                if cmd.cmd_id == cmd_id {
                    cmd.status = status;
                    if status == CommandStatus::Sent {
                        cmd.sent_at = Some(chrono::Utc::now());
                    } else if status == CommandStatus::Acknowledged {
                        cmd.ack_at = Some(chrono::Utc::now());
                    }
                    cmd.response_data = response_data;
                    debug!(
                        "Command 0x{:04X} status updated to {:?}",
                        cmd_id as u16, status
                    );
                    break;
                }
            }
        }
    }

    /// 清理已完成的指令
    pub async fn cleanup_completed_commands(&self, terminal_no: &str) {
        let mut queues = self.queues.write().await;
        if let Some(cmds) = queues.get_mut(terminal_no) {
            cmds.retain(|cmd| matches!(cmd.status, CommandStatus::Pending | CommandStatus::Sent));
            debug!("Cleaned up completed commands for {}", terminal_no);
        }
    }
}

impl Default for Jt808CommandQueue {
    fn default() -> Self {
        Self::new()
    }
}

/// 摄像头立即拍摄参数（0x8801，JT/T 808-2011 §8.46 国标消息体）
#[derive(Debug, Clone, Copy)]
pub struct TakePhotoParams {
    /// 摄像头通道 ID：1~255，0 表示对所有摄像头立即拍摄
    pub channel_id: u8,
    /// 拍照标志：true=保存，false=实时上传
    pub save: bool,
    /// 分辨率编码：0=320×240, 1=640×480, 2=1280×720, 3=1920×1080
    pub resolution: u8,
    /// 图像/视频质量：1~10（1 质量损失最小，10 压缩比最大）
    pub quality: u8,
    /// 亮度补偿：true=开启
    pub lighting: bool,
    /// 高对比度：true=高对比度，false=正常
    pub high_contrast: bool,
    /// 亮度：0~255
    pub brightness: u8,
    /// 对比度：0~127
    pub contrast: u8,
    /// 饱和度：0~127
    pub saturation: u8,
    /// 色度：0~255
    pub chroma: u8,
}

impl Default for TakePhotoParams {
    fn default() -> Self {
        Self {
            channel_id: 1,
            save: true,
            resolution: 1,
            quality: 1,
            lighting: false,
            high_contrast: false,
            brightness: 128,
            contrast: 64,
            saturation: 64,
            chroma: 128,
        }
    }
}

impl TakePhotoParams {
    /// 编码为国标 0x8801 消息体（7 字节）：
    /// [摄像头通道ID(1)][命令字(2)][亮度(1)][对比度(1)][饱和度(1)][色度(1)]
    ///
    /// 命令字（WORD）位域：
    /// - bit0 拍照标志：0=实时上传，1=保存
    /// - bit1-bit2 分辨率：00=320×240, 01=640×480, 10=1280×720, 11=1920×1080
    /// - bit3-bit6 图像/视频质量：1~10
    /// - bit7 亮度补偿：0=关闭，1=开启
    /// - bit8 对比度：0=正常，1=高对比度
    /// - bit9-bit15 保留
    pub fn encode_body(&self) -> Vec<u8> {
        let mut cmd: u16 = 0;
        if self.save {
            cmd |= 0x0001;
        }
        cmd |= ((self.resolution & 0x03) as u16) << 1;
        cmd |= ((self.quality.clamp(1, 10) & 0x0F) as u16) << 3;
        if self.lighting {
            cmd |= 0x0080;
        }
        if self.high_contrast {
            cmd |= 0x0100;
        }

        let mut body = Vec::with_capacity(7);
        body.push(self.channel_id);
        body.extend_from_slice(&cmd.to_be_bytes());
        body.push(self.brightness);
        body.push(self.contrast);
        body.push(self.saturation);
        body.push(self.chroma);
        body
    }
}

/// JT808 指令生成器
pub struct Jt808CommandBuilder;

impl Jt808CommandBuilder {
    /// 生成终端通用应答
    pub fn build_terminal_ack(flow_no: u16, msg_id: u16, result: u8) -> Vec<u8> {
        let mut body = vec![0u8; 5];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());
        body[2..4].copy_from_slice(&msg_id.to_be_bytes());
        body[4] = result;

        body
    }

    /// 生成终端注册应答
    /// body结构: 应答流水号(2B) + 结果(1B) + 鉴权码(变长)
    pub fn build_register_ack(flow_no: u16, result: u8, auth_code: &str) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(result);
        body.extend_from_slice(auth_code.as_bytes());
        body
    }

    /// 生成终端鉴权
    pub fn build_auth(flow_no: u16, auth_code: &str) -> Vec<u8> {
        let mut body = vec![0u8; 2];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());
        body.extend_from_slice(auth_code.as_bytes());

        body
    }

    /// 生成设置终端参数
    pub fn build_set_params(flow_no: u16, params: &HashMap<String, serde_json::Value>) -> Vec<u8> {
        let mut body = vec![0u8; 2];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());

        // 添加参数总数
        let param_count = params.len() as u8;
        body.push(param_count);

        // 添加参数项
        for (key, value) in params.iter() {
            if let Some(id) = Self::get_param_id(key) {
                body.extend_from_slice(&id.to_be_bytes());
                // 简化:假设所有参数长度为4字节
                body.push(4);
                if let Some(num) = value.as_i64() {
                    body.extend_from_slice(&(num as u32).to_be_bytes());
                } else if let Some(s) = value.as_str() {
                    let s_bytes = s.as_bytes();
                    body.extend_from_slice(s_bytes);
                    // 调整长度
                    let len_pos = body.len() - s_bytes.len() - 1;
                    body[len_pos] = s.len() as u8;
                }
            }
        }

        body
    }

    /// 获取参数ID
    fn get_param_id(key: &str) -> Option<u32> {
        match key {
            "heartbeat_interval" => Some(0x00000001),
            "tcp_timeout" => Some(0x00000002),
            "retry_times" => Some(0x00000003),
            "apn" => Some(0x00000010),
            "server_ip" => Some(0x00000011),
            "server_port" => Some(0x00000012),
            "report_interval" => Some(0x00000027),
            _ => None,
        }
    }

    /// 生成终端控制
    pub fn build_terminal_control(flow_no: u16, cmd_word: u32) -> Vec<u8> {
        let mut body = vec![0u8; 6];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());
        body[2..6].copy_from_slice(&cmd_word.to_be_bytes());

        body
    }

    /// 生成文本信息下发
    pub fn build_send_text(flow_no: u16, text: &str, flags: u8) -> Vec<u8> {
        let mut body = vec![0u8; 2];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());
        body.push(flags);
        body.push(text.len() as u8);
        body.extend_from_slice(text.as_bytes());

        body
    }

    /// 生成位置信息查询
    pub fn build_query_location(flow_no: u16) -> Vec<u8> {
        let mut body = vec![0u8; 2];
        body[0..2].copy_from_slice(&flow_no.to_be_bytes());

        body
    }

    /// 摄像头立即拍摄 (0x8801) — JT/T 808 国标 7 字节消息体
    /// body结构: 通道ID(1B) + 命令字(2B) + 亮度(1B) + 对比度(1B) + 饱和度(1B) + 色度(1B)
    pub fn build_take_photo(params: &TakePhotoParams) -> Vec<u8> {
        params.encode_body()
    }

    /// 查询终端参数 (0x8104)
    /// body结构: 参数总数(1B) + 参数ID列表(每个4B)
    /// 传空 params 表示查询所有参数
    pub fn build_query_params(flow_no: u16, param_ids: &[u32]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(param_ids.len() as u8);
        for &id in param_ids {
            body.extend_from_slice(&id.to_be_bytes());
        }
        body
    }

    /// 事件设置 (0x8301)
    /// body结构: 事件类型(1B) + 事件项数(1B) + 事件项列表
    pub fn build_set_events(flow_no: u16, event_type: u8, event_ids: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(event_type);
        body.push(event_ids.len() as u8);
        body.extend_from_slice(event_ids);
        body
    }

    /// 设置车辆识别号 (0x8800)
    /// body结构: 车辆VIN(17字节ASCII, 不足补0x00)
    pub fn build_set_vehicle_id(flow_no: u16, vehicle_id: &str) -> Vec<u8> {
        let mut body = Vec::with_capacity(19);
        body.extend_from_slice(&flow_no.to_be_bytes());
        let vin_bytes = vehicle_id.as_bytes();
        let vin_len = vin_bytes.len().min(17);
        body.extend_from_slice(&vin_bytes[..vin_len]);
        // 不足17字节补0x00
        for _ in vin_len..17 {
            body.push(0x00);
        }
        body
    }

    /// 电话回拨 (0x8400)
    /// body结构: 标志(1B) + 电话号码(BCD编码)
    pub fn build_phone_dial(flow_no: u16, phone: &str) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(0x00); // 标志: 普通通话
                         // BCD编码电话号码
        let cleaned: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
        let padded = if cleaned.len() % 2 != 0 {
            format!("0{}", cleaned)
        } else {
            cleaned
        };
        let digits: Vec<u8> = padded
            .chars()
            .filter_map(|c| c.to_digit(10))
            .map(|d| d as u8)
            .collect();
        for chunk in digits.chunks(2) {
            body.push((chunk[0] << 4) | chunk.get(1).copied().unwrap_or(0));
        }
        body
    }

    /// 设置电话本 (0x8401)
    /// body结构: 标志(1B) + 联系人总数(1B) + 联系人列表
    /// 每个联系人: 标志(1B) + 号码长度(1B) + 号码(BCD) + 姓名长度(1B) + 姓名(GBK)
    pub fn build_set_phonebook(flow_no: u16, contacts: &[(u8, &str, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(0x00); // 类型: 追加
        body.push(contacts.len() as u8);
        for &(flag, phone, name) in contacts {
            body.push(flag);
            // 号码BCD编码
            let cleaned: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
            let padded = if cleaned.len() % 2 != 0 {
                format!("0{}", cleaned)
            } else {
                cleaned
            };
            body.push((padded.len() / 2) as u8);
            let digits: Vec<u8> = padded
                .chars()
                .filter_map(|c| c.to_digit(10))
                .map(|d| d as u8)
                .collect();
            for chunk in digits.chunks(2) {
                body.push((chunk[0] << 4) | chunk.get(1).copied().unwrap_or(0));
            }
            // Phase5-D2: 姓名使用 GBK 编码（符合 JT808 国标）
            let (name_gbk, _encoding_used, _had_errors) = encoding_rs::GBK.encode(name);
            body.push(name_gbk.len() as u8);
            body.extend_from_slice(&name_gbk);
        }
        body
    }

    /// 录音开始 (0x8804)
    /// body结构: 录音命令(1B) + 采样率(1B) + 通道(1B) + 时长(u32, 秒)
    pub fn build_audio_start(
        flow_no: u16,
        sample_rate: u8,
        channel: u8,
        duration_secs: u32,
    ) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(0x01); // 命令: 开始录音
        body.push(sample_rate);
        body.push(channel);
        body.extend_from_slice(&duration_secs.to_be_bytes());
        body
    }

    /// 录音结束（厂商扩展 0x8805；国标中停止录音为 JT/T 808-2019 新增指令）
    /// body结构: 录音命令(1B)
    pub fn build_audio_stop(flow_no: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&flow_no.to_be_bytes());
        body.push(0x00); // 命令: 停止录音
        body
    }
}

/// 编码 JT808 协议帧
///
/// 版本由调用方显式指定，不再根据手机号长度推断：
/// - V2011: bit14=0, 无版本号字段, 手机号6字节BCD
/// - V2013: bit14=1, 版本号(1B), 手机号6字节BCD
/// - V2019: bit14=1, 版本号(1B), 手机号10字节BCD
/// 编码JT808加密帧（国密 SM4-ECB，消息体属性 bit10=1）
///
/// 与 [`encode_jt808_frame`] 的区别：
/// - 消息体先经 SM4-ECB 加密（PKCS7 填充）再封装进帧
/// - 消息体属性 bit10 置位（加密标志），终端收到后按约定密钥解密
/// - 帧校验码（XOR）对密文计算，与解密流程无耦合
///
/// # 参数
/// * `key` - 16 字节 SM4 密钥（终端注册时约定或平台 0x8103 下发）
pub fn encode_jt808_frame_encrypted(
    phone: &str,
    flow_no: u16,
    msg_id: u16,
    body: &[u8],
    version: Jt808Version,
    key: &[u8],
) -> Result<Vec<u8>, CommandError> {
    // SM4-ECB 加密消息体
    let encrypted_body = super::parser::encryption::encrypt_body(body, key)
        .map_err(|e| CommandError::GenerationFailed(format!("SM4 encrypt failed: {}", e)))?;
    encode_jt808_frame_inner(phone, flow_no, msg_id, &encrypted_body, version, true)
}

/// 编码JT808普通帧（明文消息体，bit10=0）
pub fn encode_jt808_frame(
    phone: &str,
    flow_no: u16,
    msg_id: u16,
    body: &[u8],
    version: Jt808Version,
) -> Result<Vec<u8>, CommandError> {
    encode_jt808_frame_inner(phone, flow_no, msg_id, body, version, false)
}

/// 内部实现：可选消息体加密的帧编码（加密标志由调用方决定）
fn encode_jt808_frame_inner(
    phone: &str,
    flow_no: u16,
    msg_id: u16,
    body: &[u8],
    version: Jt808Version,
    encrypted: bool,
) -> Result<Vec<u8>, CommandError> {
    debug!(
        "Encoding JT808 frame: msg_id=0x{:04X}, body_len={}, version={:?}, encrypted={}",
        msg_id,
        body.len(),
        version,
        encrypted
    );

    let body_len = body.len() as u16;
    // 加密标志（bit10）：加密帧置位，帧校验覆盖密文
    let enc_flag: u16 = if encrypted { 0x0400 } else { 0 };

    // 根据协议版本构建消息属性和帧头
    let (_msg_attr, header_body): (u16, Vec<u8>) = match version {
        Jt808Version::V2011 => {
            // V2011: bit14=0, 无版本号, 手机号6字节BCD
            let attr = enc_flag | (body_len & 0x03FF);
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            let phone_bytes = encode_bcd_phone(phone);
            if phone_bytes.len() != 6 {
                return Err(CommandError::GenerationFailed(
                    "V2011: phone BCD must be 6 bytes".to_string(),
                ));
            }
            hdr.extend_from_slice(&phone_bytes);
            (attr, hdr)
        },
        Jt808Version::V2013 => {
            // V2013: bit14=1, 版本号(1B)=0x00, 手机号6字节BCD
            let attr = 0x4000 | enc_flag | (body_len & 0x03FF);
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            hdr.push(0x00); // 协议版本号=0x00表示V2013
            let phone_bytes = encode_bcd_phone(phone);
            if phone_bytes.len() != 6 {
                return Err(CommandError::GenerationFailed(
                    "V2013: phone BCD must be 6 bytes".to_string(),
                ));
            }
            hdr.extend_from_slice(&phone_bytes);
            (attr, hdr)
        },
        Jt808Version::V2019 => {
            // V2019: bit14=1, 版本号(1B), 手机号10字节BCD
            let attr = 0x4000 | enc_flag | (body_len & 0x03FF);
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            hdr.push(0x01); // 协议版本号
            let phone_bytes = encode_bcd_phone_10(phone);
            hdr.extend_from_slice(&phone_bytes);
            (attr, hdr)
        },
    };

    // 构建完整帧
    let mut frame = vec![0x7E]; // 起始标识
    frame.extend_from_slice(&header_body);
    frame.extend_from_slice(&flow_no.to_be_bytes()); // 流水号
    frame.extend_from_slice(body); // 消息体

    // 计算校验码 (JT808标准: XOR异或校验)
    let checksum = calculate_checksum(&frame[1..]);
    frame.push(checksum);

    // 结束标识
    frame.push(0x7E);

    // 转义处理（使用改进的escape_frame）
    let escaped = escape_frame(&frame);

    Ok(escaped)
}

/// 编码JT808应答帧（使用终端原始 phone_bcd 字节，不做二次编码）
///
/// 与 [`encode_jt808_frame`] 的区别：
/// - **应答帧**：直接回写终端发来的 `phone_bcd` 原始字节，保证编码完全一致，无转换偏差
/// - **主动指令**：使用 [`encode_jt808_frame`]，通过 `to_protocol_terminal_no()` 补零后再编码
///
/// # 参数
/// * `phone_bcd` - 终端原始BCD字节，V2011/V2013=6字节，V2019=10字节
/// * `flow_no` - 流水号
/// * `msg_id` - 应答消息ID（如 0x8001 通用应答）
/// * `body` - 消息体
/// * `version` - 协议版本
///
/// # 示例（0x8001 通用应答 - 回写原始BCD）：
/// ```ignore
/// let response = encode_jt808_response_frame(
///     &frame.phone_bcd,  // 终端原始BCD字节
///     frame.flow_no,
///     0x8001,
///     &response_body,
///     frame.version,
/// )?;
/// ```
pub fn encode_jt808_response_frame(
    phone_bcd: &[u8],
    flow_no: u16,
    msg_id: u16,
    body: &[u8],
    version: Jt808Version,
) -> Result<Vec<u8>, CommandError> {
    debug!(
        "Encoding JT808 response frame: msg_id=0x{:04X}, body_len={}, version={:?}, bcd_len={}",
        msg_id,
        body.len(),
        version,
        phone_bcd.len()
    );

    let body_len = body.len() as u16;

    let (_msg_attr, header_body): (u16, Vec<u8>) = match version {
        Jt808Version::V2011 => {
            if phone_bcd.len() != 6 {
                return Err(CommandError::GenerationFailed(format!(
                    "V2011 response: phone_bcd must be 6 bytes, got {}",
                    phone_bcd.len()
                )));
            }
            let attr = body_len & 0x03FF;
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            hdr.extend_from_slice(phone_bcd); // 直接回写原始BCD
            (attr, hdr)
        },
        Jt808Version::V2013 => {
            if phone_bcd.len() != 6 {
                return Err(CommandError::GenerationFailed(format!(
                    "V2013 response: phone_bcd must be 6 bytes, got {}",
                    phone_bcd.len()
                )));
            }
            let attr = 0x4000 | (body_len & 0x03FF);
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            hdr.push(0x00); // 协议版本号
            hdr.extend_from_slice(phone_bcd); // 直接回写原始BCD
            (attr, hdr)
        },
        Jt808Version::V2019 => {
            if phone_bcd.len() != 10 {
                return Err(CommandError::GenerationFailed(format!(
                    "V2019 response: phone_bcd must be 10 bytes, got {}",
                    phone_bcd.len()
                )));
            }
            let attr = 0x4000 | (body_len & 0x03FF);
            let mut hdr = Vec::new();
            hdr.extend_from_slice(&msg_id.to_be_bytes());
            hdr.extend_from_slice(&attr.to_be_bytes());
            hdr.push(0x01); // 协议版本号
            hdr.extend_from_slice(phone_bcd); // 直接回写原始BCD
            (attr, hdr)
        },
    };

    let mut frame = vec![0x7E];
    frame.extend_from_slice(&header_body);
    frame.extend_from_slice(&flow_no.to_be_bytes());
    frame.extend_from_slice(body);

    let checksum = calculate_checksum(&frame[1..]);
    frame.push(checksum);
    frame.push(0x7E);

    let escaped = escape_frame(&frame);
    Ok(escaped)
}

/// BCD编码手机号(6字节)
/// [FIX] 不再移除 "86" 前缀 - 手机号中的 "86" 是有效数字(如 18612345678)
/// 只移除 "+86" 国际区号前缀
fn encode_bcd_phone(phone: &str) -> Vec<u8> {
    let cleaned: String = phone
        .replace("+86", "")
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let padded = format!("{:0>12}", cleaned);
    let digits: Vec<u8> = padded
        .chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| d as u8)
        .collect();
    let mut result = Vec::new();
    for i in (0..12).step_by(2) {
        result.push(digits[i] << 4 | digits[i + 1]);
    }
    result
}

/// BCD编码手机号(10字节, 用于V2019格式)
/// [FIX] 不再移除 "86" 前缀 - 手机号中的 "86" 是有效数字(如 18612345678)
/// 只移除 "+86" 国际区号前缀
fn encode_bcd_phone_10(phone: &str) -> Vec<u8> {
    let cleaned: String = phone
        .replace("+86", "")
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let padded = format!("{:0>20}", cleaned);
    let digits: Vec<u8> = padded
        .chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| d as u8)
        .collect();
    let mut result = Vec::new();
    for i in (0..20).step_by(2) {
        result.push(digits[i] << 4 | digits[i + 1]);
    }
    result
}

/// 计算校验码 (JT808标准: XOR异或校验)
fn calculate_checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |acc, &b| acc ^ b)
}

/// 转义数据（帧内部数据，不含起始/结束标志）
/// JT808协议转义规则：
/// - 0x7E → 0x7D 0x02
/// - 0x7D → 0x7D 0x01
fn escape_inner(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(data.len() * 2);
    for &byte in data {
        match byte {
            0x7E => {
                result.push(0x7D);
                result.push(0x02);
            },
            0x7D => {
                result.push(0x7D);
                result.push(0x01);
            },
            _ => {
                result.push(byte);
            },
        }
    }
    result
}

/// 转义完整帧（包含起始/结束标志）
/// 输入: 未转义的帧数据，包含0x7E起始和结束标志
/// 输出: 转义后的帧数据
///
/// # P0修复: rposition → position
/// 原代码用 rposition() 从末尾搜索最后一个 0x7E，当缓冲区拼接了多个帧时
/// 会错误地将中间帧也纳入转义范围，导致多帧合并为一帧（帧结构破坏）。
/// 改为从 data[1] 开始正向搜索第一个 0x7E（帧尾），每次只转义单帧。
fn escape_frame(data: &[u8]) -> Vec<u8> {
    if data.is_empty() || data[0] != 0x7E {
        return data.to_vec();
    }

    let mut result = vec![0x7E];

    // [FIX] 直接转义 data[1..len-1]，不搜索中间 0x7E
    // 调用方保证帧结构为 [0x7E, ...inner..., 0x7E]
    // 之前的 position(|&b|==0x7E) 搜索会在消息体包含 0x7E 时错误截断
    let end_pos = data.len().saturating_sub(1);

    if end_pos > 1 {
        let inner_escaped = escape_inner(&data[1..end_pos]);
        result.extend_from_slice(&inner_escaped);
    }

    result.push(0x7E);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_frame() {
        let frame = encode_jt808_frame(
            "12345678901",
            1,
            0x8001,
            &[0x00, 0x01, 0x00, 0x00, 0x00],
            Jt808Version::V2011,
        );
        assert!(frame.is_ok());
        assert_eq!(frame.expect("frame encoding should succeed")[0], 0x7E);
    }

    #[tokio::test]
    async fn test_command_queue() {
        let queue = Jt808CommandQueue::new();
        let command = Jt808Command {
            cmd_id: Jt808CommandId::TerminalControl,
            cmd_name: "TerminalControl".to_string(),
            params: HashMap::new(),
            status: CommandStatus::Pending,
            sent_at: None,
            ack_at: None,
            retry_count: 0,
            response_data: None,
        };

        // 添加指令
        queue.add_command("123456", command).await;

        // 获取指令
        let commands = queue.get_pending_commands("123456").await;
        assert_eq!(commands.len(), 1);
    }
}
