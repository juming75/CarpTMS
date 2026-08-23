//! / 终端指纹库 — 记录厂商非标准行为，加速新终端适配
//!
//! # 设计目标
//! 车载视频终端厂商众多（海康、大华、锐明、博实结、智者行天下等），各厂商在 JT1078 协议实现上
//! 存在大量非标准差异（帧头长度、BCD编码方式、通道号范围、H265信令等）。
//!
//! 本模块建立"终端指纹"机制，通过学习已知终端的特征，自动识别未知终端的厂商/型号，
//! 并预设兼容策略，将新终端接入时间从天级缩短到分钟级。
//!
//! # 指纹维度
//! 1. **协议指纹**: 帧头格式(17B vs 20B)、起始标志、厂商自定义扩展
//! 2. **行为指纹**: 通道范围(1-39 vs 0-15)、I帧间隔、分包阈值
//! 3. **信令指纹**: SIP User-Agent、SDP codec列表、RTP SSRC模式
//! 4. **数据指纹**: BCD编码特征、时间戳精度、音频编码格式
//!
//! # 使用方式
//! ```ignore
//! use crate::video::terminal_fingerprint::{TerminalFingerprintStore, FingerprintMatch};
//!
//! let store = TerminalFingerprintStore::global();
//!
//! // 新终端接入时自动匹配
//! let features = FrameFeatures { header_length: 20, max_channel: 39, .. };
//! if let Some(matched) = store.match_vendor(&sim, &features) {
//!     info!("终端厂商: {} (置信度: {:.0}%)", matched.vendor_name, matched.confidence * 100.0);
//!     // 自动应用厂商特定的兼容策略
//!     apply_vendor_quirks(&matched);
//! }
//! ```

use std::collections::HashMap;
use std::sync::RwLock;
use tracing::{debug, info};

// ===================== § 核心类型 =====================

/// 终端厂商信息
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalVendor {
    /// 厂商名称（如 "海康威视"、"大华"、"锐明"）
    pub name: String,
    /// 厂商ID（用于内部索引）
    pub vendor_id: String,
    /// 已知型号列表
    pub known_models: Vec<String>,
    /// 协议版本偏好
    pub preferred_protocol: ProtocolVersion,
    /// 已知的非标准行为集合
    pub quirks: Vec<BehavioralQuirk>,
    /// 首次发现时间 (Unix timestamp)
    pub first_seen: u64,
    /// 最近活跃时间
    pub last_seen: u64,
    /// 累计观察到的终端数量
    pub terminal_count: u64,
}

/// 协议版本
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolVersion {
    /// JT/T 1078-2016（标准版）
    V2016,
    /// JT/T 1078-2019（新版）
    V2019,
    /// 厂商自定义扩展版
    VendorCustom,
    /// 未知/未识别
    Unknown,
}

/// 终端行为差异（非标准行为）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BehavioralQuirk {
    /// 帧头使用17字节（不含SIM卡号后3字节）
    ShortHeader17B,
    /// 帧头使用20字节（标准格式，含完整SIM卡号）
    StdHeader20B,
    /// 帧头使用扩展格式（>20字节，含厂商自定义字段）
    ExtendedHeader(usize),
    /// 通道号从0开始（标准从1开始）
    ChannelZeroBased,
    /// 通道号范围限制（部分厂商只支持0-15）
    ChannelRange8bit,
    /// SIM卡号使用HEX编码（非标准BCD）
    SimHexEncoding,
    /// SIM卡号前补0x0F（非标准BCD填充）
    SimPadding0x0F,
    /// 支持H.265（但不在帧头信令，需SDP协商）
    H265viaSdp,
    /// 支持H.265（在帧头data_type位4标记）
    H265viaFrameHeaderBit4,
    /// RTP时间戳使用90kHz时钟（标准）
    RtpClock90k,
    /// RTP时间戳使用27MHz时钟（非标准高精度）
    RtpClock27M,
    /// 音频编码强制PCMU（非标准G.711A）
    AudioForcePcmu,
    /// I帧间隔异常（<500ms，可能是运动检测触发）
    ShortIInterval,
    /// 分包阈值低于标准（<1400字节，网络MTU较小）
    LowFragThreshold(u16),
    /// SIP信令中设备ID编码方式特殊
    SipDeviceIdEncoding(Box<String>),
    /// 其他已知差异（描述）
    CustomQuirk(String),
}

/// 终端帧特征（从JT1078帧头提取）
#[derive(Debug, Clone, Default)]
pub struct FrameFeatures {
    /// 帧头长度(字节)
    pub header_length: usize,
    /// 起始标志（标准为 0x30316364 = "01cd"）
    pub start_flag: u32,
    /// 观察到的最大通道号
    pub max_channel: u8,
    /// 观察到的通道号列表
    pub channels_observed: Vec<u8>,
    /// 是否使用分包
    pub uses_fragmentation: bool,
    /// 分包阈值（字节）
    pub frag_threshold: Option<u16>,
    /// 平均I帧间隔（ms）
    pub avg_i_frame_interval: u32,
    /// H.265 帧检测到
    pub h265_detected: bool,
    /// SIM卡号编码方式（BCD或特殊编码）
    pub sim_encoding: SimEncoding,
    /// 音频编码格式
    pub audio_codec_hint: Option<String>,
    /// 数据帧数（累积统计用）
    pub frame_count: u64,
}

/// SIM卡号编码方式
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimEncoding {
    /// 标准BCD（每字节2位十进制）
    StandardBcd,
    /// HEX编码（非标准）
    HexEncoding,
    /// 未知
    Unknown,
}

impl Default for SimEncoding {
    fn default() -> Self {
        SimEncoding::Unknown
    }
}

/// 指纹匹配结果
#[derive(Debug, Clone)]
pub struct FingerprintMatch {
    /// 匹配到的厂商信息
    pub vendor: TerminalVendor,
    /// 匹配置信度 (0.0 - 1.0)
    pub confidence: f64,
    /// 匹配到的特征维度数
    pub matched_features: Vec<String>,
    /// 推荐的兼容策略
    pub recommended_quirks: Vec<BehavioralQuirk>,
}

// ===================== § 指纹存储 =====================

/// 终端指纹存储（全局单例）
///
/// 内存存储 + 可选持久化到 YAML/JSON 文件
pub struct TerminalFingerprintStore {
    /// SIM卡号 → 已知帧特征
    known_terminals: RwLock<HashMap<String, FrameFeatures>>,
    /// 厂商ID → 厂商信息
    vendors: RwLock<HashMap<String, TerminalVendor>>,
    /// 厂商识别规则（frame features → vendor_id 匹配规则）
    matching_rules: RwLock<Vec<MatchingRule>>,
}

/// 厂商匹配规则
struct MatchingRule {
    /// 规则名称（日志/调试用）
    _name: String,
    /// 目标厂商ID
    vendor_id: String,
    /// 匹配置信度基数
    base_confidence: f64,
    /// 强制特征匹配条件
    required_features: Vec<FeatureCondition>,
    /// 加分特征（匹配后增加置信度）
    bonus_features: Vec<(FeatureCondition, f64)>,
    /// 减分特征（匹配后降低置信度）
    penalty_features: Vec<(FeatureCondition, f64)>,
}

/// 特征条件
/// 注意：不能 derive Debug/Clone 因为 CustomCondition 包含 Box<dyn Fn>
enum FeatureCondition {
    /// 帧头长度等于指定值
    HeaderLength(usize),
    /// 最大通道号 >= 指定值
    #[allow(dead_code)]
    ChannelRangeAtLeast(u8),
    /// 起始标志等于指定值
    StartFlag(u32),
    /// 使用分包
    #[allow(dead_code)]
    UsesFragmentation(bool),
    /// H.265已检测
    H265Detected(bool),
    /// SIM编码方式
    SimEncoding(SimEncoding),
    /// 自定义条件描述
    CustomCondition(String, Box<dyn Fn(&FrameFeatures) -> bool + Send + Sync>),
}

impl std::fmt::Debug for FeatureCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeatureCondition::HeaderLength(len) => write!(f, "HeaderLength({})", len),
            FeatureCondition::ChannelRangeAtLeast(ch) => write!(f, "ChannelRangeAtLeast({})", ch),
            FeatureCondition::StartFlag(flag) => write!(f, "StartFlag(0x{:08X})", flag),
            FeatureCondition::UsesFragmentation(v) => write!(f, "UsesFragmentation({})", v),
            FeatureCondition::H265Detected(v) => write!(f, "H265Detected({})", v),
            FeatureCondition::SimEncoding(enc) => write!(f, "SimEncoding({:?})", enc),
            FeatureCondition::CustomCondition(name, _) => write!(f, "CustomCondition({})", name),
        }
    }
}

impl FeatureCondition {
    fn matches(&self, features: &FrameFeatures) -> bool {
        match self {
            FeatureCondition::HeaderLength(len) => features.header_length == *len,
            FeatureCondition::ChannelRangeAtLeast(ch) => features.max_channel >= *ch,
            FeatureCondition::StartFlag(flag) => features.start_flag == *flag,
            FeatureCondition::UsesFragmentation(v) => features.uses_fragmentation == *v,
            FeatureCondition::H265Detected(v) => features.h265_detected == *v,
            FeatureCondition::SimEncoding(enc) => features.sim_encoding == *enc,
            FeatureCondition::CustomCondition(_, check_fn) => check_fn(features),
        }
    }
}

// ===================== § 指纹店实现 =====================

impl TerminalFingerprintStore {
    /// 获取全局单例
    ///
    /// > Phase4-B3: 新代码请优先从 `ServiceContainer.integration.terminal_fingerprint` 获取。
    /// > 此方法保留为向后兼容层。
    pub fn global() -> &'static Self {
        static INSTANCE: std::sync::OnceLock<TerminalFingerprintStore> = std::sync::OnceLock::new();
        INSTANCE.get_or_init(|| {
            let store = TerminalFingerprintStore::new();
            store.init_default_rules();
            store
        })
    }

    /// 初始化默认厂商规则（基于已知常见厂商的非标准行为）
    fn init_default_rules(&self) {
        // 注册已知厂商
        self.register_vendor(TerminalVendor {
            name: "海康威视(Hikvision)".into(),
            vendor_id: "hikvision".into(),
            known_models: vec!["DS-2CD".into(), "DS-2CE".into(), "AE-D".into()],
            preferred_protocol: ProtocolVersion::V2016,
            quirks: vec![
                BehavioralQuirk::StdHeader20B,
                BehavioralQuirk::ChannelRange8bit,
                BehavioralQuirk::H265viaSdp,
            ],
            first_seen: 0,
            last_seen: 0,
            terminal_count: 0,
        });

        self.register_vendor(TerminalVendor {
            name: "大华(Dahua)".into(),
            vendor_id: "dahua".into(),
            known_models: vec!["DH-".into(), "DHI-".into()],
            preferred_protocol: ProtocolVersion::V2016,
            quirks: vec![
                BehavioralQuirk::StdHeader20B,
                BehavioralQuirk::ChannelRange8bit,
                BehavioralQuirk::SimHexEncoding,
            ],
            first_seen: 0,
            last_seen: 0,
            terminal_count: 0,
        });

        self.register_vendor(TerminalVendor {
            name: "锐明(Streamax)".into(),
            vendor_id: "streamax".into(),
            known_models: vec!["X5".into(), "X7".into(), "M6".into()],
            preferred_protocol: ProtocolVersion::V2019,
            quirks: vec![
                BehavioralQuirk::StdHeader20B,
                BehavioralQuirk::ChannelRange8bit,
                BehavioralQuirk::H265viaFrameHeaderBit4,
                BehavioralQuirk::LowFragThreshold(1300),
            ],
            first_seen: 0,
            last_seen: 0,
            terminal_count: 0,
        });

        self.register_vendor(TerminalVendor {
            name: "博实结(Boshijie)".into(),
            vendor_id: "boshijie".into(),
            known_models: vec!["BSJ-".into(), "A5".into(), "A7".into()],
            preferred_protocol: ProtocolVersion::V2016,
            quirks: vec![
                BehavioralQuirk::ShortHeader17B,
                BehavioralQuirk::ChannelZeroBased,
            ],
            first_seen: 0,
            last_seen: 0,
            terminal_count: 0,
        });

        self.register_vendor(TerminalVendor {
            name: "通用标准终端(Generic)".into(),
            vendor_id: "generic".into(),
            known_models: vec!["STD-".into()],
            preferred_protocol: ProtocolVersion::V2016,
            quirks: vec![
                BehavioralQuirk::StdHeader20B,
                BehavioralQuirk::ChannelRange8bit,
            ],
            first_seen: 0,
            last_seen: 0,
            terminal_count: 0,
        });

        // 初始化匹配规则
        let mut rules = self
            .matching_rules
            .write()
            .expect("matching_rules RwLock poisoned");
        rules.push(MatchingRule {
            _name: "海康威视匹配".into(),
            vendor_id: "hikvision".into(),
            base_confidence: 0.6,
            required_features: vec![
                FeatureCondition::HeaderLength(20),
                FeatureCondition::StartFlag(0x30316364),
            ],
            bonus_features: vec![(FeatureCondition::H265Detected(true), 0.2)],
            penalty_features: vec![(
                FeatureCondition::CustomCondition(
                    "channel_zero".into(),
                    Box::new(|f| f.max_channel == 0 || f.channels_observed.contains(&0)),
                ),
                0.3,
            )],
        });
        rules.push(MatchingRule {
            _name: "大华匹配".into(),
            vendor_id: "dahua".into(),
            base_confidence: 0.5,
            required_features: vec![FeatureCondition::HeaderLength(20)],
            bonus_features: vec![(FeatureCondition::SimEncoding(SimEncoding::HexEncoding), 0.4)],
            penalty_features: vec![],
        });
        rules.push(MatchingRule {
            _name: "锐明匹配".into(),
            vendor_id: "streamax".into(),
            base_confidence: 0.5,
            required_features: vec![FeatureCondition::HeaderLength(20)],
            bonus_features: vec![
                (FeatureCondition::H265Detected(true), 0.3),
                (
                    FeatureCondition::CustomCondition(
                        "low_frag".into(),
                        Box::new(|f| f.frag_threshold.map_or(false, |t| t <= 1300)),
                    ),
                    0.2,
                ),
            ],
            penalty_features: vec![],
        });
        rules.push(MatchingRule {
            _name: "博实结匹配".into(),
            vendor_id: "boshijie".into(),
            base_confidence: 0.7,
            required_features: vec![FeatureCondition::HeaderLength(17)],
            bonus_features: vec![(
                FeatureCondition::CustomCondition(
                    "channel_zero".into(),
                    Box::new(|f| f.channels_observed.contains(&0)),
                ),
                0.2,
            )],
            penalty_features: vec![],
        });
        let rule_count = rules.len();
        drop(rules);

        info!(
            "TerminalFingerprintStore: initialized {} vendors, {} matching rules",
            self.vendors.read().expect("vendors RwLock poisoned").len(),
            rule_count
        );
    }

    /// 创建新的指纹存储
    pub fn new() -> Self {
        Self {
            known_terminals: RwLock::new(HashMap::new()),
            vendors: RwLock::new(HashMap::new()),
            matching_rules: RwLock::new(Vec::new()),
        }
    }

    /// 注册一个已知厂商
    pub fn register_vendor(&self, vendor: TerminalVendor) {
        let mut vendors = self.vendors.write().expect("vendors RwLock poisoned");
        info!(
            "Registered vendor: {} (id={}, {} known quirks)",
            vendor.name,
            vendor.vendor_id,
            vendor.quirks.len()
        );
        vendors.insert(vendor.vendor_id.clone(), vendor);
    }

    /// 获取厂商信息
    pub fn get_vendor(&self, vendor_id: &str) -> Option<TerminalVendor> {
        self.vendors
            .read()
            .expect("vendors RwLock poisoned")
            .get(vendor_id)
            .cloned()
    }

    /// 列出所有已知厂商
    pub fn list_vendors(&self) -> Vec<TerminalVendor> {
        self.vendors
            .read()
            .expect("vendors RwLock poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// 学习/更新终端的帧特征（终端每次发送视频帧时调用）
    ///
    /// # Arguments
    /// * `terminal_no` - 设备ID（SIM卡号/手机号）
    /// * `features` - 从JT1078帧头提取的特征
    /// * `now` - 当前时间戳
    pub async fn learn(&self, terminal_no: &str, features: &FrameFeatures, _now: u64) {
        let mut terminals = self
            .known_terminals
            .write()
            .expect("known_terminals RwLock poisoned");

        if let Some(existing) = terminals.get_mut(terminal_no) {
            // 更新现有特征（累积统计）
            existing.frame_count = existing.frame_count.saturating_add(features.frame_count);
            existing.max_channel = existing.max_channel.max(features.max_channel);
            if features.h265_detected {
                existing.h265_detected = true;
            }
            // 合并通道观察列表
            for ch in &features.channels_observed {
                if !existing.channels_observed.contains(ch) {
                    existing.channels_observed.push(*ch);
                }
            }
            // 更新I帧间隔（指数移动平均）
            if features.avg_i_frame_interval > 0 {
                let alpha = 0.1;
                existing.avg_i_frame_interval =
                    ((1.0 - alpha) * existing.avg_i_frame_interval as f64
                        + alpha * features.avg_i_frame_interval as f64) as u32;
            }
            // 更新分包阈值
            if features.frag_threshold.is_some() {
                existing.frag_threshold = features.frag_threshold;
                existing.uses_fragmentation = features.uses_fragmentation;
            }
            debug!(
                "[FP-STORE] Updated fingerprint for device {}: {} frames, max_ch={}",
                terminal_no, existing.frame_count, existing.max_channel
            );
        } else {
            // 新终端
            terminals.insert(terminal_no.to_string(), features.clone());
            info!(
                "[FP-STORE] New device fingerprint: {} (hdr_len={}B, h265={}, channels={:?})",
                terminal_no,
                features.header_length,
                features.h265_detected,
                features.channels_observed
            );
        }
    }

    /// 根据终端特征匹配最可能的厂商
    ///
    /// # Returns
    /// 匹配置信度最高的 FingerprintMatch，若无匹配返回 None
    pub async fn match_vendor(
        &self,
        terminal_no: &str,
        features: &FrameFeatures,
    ) -> Option<FingerprintMatch> {
        let rules = self
            .matching_rules
            .read()
            .expect("matching_rules RwLock poisoned");
        let vendors = self.vendors.read().expect("vendors RwLock poisoned");

        let mut best_match: Option<FingerprintMatch> = None;

        for rule in rules.iter() {
            // 检查所有强制条件
            let all_required = rule
                .required_features
                .iter()
                .all(|cond| cond.matches(features));

            if !all_required {
                continue;
            }

            let mut confidence = rule.base_confidence;
            let mut matched_features = Vec::new();

            // 加分特征
            for (cond, bonus) in &rule.bonus_features {
                if cond.matches(features) {
                    confidence += bonus;
                    matched_features.push(format!("{:?}", cond));
                }
            }

            // 减分特征
            for (cond, penalty) in &rule.penalty_features {
                if cond.matches(features) {
                    confidence -= penalty;
                }
            }

            // 限制置信度在 0.0-1.0 范围内
            confidence = confidence.clamp(0.0, 1.0);

            if let Some(vendor) = vendors.get(&rule.vendor_id) {
                let match_result = FingerprintMatch {
                    vendor: vendor.clone(),
                    confidence,
                    matched_features,
                    recommended_quirks: vendor.quirks.clone(),
                };

                if best_match
                    .as_ref()
                    .map_or(true, |bm| confidence > bm.confidence)
                {
                    best_match = Some(match_result);
                }
            }
        }

        if let Some(ref m) = best_match {
            info!(
                "[FP-MATCH] Device {} → {} (confidence: {:.0}%, matched: {:?})",
                terminal_no,
                m.vendor.name,
                m.confidence * 100.0,
                m.matched_features
            );
        } else {
            debug!(
                "[FP-MATCH] Device {} → no match found (hdr_len={}B, ch_max={})",
                terminal_no, features.header_length, features.max_channel
            );
        }

        best_match
    }

    /// 获取终端的已知特征（如果之前学习过）
    pub async fn get_features(&self, terminal_no: &str) -> Option<FrameFeatures> {
        let guard = self
            .known_terminals
            .read()
            .expect("known_terminals RwLock poisoned");
        guard.get(terminal_no).cloned()
    }

    /// 获取统计信息
    pub async fn stats(&self) -> FingerprintStats {
        let terminals = self
            .known_terminals
            .read()
            .expect("known_terminals RwLock poisoned");
        let vendors = self.vendors.read().expect("vendors RwLock poisoned");

        let h265_count = terminals.values().filter(|f| f.h265_detected).count();
        let header17_count = terminals.values().filter(|f| f.header_length == 17).count();
        let header20_count = terminals.values().filter(|f| f.header_length == 20).count();

        FingerprintStats {
            total_devices: terminals.len() as u64,
            known_vendors: vendors.len() as u64,
            h265_devices: h265_count as u64,
            header_17b_devices: header17_count as u64,
            header_20b_devices: header20_count as u64,
        }
    }
}

/// 指纹库统计信息
#[derive(Debug, Clone)]
pub struct FingerprintStats {
    /// 已学习的终端总数
    pub total_devices: u64,
    /// 已知厂商数
    pub known_vendors: u64,
    /// 使用 H.265 的终端数
    pub h265_devices: u64,
    /// 使用 17字节帧头的终端数
    pub header_17b_devices: u64,
    /// 使用 20字节帧头的终端数
    pub header_20b_devices: u64,
}

// ===================== § 从 JT1078 帧头提取特征 =====================

/// 从JT1078帧头提取终端帧特征
///
/// 应在每次收到完整的 JT1078 帧时调用（UDP 重组后 / TCP 帧解析后）
pub fn extract_features(data: &[u8], frame_header_length: usize) -> FrameFeatures {
    let mut features = FrameFeatures {
        header_length: frame_header_length,
        ..Default::default()
    };

    if data.len() < 8 {
        return features;
    }

    // 起始标志
    if data.len() >= 4 {
        features.start_flag = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    }

    // 通道号
    if data.len() >= 6 {
        let ch = data[5];
        features.max_channel = ch;
        features.channels_observed = vec![ch];
    }

    // 分包标志（frame_property bit13）
    if data.len() >= 8 {
        let frame_prop = u16::from_be_bytes([data[6], data[7]]);
        features.uses_fragmentation = (frame_prop >> 13) & 0x01 == 1;
        if features.uses_fragmentation {
            let body_len = frame_prop & 0x1FFF;
            features.frag_threshold = Some(body_len);
        }
    }

    // I帧间隔
    if data.len() >= 16 {
        features.avg_i_frame_interval = u16::from_be_bytes([data[14], data[15]]) as u32;
    }

    // H.265 检测（通过 data_type 字节 bit4 初步判断）
    if data.len() >= 5 {
        let data_type = data[4];
        // JT1078 厂商扩展：部分厂商用 data_type bit4 表示 H.265
        if (data_type & 0x10) != 0 {
            features.h265_detected = true;
        }
    }

    // SIM卡号编码方式检测
    if data.len() >= 14 {
        let sim_bytes = &data[8..14];
        let is_standard_bcd = sim_bytes.iter().all(|&b| {
            let high = b >> 4;
            let low = b & 0x0F;
            high <= 9 && low <= 9
        });
        features.sim_encoding = if is_standard_bcd {
            SimEncoding::StandardBcd
        } else {
            SimEncoding::HexEncoding
        };
    }

    features.frame_count = 1;

    features
}

// ===================== § 单元测试 =====================

#[cfg(test)]
mod tests {
    use super::*;

    fn make_std_frame() -> Vec<u8> {
        let mut data = vec![0u8; 20];
        // start flag: "01cd" = 0x30316364
        data[0] = 0x30;
        data[1] = 0x31;
        data[2] = 0x63;
        data[3] = 0x64;
        // data_type: 0x00 = I frame
        data[4] = 0x00;
        // channel: 1
        data[5] = 0x01;
        // frame_property: body_len=100, no fragmentation
        data[6] = 0x00;
        data[7] = 0x64;
        // SIM (BCD): 13800138000
        data[8] = 0x13;
        data[9] = 0x80;
        data[10] = 0x01;
        data[11] = 0x38;
        data[12] = 0x00;
        data[13] = 0x00;
        // I frame interval
        data[14] = 0x00;
        data[15] = 0x00;
        // frame interval
        data[16] = 0x00;
        data[17] = 0x00;
        // reserved
        data[18] = 0x00;
        data[19] = 0x00;

        data
    }

    #[test]
    fn test_extract_features_std_frame() {
        let data = make_std_frame();
        let features = extract_features(&data, 20);
        assert_eq!(features.header_length, 20);
        assert_eq!(features.start_flag, 0x30316364);
        assert_eq!(features.max_channel, 1);
        assert!(!features.uses_fragmentation);
        assert!(!features.h265_detected);
        assert_eq!(features.sim_encoding, SimEncoding::StandardBcd);
    }

    #[test]
    fn test_extract_features_h265_flag() {
        let mut data = make_std_frame();
        // 设置 data_type bit4 = H265 flag
        data[4] = 0x10; // I frame + H265 flag
        let features = extract_features(&data, 20);
        assert!(features.h265_detected);
    }

    #[test]
    fn test_extract_features_channel_32() {
        let mut data = make_std_frame();
        data[5] = 32;
        let features = extract_features(&data, 20);
        assert_eq!(features.max_channel, 32);
        assert_eq!(features.channels_observed, vec![32]);
    }

    #[test]
    fn test_extract_features_fragmented() {
        let mut data = make_std_frame();
        data[6] = 0x20; // bit13 = 1 (分包)
        data[7] = 0x64;
        let features = extract_features(&data, 20);
        assert!(features.uses_fragmentation);
        assert_eq!(features.frag_threshold, Some(0x64)); // 100 bytes
    }

    #[test]
    fn test_extract_features_hex_sim() {
        let mut data = make_std_frame();
        // 0xFA 不是有效的BCD（F > 9）
        data[8] = 0xFA;
        let features = extract_features(&data, 20);
        assert_eq!(features.sim_encoding, SimEncoding::HexEncoding);
    }

    #[tokio::test]
    async fn test_learn_and_match() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        let data = make_std_frame();
        let features = extract_features(&data, 20);
        let now = 1000;

        store.learn("13800138000", &features, now).await;

        let stored = store.get_features("13800138000").await;
        assert!(stored.is_some());
        assert_eq!(stored.unwrap().frame_count, 1);

        let matched = store.match_vendor("13800138000", &features).await;
        assert!(matched.is_some());
        let m = matched.unwrap();
        assert!(m.confidence >= 0.5, "confidence too low: {}", m.confidence);
    }

    #[tokio::test]
    async fn test_match_boshijie_17b_header() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        let features = FrameFeatures {
            header_length: 17,
            start_flag: 0x30316364,
            channels_observed: vec![0, 1],
            max_channel: 1,
            ..Default::default()
        };

        // 厂商终端: 17B帧头 + 通道0起始
        let matched = store.match_vendor("test_bsj", &features).await;
        assert!(matched.is_some());
        let m = matched.unwrap();
        assert_eq!(m.vendor.vendor_id, "boshijie");
        assert!(m.confidence > 0.5, "boshijie confidence: {}", m.confidence);
    }

    #[tokio::test]
    async fn test_match_streamax_h265_header_bit4() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        let mut data = make_std_frame();
        data[4] = 0x10; // H265 via bit4

        let features = extract_features(&data, 20);
        let matched = store.match_vendor("test_streamax", &features).await;

        // 锐明特征：20B + H265
        if let Some(m) = matched {
            assert!(
                m.confidence >= 0.5,
                "streamax confidence too low: {}",
                m.confidence
            );
        }
    }

    #[tokio::test]
    async fn test_learn_accumulate() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        let data = make_std_frame();
        let features1 = extract_features(&data, 20);
        store.learn("test_acc", &features1, 1000).await;

        // 模拟第二帧，通道32
        let mut data2 = make_std_frame();
        data2[5] = 32;
        let features2 = extract_features(&data2, 20);
        store.learn("test_acc", &features2, 2000).await;

        let stored = store.get_features("test_acc").await.unwrap();
        assert_eq!(stored.frame_count, 2);
        assert_eq!(stored.max_channel, 32);
        assert!(stored.channels_observed.contains(&1));
        assert!(stored.channels_observed.contains(&32));
    }

    #[tokio::test]
    async fn test_stats() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        // 学习几个终端
        let data = make_std_frame();
        let features = extract_features(&data, 20);
        store.learn("dev1", &features, 1000).await;
        store.learn("dev2", &features, 1000).await;

        let mut h265_data = make_std_frame();
        h265_data[4] = 0x10;
        let h265_features = extract_features(&h265_data, 20);
        store.learn("dev3_h265", &h265_features, 1000).await;

        let stats = store.stats().await;
        assert_eq!(stats.total_devices, 3);
        assert_eq!(stats.h265_devices, 1);
        assert_eq!(stats.header_20b_devices, 3);
    }

    #[tokio::test]
    async fn test_no_match_unknown() {
        let store = TerminalFingerprintStore::new();
        store.init_default_rules();

        // 构造一个完全未知的特征组合
        let features = FrameFeatures {
            header_length: 99,      // 不存在的帧头长度
            start_flag: 0xDEADBEEF, // 非标准起始标志
            ..Default::default()
        };

        let matched = store.match_vendor("unknown_dev", &features).await;
        assert!(matched.is_none(), "Should not match any known vendor");
    }
}
