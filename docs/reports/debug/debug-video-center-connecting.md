# Debug Session: video-center-connecting
- **Status**: OPEN
- **Issue**: 监管中心视频中心显示“连接中”，JT1078 视频流未上来
- **Debug Server**: http://127.0.0.1:7777/event
- **Log File**: .dbg/trae-debug-log-video-center-connecting.ndjson

## Reproduction Steps
1. 登录平台，进入 监管中心 -> 视频中心
2. 选择车辆 沪A12345 或 粤B00000 的通道 CH1
3. 播放器显示“连接中...”，无视频流

## Hypotheses & Verification
| ID | Hypothesis | Likelihood | Effort | Evidence |
|----|------------|------------|--------|----------|
| A | 0x9101 指令未下发或设备未 ACK | High | Low | Pending |
| B | 设备收到 0x9101 但未推送 JT1078 视频帧 | High | Low | Pending |
| C | 服务器收到 JT1078 帧但统一网关未正确分发 | Med | Med | Pending |
| D | FLV/HLS 转码管线启动失败或未输出分片 | Med | Med | Pending |
| E | 前端播放器无法连接视频流地址或格式不匹配 | Low | Med | Pending |
| F | 首页与视频中心在线状态阈值不一致 | High | Low | Confirmed |
| G | JT808 BCD 时间被当作 UTC 导致时间漂移 | High | Low | Confirmed |

## Log Evidence
[To be collected after deployment]

## Additional Issues Identified & Fixed
1. **在线状态不一致** (`routes/video.rs` `list_streams`):
   - 首页使用 `last_gps_time` 30分钟阈值判断在线。
   - 视频中心原使用 10分钟阈值 + `DeviceConnectionManager::is_connected` 判断在线。
   - 已统一为严格 30分钟 GPS 阈值，与首页一致。

2. **GPS 时间显示为未来** (`protocols/jt808/version.rs` `parse_bcd_time`):
   - 原实现将 JT808 终端本地 BCD 时间直接当作 UTC。
   - 已改为按东八区解析后再转 UTC 存储。

3. **前端 GPS 时间不显示/时区错误** (`MapWindow.vue`, `schemas/mod.rs`, `routes/vehicles.rs`):
   - `mapVehiclesData` 未传递 `gps_time`。
   - 后端 `gps_timestamp` 返回 `NaiveDateTime`，前端 `new Date` 会按本地时区解析导致显示偏差。
   - 已补充 `gps_time` 字段并将后端 `gps_timestamp` 改为 `DateTime<Utc>` 以返回带时区字符串。

## Verification Conclusion
[Pending]
