# 视频花屏根因分析与修复报告

## 一、花屏根因（确定性定位）

通过端口 8988 RAW-DUMP 原始帧 3001 帧 + WS 处理后帧逐字节分析，确认花屏根因为：

**每个 H.264 NAL 前存在双重 start code（`00 00 00 01 00 00 00 01`）**。

证据（WS 首帧 `FIRST`）：
```
修复前: 00 00 00 01 00 00 00 01 67 64 00 16 ac b4 05 01 ...  (SPS 前双重 SC)
        00 00 00 01 00 00 00 01 68 ee 06 e2 c0 ...            (PPS 前双重 SC)
        00 00 00 01 00 00 00 01 65 b8 00 15 9c ...            (IDR 前双重 SC)
start codes: 0(DUP), 25(DUP), 38(DUP)   ← 3 个双重 SC
```

**根因链**：
1. JT1078 终端/`gop_cache.prepend_params_to_idr` 在参数集拼接时，给每个 NAL 前打上双重 start code
2. 前端 `splitNalUnits` 把 `[SC][SC][NAL]` 解析成 `空NAL(type=0) + NAL`
3. 产生大量垃圾 type=0 空 NAL 和碎片 → **H.264 解码器花屏**

## 二、端口 vs 后端数据格式对比（前期分析结论）

| 物理通道 data[5] | 端口原始 | 后端归类 | 一致性 |
|---|---|---|---|
| ch226 (0xE2) | H264 Annex-B (SPS+PPS+IDR) | 视频 | ✅ |
| ch134 (0x86) | G711A 音频 | 音频(被丢弃) | ⚠️ 识别正确但无音频输出 |
| ch98 (0x62) | 高熵加密/私有 | 误判视频 | ❌ 无法归类 |

关键字段：厂商帧 `data[4]=0x81` 恒定不可靠；`data[15]` 才是真实类型（高4位=0/1视频、3音频）。

## 三、修复方案（已实施）

### 修复1：WS 推送最终出口兜底合并双重 start code
**文件**：`My_server/src/video/ws_handler.rs`
- 新增 `merge_double_start_codes()`：合并 Annex-B 流中连续 start code，过滤空 NAL
- 在 `VideoWsHandler::handle`（WsBinaryMessage 最终出口）对**以 start code 开头的视频帧**（非 0xAA 音频）统一清洗

```rust
impl actix::Handler<WsBinaryMessage> for VideoWsHandler {
    fn handle(&mut self, msg, ctx) {
        let data = &msg.0;
        if data.len() >= 4 && data[0] != 0xAA
            && ((data[0]==0 && data[1]==0) && (data[2]==1 || (data[2]==0 && data[3]==1)))
        {
            ctx.binary(Bytes::from(merge_double_start_codes(data)));
        } else {
            ctx.binary(msg.0);
        }
    }
}
```

### 修复2：sanitize_h264_payload 内联合并
**文件**：`My_server/src/video/ws_handler.rs` `sanitize_h264_payload`
- 在已有 start code 的分支，解析 NALU 前先 `merge_double_start_codes`，确保所有经 sanitize 的视频帧干净

## 四、验证结果

| 指标 | 修复前 | 修复后 |
|---|---|---|
| 首帧 hex | `000000010000000167` | `0000000167` |
| 含双重SC帧 | 12/139 | **0/139** |
| 首帧 NAL 识别 | `nal 0`(空) | `nal 7`(SPS) |
| 推流帧率 | — | 153帧/5s ≈30fps |

## 五、经验总结（从 xiaoyu 提取 + 验证）

1. **服务端重组**：FU-A/分片必须在服务端重组，前端状态机丢 start/end 会永久挂起
2. **垃圾帧门限**：IDR/P 帧最小字节过滤，但阈值需按终端调低（本终端 IDR ≥1146B，800 不误杀）
3. **codec 永不降级**：H264 一旦锁定不降级，防 H.264/H.265 误判
4. **参数集前缀**：IDR 前强制拼 SPS/PPS
5. **双重 start code 清洗**（本次新发现）：GOP 缓存/prepend 路径会在 NAL 前打双重 SC，必须在 WS 最终出口统一合并

## 六、未修复事项（部署层面）
- ch134 G711A 音频被丢弃（前端无声音）
- ch98 高熵加密数据误判视频混入（建议预处理丢弃）
