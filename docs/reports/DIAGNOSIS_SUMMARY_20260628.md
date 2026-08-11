# CarpTMS 协议诊断修复总结 — 2026-06-28

## 一、修复概览

今天共诊断出 **18 个问题**，覆盖 3 个层次、11 个文件。

| 层次 | 问题数 | 涉及文件 |
|------|--------|----------|
| JT808 协议 | 3 | parser.rs, models.rs, converter.rs |
| JT1078 协议 | 2 | jt1078.rs, jt1078_stream.rs |
| 数据流断裂 | 4 | udp_server.rs, tcp_server_fixed.rs, video_manager.rs |
| 前端显示 | 3 | VideoCenter.vue, VehicleManage.vue, orders.rs, video.rs |
| IP/Phone映射+端口 | 6 | tcp_server_fixed.rs, VideoCenter.vue, video.rs, jt1078_command.rs, jt1078_device.rs, config.rs |

---

## 二、JT808-2019 协议修复（3 个问题）

### 问题 1：报警标志位映射错误 🟡
**文件**: `My_server/src/jt808/parser.rs` — `parse_alarms()`

**根因**: bit 位映射与 JT/T 808-2019 标准不一致
```
修复前 bit0=超速 (错)    修复后 bit0=紧急SOS
修复前 bit1=疲劳 (错)    修复后 bit1=超速
                             bit2=疲劳驾驶
                             bit5=GNSS天线故障
```

**影响**: 所有报警类型的判断全部错位，服务器对车辆紧急报警（如SOS）会完全无法识别。

**修复**: 重写 11 个标准位映射，AlarmType 枚举扩展为 12 个标准变体（Emergency/Overspeed/FatigueDriving/DangerWarning/GnssModuleFault/GnssAntennaFault/GnssAntennaShort/PowerUnderVoltage/PowerOff/LcdFault/IllegalDisplacement）。

---

### 问题 2：消息 ID 编码错误 🟡
**文件**: `My_server/src/jt808/parser.rs` — `parse_body_data()`

**根因**: 消息 ID 用的是错误的常量值
```
终端注册: 0x0800 → 0x0100 (标准)
终端注销: 0x0900 → 0x0003 (标准)
新增: 0x0102(鉴权), 0x0001(应答), 0x0002(心跳) 的 Raw 处理
```

**影响**: 终端注册/注销消息永远不会被正确解析，所有设备上线的第一步就失败了。

---

### 问题 3：AlarmType 枚举不同步 🟡
**文件**: `My_server/src/infrastructure/message_router/converter.rs`

**根因**: 问题 1 修改了 AlarmType 枚举后，converter.rs 中的 match 分支未同步更新，导致编译失败。

**修复**: 补全所有新增变体的 match 分支。

---

## 三、JT1078 视频协议修复（2 个问题）

### 问题 4：VideoDataType 映射偏移 1 位 🔴（最严重）
**文件**: `My_server/src/jt1078/jt1078.rs` — `VideoDataType`

**根因**: JT1078-2016 标准中视频帧类型的编码值映射错误
```
JT1078 标准    →  修复前（错误） →  修复后（正确）
0x00=I帧       →  未识别          →  I帧 ✅
0x01=P帧       →  I帧 ❌          →  P帧 ✅
0x02=B帧       →  P帧 ❌          →  B帧 ✅
0x03=音频      →  B帧 ❌          →  音频 ✅
0x04=透传      →  未识别          →  透传 ✅
```

**严重性评估**: 
- 所有帧类型全部映射错误，GOP 组装逻辑彻底失效
- I/P/B 帧顺序错乱导致视频解码器无法正确还原画面
- 掩码从 `&0x1F` 改为 `&0x0F`（标准只用了低 4 位）

**影响**: 视频预览完全花屏或黑屏，这是最致命的 BUG。

---

### 问题 5：Transparent 类型分支缺失 🟡
**文件**: `My_server/src/jt1078/jt1078_stream.rs` — `add_frame()`

**根因**: 问题 4 新增 Transparent 透传变体后，`add_frame()` 的 match 未覆盖该分支，编译失败。

**修复**: Transparent 数据直接返回不做 GOP 缓存。

---

## 四、数据流断裂修复（4 个问题）

### 问题 6：UDP 服务器不识别 JT1078 帧 🔴
**文件**: `My_server/src/gateway/udp_server.rs`

**根因**: UDP 服务器只处理 JT808 帧（0x7E起始），完全不识别 JT1078 视频帧（魔数 `0x30316364`）。

**修复**: 添加 `is_jt1078_frame()` 检测函数，将 JT1078 帧路由到 `VideoStreamManager::handle_jt1078_frame()`。

**影响**: 终端通过 UDP 推送的所有视频帧被静默丢弃，永远无法到达视频流处理模块。

---

### 问题 7：TCP 服务器丢弃首帧 🔴
**文件**: `My_server/src/gateway/tcp_server_fixed.rs` — `read_device_info()`

**根因**: `read_device_info()` 期望文本格式 `"device_id:protocol"`，对二进制 JT808 帧（以 0x7E 开头）完全无法解析，首帧被丢弃。

**修复**: 检测 0x7E 起始字节，解析 JT808 帧头提取 phone 号码，返回 `initial_data` 注入读取循环。

**影响**: 每个 TCP 连接的第一个 JT808 数据包（通常是注册/鉴权消息）被丢弃，设备需要超时重传才能建立连接。

---

### 问题 8：视频流 Receiver 被丢弃 🔴
**文件**: `My_server/src/video/video_manager.rs` — `subscribe_stream_simple()`

**根因**: 
```rust
let (tx, _rx) = channel(64);  // _rx 被丢弃！
```
接收端被 `_` 绑定后立即 drop，尽管 `tx` 可以发送数据，但没有任何人能接收到。

**修复**: 返回 `Receiver` 供 WebSocket 使用：
```rust
let (tx, rx) = channel(64);
// ... 存储 tx
return rx;  // 返回接收端给调用方
```

**影响**: 前端 WebSocket 订阅视频流后永远收不到任何帧数据，视频预览完全空白。

---

### 问题 9：TCP 帧合并 Bug 🟡
**文件**: `My_server/src/gateway/tcp_server_fixed.rs` — `parse_packet()`

**根因**: 解析逻辑取首尾 0x7E 作为帧边界，当 TCP 缓冲区中存在多帧时，会把多帧合并成一个超大包，导致校验失败。

**修复**: 改为逐帧提取 — 找到起始 0x7E 后查找下一个 0x7E，中间部分为一帧。

**影响**: 高频率数据上报时（如 1Hz 位置上报），多帧合并导致所有帧校验失败，数据全部丢失。

---

## 五、前端修复（3 个问题）

### 问题 10：终端编号自动补零 🟡
**文件**: `My_client/src/views/VehicleManage.vue` — `handleTerminalNoBlur()`

**根因**: Frontend 自行对终端编号做补零/去前导零处理（JT808-2019补0到20位），与后端的 `normalize_terminal_no()` 逻辑冲突。

**修复**: 移除前端的补零逻辑，仅保留 trim 空格，补零归一由协议层统一处理。

---

### 问题 11：轨迹回放数据缺省 🟡
**文件**: `My_server/src/routes/orders.rs` — `get_vehicle_tracks()`

**根因**: 只查 `logistics_tracks`（订单轨迹表），当订单无关联轨迹时返回空数组，前端显示"无轨迹数据"。

**修复**: 添加双表回退逻辑 — 当 `logistics_tracks` 无数据时，回退查询 `vehicle_locations`（GPS原始位置表）。

---

### 问题 12：车辆状态/信号显示异常 🟡
**文件**: `My_server/src/routes/video.rs` — `list_streams()`

**根因**: 视频流列表返回的设备 JSON 缺少 `vehicle_status`、`signal`、`comm_time`、`speed` 字段。

**修复**: 从 `vehicle_locations` 表 JOIN 查询补充这些字段。

---

## 六、IP→Phone 映射断链 + 端口错误（6 个问题）

### 核心问题：TCP 注册 ≠ UDP 识别 🔴🔴🔴
```
修复前:
终端TCP连接 → device_id=138xxx (IP=x.x.x.x)     终端UDP推帧 → src_ip=x.x.x.x
    ↓ ❌ register_ip() 未调用                          ↓ get_phone_by_ip()=None
    ↓                                                    ↓ fallback "udp_x.x.x.x"
前端订阅 "138xxx_ch1"  ≠  后端接收 "udp_x.x.x.x_ch1"   ← 永远不匹配!

修复后:
终端TCP连接 → register_ip("x.x.x.x", "138xxx") ✅    终端UDP推帧 → src_ip=x.x.x.x
    ↓                                                    ↓ get_phone_by_ip()="138xxx" ✅
前端订阅 "138xxx_ch1"  =  后端接收 "138xxx_ch1"       ← 帧正确送达!
```

### 问题 13：TCP 注册时未调用 register_ip() 🔴
**文件**: `My_server/src/gateway/tcp_server_fixed.rs:232`

TCP 连接建立后未建立 IP→Phone 映射，导致 UDP 侧无法通过 IP 反查终端编号。

### 问题 14：UDP 侧 get_phone_by_ip() 返回 None 🔴
UDP 帧到达时通过源 IP 查询终端编号失败，fallback 到 `"udp_x.x.x.x"`，与前端订阅的 `"138xxx_ch1"` 永远匹配不上。

### 问题 15：前端订阅键 ≠ 后端路由键 🔴
前端按 `"{phone}_ch1"` 订阅，后端按 `"udp_{ip}_ch1"` 路由，键名不匹配导致视频帧无法送达。

### 问题 16-18：JT1078 端口 9788→8988 🟡
**涉及文件**: `video.rs`, `jt1078_command.rs`(3处), `jt1078_device.rs`, `config.rs`

全部默认端口从不存在的 9788 修正为 8988。

---

## 七、经验总结

### 7.1 协议开发的核心教训

1. **协议字段必须对照标准文档逐位验证**
   - JT808 报警位、JT1078 帧类型 — 不是"看起来差不多就行"
   - 一个 bit 的偏差 = 整个功能不可用

2. **消息 ID 是协议路由的"身份证"**
   - 0x0800 vs 0x0100 看起来只是差一位，但协议解析层会完全跳过
   - 建议：所有协议常量集中定义在一个文件中，并标注来源标准章节

3. **多协议共存系统必须有"协议识别层"**
   - TCP/UDP 端口上可能混跑 JT808+JT1078
   - 必须在接收层加入协议类型检测（0x7E=JT808, 0x30316364=JT1078）
   - 没有识别层的后果：数据静默丢弃，无任何日志

### 7.2 数据流架构的核心教训

4. **"两端分离"的连接模型需要 IP→ID 映射表**
   - TCP 连接（信令）+ UDP 推流（数据）是 IoT 常见模式
   - 必须在 TCP 侧注册 IP→DeviceID 映射，UDP 侧查询
   - 缺失时症状：一切看起来正常（无报错），但数据就是不到

5. **Receiver 端不能丢弃**
   - `let (tx, _rx)` 中 `_rx` 立即 drop，数据通道彻底断裂
   - 可以 linter 规则：禁止 `let (_, rx)` 或 `let (tx, _)` 的 channel 绑定

6. **TCP 粘包/拆包在二进制协议中必须处理**
   - 仅靠首尾标记 0x7E 不足以保证帧完整
   - 需要逐帧解析 + 校验机制

### 7.3 调试效率总结

7. **VideoDataType 偏移 1 位是本次修复中最隐蔽的 bug**
   - 视频流能收到、GOP 能缓存、但不播 — "能跑但不工作"
   - 这种"静默错误"比直接崩溃难排查 10 倍

8. **前端/后端各自"帮忙"做数据归一化是常见冲突源**
   - 前端补零、后端去零 → 两边的规则不一致 → 数据对不上
   - 原则：归一化逻辑只在一处实现，其他层仅透传

### 7.4 问题分类统计

```
🔴 致命（数据完全不可用）: 8 个
   - VideoDataType偏移、UDP不识JT1078、TCP丢首帧、Receiver丢弃
   - IP/Phone断链(3个)、帧合并bug

🟡 重要（功能部分损坏）: 10 个
   - 报警位映射、消息ID、端口错误、frontend + 双表回退等
```

---

## 八、修改文件清单

| 文件 | 修改内容 | 严重度 |
|------|----------|--------|
| `src/jt808/parser.rs` | 报警位映射 + 消息ID修正 | 🟡 |
| `src/jt808/models.rs` | AlarmType 枚举扩展 | 🟡 |
| `src/jt1078/jt1078.rs` | VideoDataType 帧类型修正 | 🔴 |
| `src/jt1078/jt1078_stream.rs` | add_frame Transparent 分支 | 🟡 |
| `src/gateway/udp_server.rs` | JT1078 帧识别路由 | 🔴 |
| `src/gateway/tcp_server_fixed.rs` | 首帧保留 + IP注册 + 帧合并 | 🔴 |
| `src/video/video_manager.rs` | Receiver 不丢弃 | 🔴 |
| `src/infrastructure/message_router/converter.rs` | AlarmType 同步 | 🟡 |
| `src/routes/orders.rs` | 双表回退查轨迹 | 🟡 |
| `src/routes/video.rs` | 状态字段 + 端口修正 | 🟡 |
| `src/routes/jt1078_command.rs` | 端口 9788→8988 | 🟡 |
| `src/api/jt1078_device.rs` | 设备端口 8988 | 🟡 |
| `src/video/config.rs` | 监听端口 8988 | 🟡 |
| `My_client/src/views/VideoCenter.vue` | 轨迹解包 + 响应处理 | 🟡 |
| `My_client/src/views/VehicleManage.vue` | 移除补零逻辑 | 🟡 |

---

*诊断日期: 2026-06-28 | 修复人员: AI Agent | 编译状态: 115服务器编译中*
