//! / BSJ协议适配器
// 使用 BSJ Protocol (帧头: 0x2D 0x2D) 与旧服务器通讯

use crate::protocols::bsj::{BSJProtocol, BsjCommand};
use crate::sync::config::LegacyServerConfig;
use crate::sync::models::{LegacyGpsData, LegacyUser, LegacyVehicle};
use anyhow::{anyhow, Result};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufStream};
use tokio::net::TcpStream;
use tracing::{debug, error, info, warn};

/// BSJ协议适配器
pub struct BsjAdapter {
    config: LegacyServerConfig,
    stream: Option<BufStream<TcpStream>>,
    connected: bool,
}

impl BsjAdapter {
    /// 创建新的适配器实例
    pub fn new(config: LegacyServerConfig) -> Self {
        Self {
            config,
            stream: None,
            connected: false,
        }
    }

    /// 连接到旧服务器
    pub async fn connect(&mut self) -> Result<()> {
        if self.connected {
            info!("Already connected to BSJ server");
            return Ok(());
        }

        let addr = format!("{}:{}", self.config.host, self.config.port);
        info!("Connecting to BSJ server at {}...", addr);

        match TcpStream::connect(&addr).await {
            Ok(stream) => {
                self.stream = Some(BufStream::new(stream));
                self.connected = true;

                info!("Connected to BSJ server: {}", addr);
                Ok(())
            },
            Err(e) => {
                error!("Failed to connect to BSJ server: {}", e);
                Err(anyhow!("Connection failed: {}", e))
            },
        }
    }

    /// 断开连接
    pub async fn disconnect(&mut self) {
        if let Some(mut stream) = self.stream.take() {
            let _ = stream.shutdown().await;
            info!("Disconnected from BSJ server");
        }
        self.connected = false;
    }

    /// 检查连接状态
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// 发送认证
    pub async fn authenticate(&mut self) -> Result<bool> {
        if !self.connected {
            return Err(anyhow!("Not connected to server"));
        }

        info!("Authenticating to BSJ server...");

        // 构建认证包 (数据内容需要根据实际协议定义)
        let auth_data = vec![1u8]; // 1表示认证成功
        let protocol = BSJProtocol::new();
        let packet = protocol.build_packet(BsjCommand::Auth, &auth_data)?;

        self.send(&packet).await?;

        // 读取响应
        let response = self.receive().await?;

        // 解析响应
        if response.len() >= 3 {
            let header = &response[0..2];
            if header == crate::protocols::bsj::BSJ_FRAME_HEADER {
                // 检查命令ID
                let cmd_id = response[2];
                if cmd_id == BsjCommand::Auth.as_u8() {
                    // 提取认证结果
                    let data_start = 11; // 帧头(2) + CMD(1) + 长度(2) + IP(4) + 保留(2)
                    if data_start < response.len() {
                        let result = response[data_start];
                        info!("Authentication result: {}", result);
                        return Ok(result == 1);
                    }
                }
            }
        }

        Ok(false)
    }

    /// 查询车辆列表
    pub async fn fetch_vehicles(&mut self) -> Result<Vec<LegacyVehicle>> {
        self.ensure_connected().await?;

        info!("Fetching vehicles from BSJ server...");

        let protocol = BSJProtocol::new();
        let packet = protocol.build_packet(BsjCommand::VehicleQuery, &[])?;
        self.send(&packet).await?;

        // 读取响应
        let response_buf = self.receive_full_packet(Duration::from_secs(10)).await?;

        // 解析车辆列表
        self.parse_vehicle_response(&response_buf)
    }

    /// 查询用户列表
    pub async fn fetch_users(&mut self) -> Result<Vec<crate::sync::models::LegacyUser>> {
        self.ensure_connected().await?;

        info!("Fetching users from BSJ server...");

        let protocol = BSJProtocol::new();
        let packet = protocol.build_packet(BsjCommand::UserQuery, &[])?;
        self.send(&packet).await?;

        let response_buf = self.receive_full_packet(Duration::from_secs(10)).await?;

        self.parse_user_response(&response_buf)
    }

    /// 查询GPS历史数据
    pub async fn fetch_gps_history(
        &mut self,
        terminal_no: &str,
        start_time: i64,
        end_time: i64,
    ) -> Result<Vec<crate::sync::models::LegacyGpsData>> {
        self.ensure_connected().await?;

        info!(
            "Fetching GPS history for device {} from {} to {}",
            terminal_no, start_time, end_time
        );

        // 构建GPS历史查询请求
        let mut query_data = Vec::new();

        // 设备ID (简化格式,可能需要根据实际协议调整)
        let device_bytes = terminal_no.as_bytes();
        query_data.extend_from_slice(device_bytes);

        // 开始时间
        query_data.extend_from_slice(&start_time.to_be_bytes());

        // 结束时间
        query_data.extend_from_slice(&end_time.to_be_bytes());

        let protocol = BSJProtocol::new();
        let packet = protocol.build_packet(BsjCommand::GpsHistoryQuery, &query_data)?;
        self.send(&packet).await?;

        let response_buf = self.receive_full_packet(Duration::from_secs(15)).await?;

        self.parse_gps_response(&response_buf)
    }

    /// 发送心跳
    pub async fn send_heartbeat(&mut self) -> Result<()> {
        if !self.connected {
            return Err(anyhow!("Not connected to server"));
        }

        let protocol = BSJProtocol::new();
        let packet = protocol.build_packet(BsjCommand::RealtimePush, &[])?;
        self.send(&packet).await?;

        debug!("Heartbeat sent");
        Ok(())
    }

    /// 发送数据
    async fn send(&mut self, data: &[u8]) -> Result<()> {
        if let Some(stream) = self.stream.as_mut() {
            stream.write_all(data).await?;
            stream.flush().await?;
            debug!("Sent {} bytes: {:02X?}", data.len(), data);
            Ok(())
        } else {
            Err(anyhow!("Not connected to server"))
        }
    }

    /// 接收数据
    async fn receive(&mut self) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; 8192];
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| anyhow!("Not connected to server"))?;

        let n = stream.read(&mut buf).await?;
        if n == 0 {
            return Err(anyhow!("Connection closed by server"));
        }

        buf.truncate(n);
        debug!("Received {} bytes", n);
        Ok(buf)
    }

    /// 接收完整的数据包
    async fn receive_full_packet(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        let mut response_buf = Vec::new();
        let mut temp_buf = vec![0u8; 8192];

        match tokio::time::timeout(timeout, async {
            while let Some(stream) = self.stream.as_mut() {
                let n = stream.read(&mut temp_buf).await?;

                if n == 0 {
                    break;
                }

                response_buf.extend_from_slice(&temp_buf[..n]);

                // 检查是否收到完整的BSJ数据包
                // 格式: 帧头(2B) + CMD(1B) + 长度(2B) + IP(4B) + 保留(2B) + 数据 + Xor(1B) + 帧尾(1B)
                if response_buf.len() >= 13 {
                    let length = u16::from_be_bytes([response_buf[3], response_buf[4]]) as usize;
                    let total_len = 11 + length + 2; // 头部(11) + 数据(length) + XOR(1) + 帧尾(1)

                    if response_buf.len() >= total_len {
                        break;
                    }
                }
            }

            Ok::<(), anyhow::Error>(())
        })
        .await
        {
            Ok(_) => {},
            Err(_) => {
                warn!("Receive packet timeout");
            },
        }

        debug!("Received full packet: {} bytes", response_buf.len());
        Ok(response_buf)
    }

    /// 确保连接状态
    async fn ensure_connected(&mut self) -> Result<()> {
        if !self.connected {
            self.connect().await?;
        }
        Ok(())
    }

    /// 解析车辆响应(基于BSJ协议响应格式)
    ///
    /// BSJ协议响应数据段格式:
    /// [车辆数量(2B BE)] + [车辆数据块...]
    ///
    /// 每辆车数据块格式(~96字节):
    /// - DeviceID: 16字节 ASCII
    /// - PlateNumber: 16字节 ASCII
    /// - VehicleType: 16字节 ASCII
    /// - Status: 1字节 (0=离线, 1=在线)
    /// - Phone: 16字节 ASCII
    /// - SIMCard: 16字节 ASCII
    /// - InstallDate: 16字节 ASCII (YYYY-MM-DD)
    /// - ExpireDate: 16字节 ASCII (YYYY-MM-DD)
    fn parse_vehicle_response(&self, data: &[u8]) -> Result<Vec<LegacyVehicle>> {
        debug!("Parsing BSJ vehicle response: {} bytes", data.len());
        let mut vehicles = Vec::new();

        // 跳过BSJ帧头(11字节)和帧尾(2字节),提取数据段
        let data_start = 11;
        let data_end = data.len().saturating_sub(2);

        if data_end <= data_start || data.len() < 13 {
            warn!("BSJ vehicle response too short: {} bytes", data.len());
            return Ok(vehicles);
        }

        let payload = &data[data_start..data_end];
        if payload.len() < 2 {
            return Ok(vehicles);
        }

        // 解析车辆数量
        let vehicle_count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
        let vehicle_size = 96;

        for i in 0..vehicle_count.min(100) {
            let offset = 2 + i * vehicle_size;
            if offset + vehicle_size > payload.len() {
                break;
            }
            let slice = &payload[offset..offset + vehicle_size];

            let vehicle = LegacyVehicle {
                VehicleID: Self::read_str_field(slice, 0, 16),
                PlateNumber: Self::read_str_field(slice, 16, 32),
                DeviceID: Self::read_str_field(slice, 16, 32),
                VehicleType: Self::read_str_or_default(slice, 32, 48, "未知类型".to_string()),
                Status: slice.get(48).copied().unwrap_or(0) as i32,
                Phone: Self::read_optional_field(slice, 49, 65),
                SIMCard: Self::read_optional_field(slice, 65, 81),
                InstallDate: Self::read_optional_field(slice, 81, 97),
                ExpireDate: Self::read_optional_field(slice, 97, 113),
            };

            if !vehicle.VehicleID.is_empty() && vehicle.VehicleID.len() > 1 {
                vehicles.push(vehicle);
            }
        }

        info!(
            "Parsed {} vehicles from BSJ response ({} total announced)",
            vehicles.len(),
            vehicle_count
        );
        Ok(vehicles)
    }

    /// 解析用户响应(基于BSJ协议响应格式)
    ///
    /// BSJ协议响应数据段格式:
    /// [用户数量(2B BE)] + [用户数据块...]
    ///
    /// 每个用户数据块格式(~128字节):
    /// - UserID: 16字节 ASCII
    /// - Username: 16字节 ASCII
    /// - Password: 32字节 ASCII
    /// - RealName: 16字节 ASCII
    /// - Phone: 16字节 ASCII
    /// - Email: 16字节 ASCII
    /// - Role: 16字节 ASCII
    fn parse_user_response(&self, data: &[u8]) -> Result<Vec<crate::sync::models::LegacyUser>> {
        debug!("Parsing BSJ user response: {} bytes", data.len());
        let mut users = Vec::new();

        let data_start = 11;
        let data_end = data.len().saturating_sub(2);

        if data_end <= data_start || data.len() < 13 {
            warn!("BSJ user response too short: {} bytes", data.len());
            return Ok(users);
        }

        let payload = &data[data_start..data_end];
        if payload.len() < 2 {
            return Ok(users);
        }

        let user_count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
        let user_size = 128;

        for i in 0..user_count.min(100) {
            let offset = 2 + i * user_size;
            if offset + user_size > payload.len() {
                break;
            }
            let slice = &payload[offset..offset + user_size];

            let password_bytes = Self::read_str_field(slice, 32, 64);
            let user = LegacyUser {
                UserID: Self::read_str_field(slice, 0, 16),
                Username: Self::read_str_or_default(slice, 16, 32, format!("user{}", i + 1)),
                Password: password_bytes.clone(),
                PasswordHash: Some(password_bytes),
                RealName: Self::read_str_or_default(slice, 64, 80, format!("用户{}", i + 1)),
                Phone: Self::read_optional_field(slice, 80, 96),
                Email: Self::read_optional_field(slice, 96, 112),
                Role: Self::read_str_or_default(slice, 112, 128, "user".to_string()),
                Department: None,
                GroupID: Some(1),
                Status: Some(1),
            };

            if !user.UserID.is_empty() {
                users.push(user);
            }
        }

        info!(
            "Parsed {} users from BSJ response ({} total announced)",
            users.len(),
            user_count
        );
        Ok(users)
    }

    /// 解析GPS响应(基于BSJ协议响应格式)
    ///
    /// BSJ协议响应数据段格式:
    /// [GPS点数(2B BE)] + [GPS数据块...]
    ///
    /// 每个GPS点数据块格式(32字节):
    /// - DeviceID: 8字节 ASCII
    /// - Latitude: 4字节 BE i32 (度 * 1,000,000)
    /// - Longitude: 4字节 BE i32 (度 * 1,000,000)
    /// - Speed: 2字节 BE u16 (km/h * 10)
    /// - Direction: 1字节 (0-359)
    /// - Altitude: 2字节 BE i16 (米)
    /// - Timestamp: 4字节 BE u32 (Unix时间戳)
    /// - Status: 1字节
    /// - SatelliteCount: 1字节
    /// - IOStatus: 4字节 (可选)
    fn parse_gps_response(&self, data: &[u8]) -> Result<Vec<crate::sync::models::LegacyGpsData>> {
        debug!("Parsing BSJ GPS response: {} bytes", data.len());
        let mut gps_data_vec = Vec::new();

        let data_start = 11;
        let data_end = data.len().saturating_sub(2);

        if data_end <= data_start || data.len() < 13 {
            warn!("BSJ GPS response too short: {} bytes", data.len());
            return Ok(gps_data_vec);
        }

        let payload = &data[data_start..data_end];
        if payload.len() < 2 {
            return Ok(gps_data_vec);
        }

        let gps_count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
        let gps_size = 32;

        for i in 0..gps_count.min(1000) {
            let offset = 2 + i * gps_size;
            if offset + gps_size > payload.len() {
                break;
            }
            let slice = &payload[offset..offset + gps_size];

            let terminal_no = String::from_utf8_lossy(&slice[0..8])
                .trim_end_matches('\0')
                .trim()
                .to_string();

            let latitude_int = i32::from_be_bytes([slice[8], slice[9], slice[10], slice[11]]);
            let longitude_int = i32::from_be_bytes([slice[12], slice[13], slice[14], slice[15]]);
            let latitude = latitude_int as f64 / 1_000_000.0;
            let longitude = longitude_int as f64 / 1_000_000.0;

            let speed_int = u16::from_be_bytes([slice[16], slice[17]]);
            let speed = speed_int as f64 / 10.0;

            let direction = slice.get(18).copied().unwrap_or(0) as f64;

            let altitude_int = i16::from_be_bytes([slice[19], slice[20]]);
            let altitude = altitude_int as f64;

            let timestamp_int = u32::from_be_bytes([slice[21], slice[22], slice[23], slice[24]]);
            let gps_datetime = chrono::DateTime::from_timestamp(timestamp_int as i64, 0)
                .unwrap_or(chrono::Utc::now())
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();

            let status = slice.get(25).copied().unwrap_or(0) as i32;
            let satellite_count = slice.get(26).copied().unwrap_or(0) as i32;

            let io_status = if slice.len() > 30 {
                Some(format!(
                    "{:02X}{:02X}{:02X}{:02X}",
                    slice[27], slice[28], slice[29], slice[30]
                ))
            } else {
                None
            };

            gps_data_vec.push(LegacyGpsData {
                DeviceID: terminal_no,
                Latitude: latitude,
                Longitude: longitude,
                Speed: speed,
                Direction: direction,
                Altitude: altitude,
                GPSDateTime: gps_datetime,
                Status: status,
                SatelliteCount: satellite_count,
                IOStatus: io_status,
            });
        }

        info!(
            "Parsed {} GPS points from BSJ response ({} total announced)",
            gps_data_vec.len(),
            gps_count
        );
        Ok(gps_data_vec)
    }

    /// 读取字符串字段
    fn read_str_field(data: &[u8], start: usize, end: usize) -> String {
        if start < data.len() && end <= data.len() {
            String::from_utf8_lossy(&data[start..end])
                .trim_end_matches('\0')
                .trim()
                .to_string()
        } else if start < data.len() {
            String::from_utf8_lossy(&data[start..])
                .trim_end_matches('\0')
                .trim()
                .to_string()
        } else {
            String::new()
        }
    }

    /// 读取字符串字段(带默认值)
    fn read_str_or_default(data: &[u8], start: usize, end: usize, default: String) -> String {
        let s = Self::read_str_field(data, start, end);
        if s.is_empty() {
            default
        } else {
            s
        }
    }

    /// 读取可选字符串字段
    fn read_optional_field(data: &[u8], start: usize, end: usize) -> Option<String> {
        let s = Self::read_str_field(data, start, end);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}
