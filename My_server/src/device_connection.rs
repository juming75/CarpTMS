//! 全局设备连接管理器
//!
//! 维护 terminal_no → mpsc::Sender<Vec<u8>> 映射，使 HTTP API 处理器
//! 能够向已连接的终端发送 JT808/JT1078 命令。
//!
//! [PERF] 使用 DashMap 替代 Mutex<HashMap>，减少锁争用，提升热路径并发性能；
//! 使用 tokio::sync::mpsc 通道传输命令数据。

use dashmap::DashMap;
use std::net::SocketAddr;
use std::sync::OnceLock;
use tokio::sync::mpsc;

use crate::protocols::jt808::version::{strip_leading_zeros, Jt808Version};

/// 命令通道容量
const CHANNEL_CAPACITY: usize = 256;

/// 全局设备连接管理器单例
pub struct DeviceConnectionManager {
    senders: DashMap<String, mpsc::Sender<Vec<u8>>>,
    /// 设备最后已知的网络地址
    addresses: DashMap<String, SocketAddr>,
    /// hex_id → phone映射（JT1078帧中的终端ID十六进制 → JT808注册的手机号）
    hex_to_phone: DashMap<String, String>,
    /// IP地址 → phone映射（用于通过IP关联JT808和JT1078连接）
    ip_to_phone: DashMap<String, String>,
    /// SIM卡号 → phone映射（用于通过SIM卡号关联JT1078视频流和JT808注册）
    sim_to_phone: DashMap<String, String>,
    /// phone → 协议版本映射（终端注册时实际协商的版本，用于编码下行指令）
    phone_to_version: DashMap<String, u8>,
}

impl DeviceConnectionManager {
    /// 获取全局单例
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<DeviceConnectionManager> = OnceLock::new();
        INSTANCE.get_or_init(|| DeviceConnectionManager {
            senders: DashMap::new(),
            addresses: DashMap::new(),
            hex_to_phone: DashMap::new(),
            ip_to_phone: DashMap::new(),
            sim_to_phone: DashMap::new(),
            phone_to_version: DashMap::new(),
        })
    }

    /// 注册设备连接，返回 receiver 供写入任务使用
    /// terminal_no 将被去除前导零后作为 DCM Key
    pub fn register(&self, terminal_no: &str) -> mpsc::Receiver<Vec<u8>> {
        let dcm_key = strip_leading_zeros(terminal_no);
        if dcm_key.is_empty() {
            tracing::warn!(
                "[DEV-CONN] Invalid terminal_no '{}', cannot register",
                terminal_no
            );
            let (_tx, rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAPACITY);
            return rx;
        }
        let (tx, rx) = mpsc::channel::<Vec<u8>>(CHANNEL_CAPACITY);
        if self.senders.remove(&dcm_key).is_some() {
            tracing::warn!(
                "[DEV-CONN] Device {} already registered, replacing old connection",
                dcm_key
            );
        }
        self.senders.insert(dcm_key.clone(), tx);
        tracing::info!(
            "[DEV-CONN] Device {} (raw={}) registered in connection manager",
            dcm_key,
            terminal_no
        );
        rx
    }

    /// 注册IP地址到phone的映射（用于通过IP关联JT808和JT1078连接）
    /// phone 将被去除前导零后存储
    pub fn register_ip(&self, ip: &str, phone: &str) {
        let dcm_key = strip_leading_zeros(phone);
        self.ip_to_phone.insert(ip.to_string(), dcm_key.clone());
        tracing::info!(
            "[DEV-CONN] Registered IP mapping: {} → {} (raw={})",
            ip,
            dcm_key,
            phone
        );
    }

    /// 根据IP地址获取对应的phone（已去除前导零）
    pub fn get_phone_by_ip(&self, ip: &str) -> Option<String> {
        self.ip_to_phone.get(ip).map(|v| v.clone())
    }

    /// 删除指定 IP 的映射，返回被删除的 phone
    /// 用于 TCP 连接断开时仅清理当前连接的 IP 映射，避免误删控制连接
    pub fn remove_ip_mapping(&self, ip: &str) -> Option<String> {
        self.ip_to_phone.remove(ip).map(|(_, v)| v)
    }

    /// 注册SIM卡号到phone的映射（用于通过SIM卡号关联JT1078视频流和JT808注册）
    /// phone 将被去除前导零后存储
    pub fn register_sim(&self, sim_card_no: &str, phone: &str) {
        let dcm_key = strip_leading_zeros(phone);
        self.sim_to_phone
            .insert(sim_card_no.to_string(), dcm_key.clone());
        tracing::info!(
            "[DEV-CONN] Registered SIM mapping: {} → {} (raw={})",
            sim_card_no,
            dcm_key,
            phone
        );
    }

    /// 根据SIM卡号获取对应的phone（已去除前导零）
    pub fn get_phone_by_sim(&self, sim_card_no: &str) -> Option<String> {
        self.sim_to_phone.get(sim_card_no).map(|v| v.clone())
    }

    /// 根据SIM卡号前缀获取对应的phone（用于SIM卡号不完整时的模糊匹配）
    /// 返回第一个匹配前缀的映射（SIM卡号前6-11位即可匹配）
    pub fn get_phone_by_sim_prefix(&self, sim_prefix: &str) -> Option<String> {
        let prefix_stripped = sim_prefix.trim_start_matches('0');
        for entry in self.sim_to_phone.iter() {
            let sim_stripped = entry.key().trim_start_matches('0');
            if sim_stripped.starts_with(prefix_stripped) && prefix_stripped.len() >= 6 {
                tracing::info!(
                    "[DEV-CONN] SIM前缀匹配: prefix={} → SIM={} → phone={}",
                    sim_prefix,
                    entry.key(),
                    entry.value()
                );
                return Some(entry.value().clone());
            }
        }
        None
    }

    /// 获取所有SIM→phone映射（用于诊断/快照）
    pub fn get_all_sim_mappings(&self) -> Vec<(String, String)> {
        self.sim_to_phone
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect()
    }

    /// 注册终端协商的协议版本（终端注册/鉴权成功时调用）
    /// version_code: 0=V2011, 1=V2013, 2=V2019
    /// phone 将被去除前导零后作为Key
    pub fn register_version(&self, phone: &str, version_code: u8) {
        let dcm_key = strip_leading_zeros(phone);
        self.phone_to_version.insert(dcm_key.clone(), version_code);
        tracing::info!(
            "[DEV-CONN] Registered protocol version for {} (raw={}): code={}",
            dcm_key,
            phone,
            version_code
        );
    }

    /// 查询终端协商的协议版本码（用于编码下行指令）
    /// phone 将被去除前导零后查询
    pub fn get_version_code(&self, phone: &str) -> Option<u8> {
        let dcm_key = strip_leading_zeros(phone);
        self.phone_to_version.get(&dcm_key).map(|v| *v)
    }

    /// 获取所有IP→phone映射（用于诊断/快照）
    pub fn get_all_ip_mappings(&self) -> Vec<(String, String)> {
        self.ip_to_phone
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect()
    }

    /// 获取所有 hex_id→phone 映射（用于快照恢复）
    pub fn get_all_hex_mappings(&self) -> Vec<(String, String)> {
        self.hex_to_phone
            .iter()
            .map(|e| (e.key().clone(), e.value().clone()))
            .collect()
    }

    /// 获取所有 phone→协议版本 映射（用于快照恢复）
    pub fn get_all_versions(&self) -> Vec<(String, u8)> {
        self.phone_to_version
            .iter()
            .map(|e| (e.key().clone(), *e.value()))
            .collect()
    }

    /// 注册hex_id到phone的映射（JT1078帧中的终端ID十六进制 → JT808注册的手机号）
    /// phone 将被去除前导零后存储
    pub fn register_hex_id(&self, hex_id: &str, phone: &str) {
        let dcm_key = strip_leading_zeros(phone);
        self.hex_to_phone
            .insert(hex_id.to_string(), dcm_key.clone());
        tracing::info!(
            "[DEV-CONN] Registered hex_id mapping: {} → {} (raw={})",
            hex_id,
            dcm_key,
            phone
        );
    }

    /// 根据hex_id获取对应的phone（已去除前导零）
    pub fn get_phone_by_hex_id(&self, hex_id: &str) -> Option<String> {
        self.hex_to_phone.get(hex_id).map(|v| v.clone())
    }

    /// 注销设备连接
    /// terminal_no 将被去除前导零后查询
    pub fn unregister(&self, terminal_no: &str) {
        let dcm_key = strip_leading_zeros(terminal_no);
        self.senders.remove(&dcm_key);
        self.addresses.remove(&dcm_key);
        self.hex_to_phone.retain(|_, v| v != &dcm_key);
        self.phone_to_version.remove(&dcm_key);
        self.ip_to_phone.retain(|_, v| v != &dcm_key);
        self.sim_to_phone.retain(|_, v| v != &dcm_key);
        tracing::info!(
            "[DEV-CONN] Device {} (raw={}) unregistered from connection manager",
            dcm_key,
            terminal_no
        );
    }

    /// 统一版本解析：DCM协商版本 → V2011（最兼容）
    /// 所有下行指令应通过此函数获取设备协议版本，避免硬编码版本号
    /// 调用方可在DCM无版本时自行查询DB，但最终fallback始终为V2011
    pub fn resolve_device_version(
        &self,
        terminal_no: &str,
        db_version: Option<Jt808Version>,
    ) -> Jt808Version {
        // 1. 优先DCM中终端实际协商的版本
        if let Some(code) = self.get_version_code(terminal_no) {
            let v = match code {
                0 => Jt808Version::V2011,
                1 => Jt808Version::V2013,
                _ => Jt808Version::V2019,
            };
            tracing::info!(
                "[VERSION-RESOLVE] device={}: DCM version code={} -> {:?}",
                terminal_no,
                code,
                v
            );
            return v;
        }
        // 2. DCM无版本时，使用调用方提供的DB版本（如果有）
        if let Some(v) = db_version {
            tracing::info!(
                "[VERSION-RESOLVE] device={}: DB version -> {:?}",
                terminal_no,
                v
            );
            return v;
        }
        // 3. 默认V2011（最兼容，支持所有设备）
        tracing::info!(
            "[VERSION-RESOLVE] device={}: fallback to V2011 (max compatibility)",
            terminal_no
        );
        Jt808Version::V2011
    }

    /// 向设备发送命令数据
    /// 返回 Ok(()) 表示已入队，Err 表示设备未连接或通道已满
    /// terminal_no 将被去除前导零后查询
    pub fn send_to(&self, terminal_no: &str, data: Vec<u8>) -> Result<(), String> {
        let dcm_key = strip_leading_zeros(terminal_no);
        if dcm_key.is_empty() {
            return Err(format!("Invalid terminal_no '{}'", terminal_no));
        }
        let data_len = data.len();
        if let Some(tx) = self.senders.get(&dcm_key) {
            match tx.try_send(data) {
                Ok(()) => {
                    tracing::info!(
                        "[DEV-CONN] Command sent to device {} (raw={}): {} bytes",
                        dcm_key,
                        terminal_no,
                        data_len
                    );
                    Ok(())
                },
                Err(mpsc::error::TrySendError::Full(_)) => {
                    Err(format!("Command queue full for device {}", dcm_key))
                },
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    Err(format!("Command channel closed for device {}", dcm_key))
                },
            }
        } else {
            Err(format!(
                "Device {} (raw={}) not connected",
                dcm_key, terminal_no
            ))
        }
    }

    /// 检查设备是否已连接
    /// terminal_no 将被去除前导零后查询
    pub fn is_connected(&self, terminal_no: &str) -> bool {
        let dcm_key = strip_leading_zeros(terminal_no);
        if dcm_key.is_empty() {
            return false;
        }
        self.senders.contains_key(&dcm_key)
    }

    /// 获取已连接设备数量
    pub fn connected_count(&self) -> usize {
        self.senders.len()
    }

    /// 获取所有已连接设备ID列表
    pub fn connected_devices(&self) -> Vec<String> {
        self.senders.iter().map(|e| e.key().clone()).collect()
    }

    // ============== 地址跟踪 ==============

    /// 更新设备的最后已知地址（连接建立时调用）
    /// terminal_no 将被去除前导零后存储
    pub fn update_address(&self, terminal_no: &str, addr: SocketAddr) {
        let dcm_key = strip_leading_zeros(terminal_no);
        self.addresses.insert(dcm_key.clone(), addr);
        tracing::debug!(
            "[DEV-CONN] Updated address for {} (raw={}): {}",
            dcm_key,
            terminal_no,
            addr
        );
    }

    /// 获取设备的最后已知地址，同时从地址表中移除（断开连接时调用）
    /// terminal_no 将被去除前导零后查询
    pub fn take_address(&self, terminal_no: &str) -> Option<SocketAddr> {
        let dcm_key = strip_leading_zeros(terminal_no);
        self.addresses.remove(&dcm_key).map(|(_, v)| v)
    }
}
