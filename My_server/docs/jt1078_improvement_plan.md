# JT1078视频服务器改进计划

## 一、安全加固

### 1.1 调试端点鉴权加固
**现状**: 调试端点 (`/ws/test`, `/ws/simple`) 仅在 `debug_assertions` 模式下编译，但生产需彻底移除或鉴权。

**改进措施**:
- [ ] 移除或禁用所有测试/调试端点
- [ ] 对 `/api/video/metrics` 等管理端点添加管理员鉴权
- [ ] 实现 IP 白名单限制管理接口访问
- [ ] 添加请求速率限制

**涉及文件**:
- `src/routes/mod.rs` (line 148-177): 测试路由配置
- `src/routes/video.rs`: metrics端点
- `src/middleware/auth.rs`: 鉴权中间件扩展

### 1.2 协议解析安全加固
**现状**: 输入验证不足，可能遭受恶意帧攻击。

**改进措施**:
- [ ] 输入帧大小限制 (防止内存耗尽攻击)
- [ ] 帧头校验完整性检查
- [ ] 转义序列越界保护
- [ ] 恶意帧日志审计追踪

**涉及文件**:
- `src/video/tcp_codec.rs`: 帧解码器
- `src/protocols/jt1078.rs`: 协议解析
- `src/protocols/jt808/version.rs`: 转义处理

---

## 二、代码质量

### 2.1 消除代码重复
**现状**: 存在多处重复逻辑。

**识别的重复代码**:
- [ ] `jt1078.rs` 与 `jt1078_stream.rs` 帧解析逻辑重复
- [ ] 多处 `hex_preview` 格式化代码重复
- [ ] TCP连接管理逻辑重复 (`jt808.rs` vs `jt1078.rs`)
- [ ] 日志格式化重复

**改进措施**:
- [ ] 提取公共帧解析工具函数到 `src/protocols/frame_utils.rs`
- [ ] 统一TCP连接处理抽象到 `src/net/tcp_handler.rs`
- [ ] 创建 `src/utils/format.rs` 统一格式化工具

---

## 三、协议缺口补充

### 3.1 云台控制命令 (0x9301-0x9306)
**状态**: 未实现

**协议定义**:
- `0x9301`: 云台上下左右移动
- `0x9302`: 云台聚焦调整
- `0x9303`: 云台光圈调整
- `0x9304`: 云台变倍调整
- `0x9305`: 云台预置位设置
- `0x9306`: 云台预置位调用

**实现计划**:
```
1. 定义数据结构: src/protocols/jt808/messages/ptz_control.rs
2. 实现编解码: encode_ptz_control(), decode_ptz_control()
3. 下发逻辑: src/routes/jt1078_command.rs 添加 ptz_control() 端点
4. 前端API: POST /api/video/ptz/{terminal_no}
```

### 3.2 帧加密传输 (AES-128-CBC)
**状态**: 已有 `encrypted` 标志位检测，未实现解密

**当前检测位置**: `src/protocols/jt1078.rs:644`
```rust
encrypted: (prop >> 15) & 0x01 == 1,
```

**实现计划**:
```
1. 配置: src/video/config.rs 添加 encryption_key 配置
2. 解密模块: src/video/crypto/aes_decoder.rs
3. 集成: tcp_codec.rs 检测加密标志后调用解密
4. 密钥管理: 数据库存储设备级密钥
```

### 3.3 标准分包帧序号化重组
**状态**: 已有分包检测，未实现重组

**当前检测位置**: `src/protocols/jt1078.rs:636-639`
```rust
// 分包帧的首包/尾包标志：
// | 分包总数 | 分包序号 | 时间戳(高2字节) | 时间戳(低2字节) | 分包数据 |
```

**实现计划**:
```
1. 分包缓存: src/video/fragment/fragment_buffer.rs
2. 重组逻辑: FragmentBuffer::add_fragment() -> Option<Vec<u8>>
3. 超时清理: 每分钟清理超时分包组
4. 内存限制: 最大并发重组数限制
```

### 3.4 补充命令 (0x9106/9107/9108)
**状态**: 已定义枚举，未实现下发逻辑

**协议定义**:
- `0x9106`: 音视频属性查询 - 查询终端支持的编码格式、分辨率等
- `0x9107`: 音视频列表查询 - 查询终端存储的录像文件列表
- `0x9108`: 音视频控制 - 远程控制终端录像启停

**实现计划**:
```
1. 消息结构: src/protocols/jt1078/messages/
   - av_attribute_query.rs (0x9106)
   - av_list_query.rs (0x9107)
   - av_control.rs (0x9108)
2. API端点: src/routes/jt1078_command.rs
   - GET /api/video/{terminal_no}/attributes
   - GET /api/video/{terminal_no}/recordings
   - POST /api/video/{terminal_no}/control
```

### 3.5 帧数据压缩 (gzip)
**状态**: 未实现

**实现计划**:
```
1. 压缩检测: 帧属性位或扩展字段识别
2. 解压模块: src/video/compression/gzip_decoder.rs
3. 集成: tcp_codec.rs 解密后解压
```

### 3.6 文件上传控制 (0x9200/9207)
**状态**: 已定义枚举，未完整实现

**协议定义**:
- `0x9200`: 请求上传音视频数据 - 发起上传请求
- `0x9207`: 录像文件上传控制 - 控制上传暂停/恢复/取消

**实现计划**:
```
1. 完善消息结构: src/protocols/jt1078/messages/
   - request_upload.rs (0x9200)
   - upload_control.rs (0x9207)
2. 上传状态管理: src/video/upload/upload_manager.rs
3. API端点:
   - POST /api/video/upload/request
   - POST /api/video/upload/{upload_id}/control
```

---

## 四、测试验证

### 4.1 端到端集成测试
**测试场景**:
- [ ] 终端注册 → 视频流建立 → 实时播放
- [ ] 云台控制命令下发 → 终端响应验证
- [ ] 分包帧传输 → 正确重组
- [ ] 加密帧 → 正确解密 → 正常播放

**测试文件**: `tests/integration/jt1078_e2e_test.rs`

### 4.2 性能压测
**指标**:
- 单流转发延迟: < 100ms
- 并发流数: > 1000
- 内存占用: < 50MB/流
- CPU占用: < 5%/流

**测试工具**: `tests/performance/video_load_test.rs`

---

## 五、实施优先级

| 优先级 | 模块 | 预计工作量 |
|--------|------|------------|
| P0-阻塞 | 安全加固 - 调试端点移除 | 0.5天 |
| P0-阻塞 | 安全加固 - 协议解析防护 | 1天 |
| P1-重要 | 云台控制 (0x9301-0x9306) | 1天 |
| P1-重要 | 分包帧重组 | 1天 |
| P1-重要 | 文件上传控制完善 | 1天 |
| P2-一般 | 帧加密解密 (AES) | 2天 |
| P2-一般 | 补充命令 (0x9106/9107/9108) | 1天 |
| P2-一般 | 帧数据压缩 | 1天 |
| P3-优化 | 代码重复消除 | 2天 |
| P3-优化 | 端到端集成测试 | 2天 |
| P3-优化 | 性能压测调优 | 2天 |

---

## 六、下一步行动

1. **立即**: 移除调试端点，添加metrics端点鉴权
2. **本周**: 实现云台控制命令
3. **下周**: 分包重组 + 加密帧支持