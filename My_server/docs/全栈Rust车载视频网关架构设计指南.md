# 全栈 Rust 车载视频网关架构与压测实战指南 (v2.0)

## 1. 系统全局架构设计

本系统采用全栈 Rust 构建，严格遵循"网络 I/O 异步化，媒体处理并行化，内存零拷贝"的原则。架构分为四大核心层：

1. **接入层 (Ingestion Layer)**：基于 Tokio 的 TCP/UDP 异步网关。TCP 使用 `tokio_util::codec` 解决粘包；UDP 使用 `recv_from` 处理数据报。输出标准化的 `AVPacket`。
2. **媒体核心层 (Media Core)**：全局的 `MediaHub`，维护各路流的 GOP 缓存（GopCache），负责音视频时间戳对齐，并提供基于 `tokio::sync::broadcast` 的发布/订阅机制。
3. **WebRTC 分发层 (Distribution Layer)**：从 `MediaHub` 订阅 `AVPacket`，通过独立的 Tokio Task 进行 RTP 打包（FU-A 分片）与 SRTP 加密，最终通过 UDP 发送给浏览器。
4. **信令控制层 (Signaling Layer)**：基于 `actix-web` 和独立的 JT808 TCP 网关，负责 `0x9101`（请求视频）、`0x9105`（关键帧请求）等指令的下发。

## 2. 接入层设计：TCP 与 UDP 双栈异步网关

### 2.1 TCP 接入层：基于 `tokio_util::codec`

**核心逻辑**：实现 `Decoder` Trait。在 `decode` 方法中，首先检查缓冲区是否包含完整的 32 字节 JT1078 RTP 扩展头。若包含，解析 `body_len` 字段计算总长度。若缓冲区数据不足，返回 `Ok(None)`；若充足，使用 `buf.split_to(total_frame_len)` 零拷贝切分。

**避坑指南**：必须在解析 `body_len` 后增加**最大长度校验**（如限制为 2MB）。车载终端固件异常或恶意攻击可能导致 `body_len` 被篡改为极大值，若不校验会导致 `BytesMut` 疯狂扩容，瞬间耗尽服务器内存。

### 2.2 UDP 接入层：基于 `tokio::net::UdpSocket`

**核心逻辑**：UDP 是数据报协议，无需处理粘包。在 `loop` 中调用 `socket.recv_from(&mut buf).await` 异步等待数据。收到数据后，直接提取 32 字节扩展头中的 SIM 卡号、通道号、序列号（Seq）、Start/End 标志位，将 Payload 送入重组状态机。

**避坑指南（乱序与丢包防御）**：车载 4G/5G 网络极易丢包。在重组状态机中，当收到 `Start=1` 的首包时，**必须无条件清空**该 Key 对应的旧缓冲区。如果上一帧的中间包丢失，不清空缓冲区会导致后续帧的数据被错误拼接，造成持续花屏。

## 3. 媒体核心层设计：MediaHub 与零拷贝路由

`MediaHub` 是整个视频网关的心脏，负责将接入层与分发层解耦。

**数据结构**：使用 `Arc<tokio::sync::RwLock<HashMap<StreamId, MediaStream>>>` 管理全局流状态。每个 `MediaStream` 内部维护一个 `GopCache`（环形缓冲区）和一个 `tokio::sync::broadcast::Sender<AVPacket>`。

**零拷贝设计**：从 TCP/UDP 接入层解析出的视频裸流，统一使用 `bytes::Bytes` 包装。当 `MediaHub` 收到 `AVPacket` 并调用 `tx.send(packet)` 时，所有的 WebRTC 客户端共享同一块内存，**全程禁止 **`**clone()**`** 或内存拷贝**。

**时间戳与参数集对齐**：JT1078 终端上报的时间戳是 90kHz 的绝对时间戳。在 `MediaHub` 层必须将其转换为相对时间戳（从 0 递增），否则下游播放器会严重卡顿。同时，必须拦截并缓存 SPS/PPS（H.265 还有 VPS），确保每个 IDR 帧前都强制拼接参数集，防止播放器黑屏。

## 4. WebRTC 适配层设计：RTP 打包与 SRTP 加密

由于 WebRTC 的 RTP 分片（FU-A）和 SRTP 加密是 CPU 密集型操作，**绝对不能**在 Tokio 的 UDP 接收/发送线程中直接执行。必须使用 `tokio::task::spawn_blocking` 将计算卸载到独立的阻塞线程池中执行。

### 4.1 Codec 抽象与 RTP 打包器实现

车载摄像头的 I 帧动辄几十 KB，而 WebRTC 的 MTU 通常限制在 1200 字节左右。为了优雅地支持 H.264 和 H.265，必须引入策略模式抽象。

```rust
use bytes::{BufMut, Bytes, BytesMut};

/// 1. 定义 RTP 打包器 Trait (抽象层)
pub trait RtpPacketizer: Send + Sync {
    /// 将完整的 NALU 封装为 RTP 分片列表
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut>;
}

/// 2. H.264 FU-A 分片实现
pub struct H264Packetizer;

impl RtpPacketizer for H264Packetizer {
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut> {
        const MTU: usize = 1200;
        const HEADER_SIZE: usize = 14; // 12(RTP) + 1(FU-A Ind) + 1(FU-A Header)
        let max_payload = MTU - HEADER_SIZE;
        
        let mut packets = Vec::new();
        let mut current_seq = seq;
        let nalu_type = nalu[0] & 0x1F;
        let f_nri = nalu[0] & 0xE0;

        let mut offset = 1; // H.264 跳过第 1 个字节
        while offset < nalu.len() {
            let end = (offset + max_payload).min(nalu.len());
            let is_first = offset == 1;
            let is_last = end == nalu.len();

            let mut packet = BytesMut::with_capacity(MTU);
            // RTP Header
            packet.put_u8(0x80); packet.put_u8(0x1C); packet.put_u16(current_seq);
            packet.put_u32(timestamp); packet.put_u32(ssrc);
            // FU-A Indicator
            packet.put_u8(f_nri | 28);
            // FU-A Header
            let mut fua_header = nalu_type;
            if is_first { fua_header |= 0x80; }
            if is_last { fua_header |= 0x40; }
            packet.put_u8(fua_header);
            // Payload
            packet.put_slice(&nalu[offset..end]);

            packets.push(packet);
            current_seq = current_seq.wrapping_add(1);
            offset = end;
        }
        packets
    }
}

/// 3. H.265 (HEVC) FU 分片实现
pub struct H265Packetizer;

impl RtpPacketizer for H265Packetizer {
    fn packetize(&self, nalu: &Bytes, seq: u16, timestamp: u32, ssrc: u32) -> Vec<BytesMut> {
        const MTU: usize = 1200;
        const HEADER_SIZE: usize = 15; // 12(RTP) + 2(HEVC NALU Header) + 1(FU Header)
        let max_payload = MTU - HEADER_SIZE;

        let mut packets = Vec::new();
        let mut current_seq = seq;
        
        // H.265 NALU Header 是 2 字节
        let byte0 = nalu[0];
        let byte1 = nalu[1];
        // 提取 6-bit Type
        let nalu_type = (byte0 >> 1) & 0x3F; 

        let mut offset = 2; // H.265 跳过前 2 个字节
        while offset < nalu.len() {
            let end = (offset + max_payload).min(nalu.len());
            let is_first = offset == 2;
            let is_last = end == nalu.len();

            let mut packet = BytesMut::with_capacity(MTU);
            
            // 1. RTP Header (12 bytes)
            packet.put_u8(0x80); packet.put_u8(0x60); // HEVC Payload Type 通常为 96 (0x60)
            packet.put_u16(current_seq);
            packet.put_u32(timestamp); 
            packet.put_u32(ssrc);

            // 2. HEVC FU PayloadHdr (2 bytes)
            // 结构: F(1) + Type(6) + LayerId(6) + TID(3)
            // FU 模式下，Type 固定为 49 (0b110001)
            let fu_payload_hdr_0 = (byte0 & 0x81) | 0x7E; // F(1bit) + Type=49(6bits) + LayerId前1bit
            let fu_payload_hdr_1 = byte1; // LayerId后5bits + TID(3bits)
            packet.put_u8(fu_payload_hdr_0);
            packet.put_u8(fu_payload_hdr_1);

            // 3. HEVC FU Header (1 byte)
            // 结构: S(1) + E(1) + FuType(6)
            let mut fu_header = nalu_type;
            if is_first { fu_header |= 0x80; } // Set Start bit
            if is_last { fu_header |= 0x40; }  // Set End bit
            packet.put_u8(fu_header);

            // 4. Payload
            packet.put_slice(&nalu[offset..end]);

            packets.push(packet);
            current_seq = current_seq.wrapping_add(1);
            offset = end;
        }
        packets
    }
}
```

### 4.2 SRTP 加密器集成

WebRTC 强制要求媒体流必须加密。推荐使用 Rust 生态中的 `libsrtp` 或 `webrtc-srtp` crate。

**避坑指南**：在 WebRTC 握手（SDP 交换）阶段，需要协商出加密套件（如 AES-128-CM）和密钥（Key & Salt）。**千万不要自己手写 AES 加密**，极易出现内存泄漏或性能瓶颈。

**异步集成**：在 `spawn_blocking` 线程中，先调用 `packetizer.packetize()` 生成明文 RTP 包列表，然后循环调用 `srtp_session.encrypt(&mut packet)`，最后将密文通过 `mpsc` 通道交还给主 UDP 发送循环。

## 5. WebRTC 握手对接：SDP 协商与 ICE 交换

### 5.1 核心数据结构

```rust
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "type")]
pub enum WebRtcSignal {
    #[serde(rename = "offer")]
    Offer { sdp: String },
    #[serde(rename = "answer")]
    Answer { sdp: String },
    #[serde(rename = "candidate")]
    Candidate { candidate: String, sdp_mid: String, sdp_m_line_index: u16 },
}
```

### 5.2 信令处理逻辑

```rust
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;

pub async fn handle_webrtc_signaling(
    pc: &RTCPeerConnection, 
    msg: WebRtcSignal
) -> Result<Option<WebRtcSignal>, Box<dyn std::error::Error>> {
    
    match msg {
        // 1. 处理浏览器发来的 Offer
        WebRtcSignal::Offer { sdp } => {
            let offer = webrtc::peer_connection::sdp::session_description::RTCSessionDescription::offer(sdp)?;
            pc.set_remote_description(offer).await?;
            
            // 创建 Answer 并设置为本地描述
            let answer = pc.create_answer(None).await?;
            pc.set_local_description(answer.clone()).await?;
            
            // 将 Answer 返回给浏览器
            return Ok(Some(WebRtcSignal::Answer { sdp: answer.sdp }));
        }
        
        // 2. 处理浏览器发来的 ICE 候选者
        WebRtcSignal::Candidate { candidate, sdp_mid, sdp_m_line_index } => {
            let ice_candidate = RTCIceCandidateInit {
                candidate,
                sdp_mid: Some(sdp_mid),
                sdp_m_line_index: Some(sdp_m_line_index),
                username_fragment: None,
            };
            pc.add_ice_candidate(ice_candidate).await?;
        }
        _ => {}
    }
    Ok(None)
}
```

### 5.3 监听本地 ICE 候选者并下发

```rust
// 在 PeerConnection 初始化时注册回调
let (signal_tx, mut signal_rx) = tokio::sync::mpsc::channel(32);

pc.on_ice_candidate(Box::new(move |candidate| {
    let tx = signal_tx.clone();
    Box::pin(async move {
        if let Some(c) = candidate {
            let msg = WebRtcSignal::Candidate {
                candidate: c.to_string(),
                sdp_mid: c.sdp_mid().unwrap_or_default(),
                sdp_m_line_index: c.sdp_m_line_index().unwrap_or(0),
            };
            let _ = tx.send(msg).await;
        }
    })
}));

// 在 WebSocket 发送循环中消费并下发
tokio::spawn(async move {
    while let Some(msg) = signal_rx.recv().await {
        let json = serde_json::to_string(&msg).unwrap();
        ws_sink.send(Message::Text(json)).await.unwrap();
    }
});
```

## 6. 弱网对抗：GCC 拥塞控制与音视频同步

### 6.1 GCC 拥塞控制

**核心原理**：通过双指标融合（延时梯度 + 丢包率）动态控制发送速率，采用 AIMD 策略。

**TWCC 反馈闭环**：解析浏览器发来的 RTCP TWCC 包，计算目标可用带宽。

**自适应丢帧**：当目标带宽低于视频码率时，优先丢弃 P/B 帧，保留 I 帧。极弱网下联动 JT808 下发 `0x9105` 指令强制终端降码率。

**计算隔离**：GCC 卡尔曼滤波计算放在 `spawn_blocking` 线程池中执行。

### 6.2 音视频同步 (A/V Sync)

**Audio Master**：以音频流时间戳作为主时钟，视频流作为从时钟。

**动态追赶**：视频落后时跳过 P 帧或跳到下一个 I 帧；视频超前时重复渲染上一帧（Freeze Frame）。

**单调时钟**：接入 JT1078 数据时，确保使用 `std::time::Instant`，避免 NTP 同步导致的墙上时间回跳。

## 7. 基础设施：STUN/TURN 服务器部署

### 7.1 麒麟（Linux）环境

```bash
sudo apt-get install libssl-dev libevent-dev libpq-dev -y
sudo apt install coturn -y
# 复制证书
cp /usr/share/doc/coturn/examples/etc/turn_server_cert.pem /etc/turn_server_cert.pem
cp /usr/share/doc/coturn/examples/etc/turn_server_pkey.pem /etc/turn_server_pkey.pem
```

配置 `/etc/turnserver.conf`：

```ini
listening-port=3478
tls-listening-port=5349
external-ip=外网IP地址
realm=外网IP地址
lt-cred-mech
user=用户名:密码
cert=/etc/turn_server_cert.pem
pkey=/etc/turn_server_pkey.pem
```

启用服务：编辑 `/etc/default/coturn` 设置 `TURNSERVER_ENABLED=1`，然后 `service coturn restart`。

### 7.2 Windows 环境

使用 vcpkg 安装依赖，CMake 生成 Visual Studio 工程编译原生 MSVC 版本：

```cmd
.\vcpkg\vcpkg integrate install
mkdir build && cd build
cmake.exe -G "Visual Studio 17 2022" -A x64 -DVCPKG_TARGET_TRIPLET=x64-windows -DCMAKE_TOOLCHAIN_FILE="d:\coturn\vcpkg\scripts\buildsystems\vcpkg.cmake" ..
```

配置 `turnserver.conf` 核心项：

```ini
listening-ip=公网IP
relay-ip=公网IP
external-ip=公网IP
fingerprint
lt-cred-mech
user=test:test
```

### 7.3 Rust 端对接

```rust
let config = RTCConfiguration {
    ice_servers: vec![RTCIceServer {
        urls: vec![
            "stun:您的公网IP:3478".to_owned(),
            "turn:您的公网IP:3478".to_owned(),
        ],
        username: "webrtc".to_owned(),
        credential: "webrtc".to_owned(),
        ..Default::default()
    }],
    ..Default::default()
};
let pc = RTCPeerConnection::new(config).await?;
```

## 8. 压测指标体系与工具链

### 8.1 核心压测指标

- **视频质量**：端到端延迟 < 500ms，首屏渲染 < 1s，丢包率 < 0.1%。
- **网关性能**：单机最大并发路数，P95/P99 媒体包处理耗时，CPU/内存水位，UDP 缓冲区溢出率。
- **弱网专项**：NAT 穿透成功率，PLI 关键帧恢复时间。

### 8.2 压测工具链

- **OHA**：基于 Rust 和 Tokio 的高性能 HTTP 压测工具，用于压测 `actix-web` 业务接口（如 `0x9101` 请求）。
- **WebRTC 自动化**：Puppeteer/Selenium 启动 Headless Chrome 模拟海量拉流客户端。
- **JT1078 模拟器**：向网关灌入 TCP/UDP 数据，测试粘包处理和重组状态机极限。
- **Clumsy / tc**：注入网络损伤，模拟车载 4G/5G 弱网环境。

## 9. Rust 侧压测脚本框架实战

以下提供一个基于 `tokio` 和 `oha` 核心逻辑的 Rust 压测脚本框架，整合了业务接口压测与弱网模拟：

### 9.1 引入依赖

```toml
[dependencies]
tokio = { version = "1", features = ["full"] }
reqwest = { version = "0.11", features = ["json"] }
serde_json = "1.0"
rand = "0.8"
```

### 9.2 压测脚本框架

```rust
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::time;

#[tokio::main]
async fn main() {
    // 1. 模拟弱网环境 (需系统安装 tc 或 clumsy)
    // 注意：实际执行需 sudo 权限，这里仅作逻辑演示
    // Command::new("tc").args(&["qdisc", "add", "dev", "eth0", "root", "netem", "delay", "100ms", "loss", "5%"]).status().unwrap();

    println!(" 开始车载视频网关压测...");
    let (tx, mut rx) = mpsc::channel(1000);
    let concurrent_tasks = 50; // 模拟 50 个并发拉流请求
    let total_requests = 500;

    let start_time = Instant::now();

    // 2. 并发发起业务请求 (模拟 0x9101 视频请求)
    for i in 0..total_requests {
        let tx_clone = tx.clone();
        tokio::spawn(async move {
            let req_start = Instant::now();
            // 模拟调用 actix-web 的拉流信令接口
            let client = reqwest::Client::new();
            let res = client.post("http://127.0.0.1:8080/api/v1/webrtc/offer")
                .json(&serde_json::json!({"stream_id": format!("vehicle_{}", i)}))
                .send()
                .await;
            
            let latency = req_start.elapsed();
            let status = match res {
                Ok(r) => r.status().as_u16(),
                Err(_) => 0,
            };
            
            tx_clone.send((status, latency)).await.unwrap();
        });
        
        // 控制 QPS，防止瞬间打满
        time::sleep(Duration::from_millis(20)).await;
    }

    drop(tx);

    // 3. 统计结果
    let mut success_count = 0;
    let mut fail_count = 0;
    let mut total_latency = Duration::ZERO;
    let mut max
```
