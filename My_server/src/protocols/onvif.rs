//! ONVIF 设备发现、信息查询与 PTZ 控制协议 (完整实现)
//! 支持 WS-Discovery 设备搜索 + GetDeviceInformation + PTZ 命令

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::info;

/// ONVIF 发现的设备
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnvifDevice {
    pub address: String, // XAddr (http://ip:port/onvif/device_service)
    pub uuid: String,
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    pub firmware_version: String,
    pub serial_number: String,
    pub types: String, // NetworkVideoTransmitter 等
    pub scopes: Vec<String>,
}

/// ONVIF PTZ 控制配置
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtzConfig {
    pub profile_token: String,
    pub pan_speed: f32,
    pub tilt_speed: f32,
    pub zoom_speed: f32,
}

impl Default for PtzConfig {
    fn default() -> Self {
        Self {
            profile_token: "profile1".into(),
            pan_speed: 0.5,
            tilt_speed: 0.5,
            zoom_speed: 0.5,
        }
    }
}

/// ONVIF 协议处理器
pub struct OnvifProtocol {
    pub username: Option<String>,
    pub password: Option<String>,
    /// 已发现的设备列表
    pub discovered: HashMap<String, OnvifDevice>,
}

impl OnvifProtocol {
    pub fn new() -> Self {
        Self {
            username: None,
            password: None,
            discovered: HashMap::new(),
        }
    }

    pub fn with_auth(username: String, password: String) -> Self {
        Self {
            username: Some(username),
            password: Some(password),
            discovered: HashMap::new(),
        }
    }

    // ========== WS-Discovery ==========

    /// 构建 WS-Discovery Probe 广播消息
    pub fn build_discovery_probe(&self) -> Vec<u8> {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope"
xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing"
xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"
xmlns:dn="http://www.onvif.org/ver10/network/wsdl">
<s:Header>
<a:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</a:Action>
<a:MessageID>uuid:{}</a:MessageID>
<a:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</a:To>
</s:Header>
<s:Body>
<d:Probe>
<d:Types>dn:NetworkVideoTransmitter</d:Types>
</d:Probe>
</s:Body>
</s:Envelope>"#,
            uuid::Uuid::new_v4()
        )
        .into_bytes()
    }

    /// 解析 ProbeMatches 响应，提取设备信息
    pub fn parse_probe_matches(&mut self, xml: &str) -> Vec<OnvifDevice> {
        let mut devices = Vec::new();
        // 提取每个 ProbeMatch
        for match_part in xml
            .split("</d:ProbeMatch>")
            .filter(|s| s.contains("<d:ProbeMatch"))
        {
            let mut dev = OnvifDevice {
                address: extract_xml(match_part, "XAddrs"),
                uuid: extract_xml(match_part, "Address").replace("uuid:", ""),
                name: extract_xml(
                    match_part
                        .replace("dn:NetworkVideoTransmitter", "NetworkVideoTransmitter")
                        .as_str(),
                    "NetworkVideoTransmitter",
                ),
                manufacturer: String::new(),
                model: String::new(),
                firmware_version: String::new(),
                serial_number: String::new(),
                types: extract_xml(match_part, "Types"),
                scopes: extract_xml_list(match_part, "Scopes"),
            };

            if dev.address.is_empty() {
                continue;
            }
            if dev.name.is_empty() {
                dev.name = format!("ONVIF-{}", &dev.uuid[..8.min(dev.uuid.len())]);
            }
            self.discovered.insert(dev.uuid.clone(), dev.clone());
            devices.push(dev);
        }
        info!("ONVIF discovery: found {} devices", devices.len());
        devices
    }

    // ========== Device Management ==========

    /// 构建 GetDeviceInformation 请求
    pub fn build_get_device_info(&self) -> String {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">
<s:Body>
<GetDeviceInformation xmlns="http://www.onvif.org/ver10/device/wsdl"/>
</s:Body>
</s:Envelope>"#
            .to_string()
    }

    /// 解析 GetDeviceInformation 响应
    pub fn parse_device_info(&self, xml: &str) -> (String, String, String, String) {
        (
            extract_xml(xml, "Manufacturer"),
            extract_xml(xml, "Model"),
            extract_xml(xml, "FirmwareVersion"),
            extract_xml(xml, "SerialNumber"),
        )
    }

    /// 构建 GetProfiles 请求
    pub fn build_get_profiles(&self) -> String {
        r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">
<s:Body>
<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>
</s:Body>
</s:Envelope>"#
            .to_string()
    }

    /// 解析 GetProfiles 响应
    pub fn parse_profiles(&self, xml: &str) -> Vec<String> {
        xml.split("</tt:Profiles>")
            .filter(|s| s.contains("<tt:Profiles"))
            .filter_map(|s| {
                let token = extract_xml(s, "token");
                if token.is_empty() {
                    None
                } else {
                    Some(token)
                }
            })
            .collect()
    }

    // ========== PTZ Control ==========

    /// 构建 PTZ 连续移动命令
    pub fn build_ptz_move(&self, cfg: &PtzConfig) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl">
<s:Body>
<tptz:ContinuousMove>
<tptz:ProfileToken>{token}</tptz:ProfileToken>
<tptz:Velocity>
<tptz:PanTilt x="{pan}" y="{tilt}"/>
<tptz:Zoom x="{zoom}"/>
</tptz:Velocity>
<tptz:Timeout>PT5S</tptz:Timeout>
</tptz:ContinuousMove>
</s:Body>
</s:Envelope>"#,
            token = cfg.profile_token,
            pan = cfg.pan_speed,
            tilt = cfg.tilt_speed,
            zoom = cfg.zoom_speed,
        )
    }

    /// 构建 PTZ 停止命令
    pub fn build_ptz_stop(&self, profile_token: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl">
<s:Body>
<tptz:Stop><tptz:ProfileToken>{}</tptz:ProfileToken><tptz:PanTilt>true</tptz:PanTilt><tptz:Zoom>true</tptz:Zoom></tptz:Stop>
</s:Body>
</s:Envelope>"#,
            profile_token
        )
    }

    /// 构建 PTZ 绝对移动命令
    pub fn build_ptz_absolute(
        &self,
        profile_token: &str,
        pan: f32,
        tilt: f32,
        zoom: f32,
    ) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:tptz="http://www.onvif.org/ver20/ptz/wsdl">
<s:Body>
<tptz:AbsoluteMove>
<tptz:ProfileToken>{}</tptz:ProfileToken>
<tptz:Position><tptz:PanTilt x="{}" y="{}"/><tptz:Zoom x="{}"/></tptz:Position>
</tptz:AbsoluteMove>
</s:Body>
</s:Envelope>"#,
            profile_token, pan, tilt, zoom
        )
    }

    /// 构建 GetStreamUri 请求（获取 RTSP 流地址）
    pub fn build_get_stream_uri(&self, profile_token: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:trt="http://www.onvif.org/ver10/media/wsdl">
<s:Body>
<trt:GetStreamUri>
<trt:StreamSetup>
<tt:Stream xmlns:tt="http://www.onvif.org/ver10/schema">RTP-Unicast</tt:Stream>
<tt:Transport xmlns:tt="http://www.onvif.org/ver10/schema"><tt:Protocol>RTSP</tt:Protocol></tt:Transport>
</trt:StreamSetup>
<trt:ProfileToken>{}</trt:ProfileToken>
</trt:GetStreamUri>
</s:Body>
</s:Envelope>"#,
            profile_token
        )
    }

    /// 解析 GetStreamUri 响应
    pub fn parse_stream_uri(&self, xml: &str) -> Option<String> {
        let uri = extract_xml(xml, "Uri");
        if uri.is_empty() {
            None
        } else {
            Some(uri)
        }
    }

    /// 执行设备发现（UDP 多播）
    pub async fn discover(&mut self) -> Result<Vec<OnvifDevice>, String> {
        use tokio::net::UdpSocket;
        let multicast_addr = "239.255.255.250:3702";
        let socket = UdpSocket::bind("0.0.0.0:0")
            .await
            .map_err(|e| format!("bind: {}", e))?;
        socket
            .join_multicast_v4(
                "239.255.255.250"
                    .parse()
                    .map_err(|e| format!("parse: {}", e))?,
                "0.0.0.0".parse().map_err(|e| format!("parse: {}", e))?,
            )
            .map_err(|e| format!("join multicast: {}", e))?;
        let probe = self.build_discovery_probe();
        socket
            .send_to(&probe, multicast_addr)
            .await
            .map_err(|e| format!("send: {}", e))?;
        info!("ONVIF Probe sent to {}", multicast_addr);

        let mut devices = Vec::new();
        let mut buf = vec![0u8; 65536];
        loop {
            match tokio::time::timeout(
                std::time::Duration::from_secs(5),
                socket.recv_from(&mut buf),
            )
            .await
            {
                Ok(Ok((len, _addr))) => {
                    let xml = String::from_utf8_lossy(&buf[..len]);
                    if xml.contains("ProbeMatches") {
                        devices = self.parse_probe_matches(&xml);
                        break;
                    }
                },
                _ => break,
            }
        }
        Ok(devices)
    }

    /// 设备注册到设备管理表
    pub async fn register_device(
        &self,
        device: &OnvifDevice,
    ) -> Result<(String, String, String, String, String), String> {
        use reqwest::Client;
        let client = Client::new();
        let body = self.build_get_device_info();
        let url = device.address.clone();
        let resp = client
            .post(&url)
            .header("Content-Type", "application/soap+xml")
            .body(body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let xml = resp.text().await.map_err(|e| e.to_string())?;
        let (mf, model, fw, sn) = self.parse_device_info(&xml);
        info!(
            "ONVIF device {}: {} {} fw={} sn={}",
            device.uuid, mf, model, fw, sn
        );
        Ok((mf, model, fw, sn, device.address.clone()))
    }
}

impl Default for OnvifProtocol {
    fn default() -> Self {
        Self::new()
    }
}

fn extract_xml(xml: &str, tag: &str) -> String {
    let end = format!("</{}>", tag);
    let pattern = format!("<{}>", tag);
    xml.find(&pattern)
        .and_then(|start| {
            let content_start = start + pattern.len();
            xml[content_start..].find(&end).map(|end_pos| {
                xml[content_start..content_start + end_pos]
                    .trim()
                    .to_string()
            })
        })
        .unwrap_or_default()
}

fn extract_xml_list(xml: &str, _tag: &str) -> Vec<String> {
    xml.split("</d:Scope>")
        .filter(|s| s.contains("<d:Scope"))
        .filter_map(|s| {
            let start = s.find(">").map(|i| i + 1)?;
            Some(s[start..].trim().to_string())
        })
        .collect()
}
