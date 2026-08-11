# Debug Session: JT808 0x9206 Video Stream Request

## Session Info
- **Session ID**: jt808-9206-video
- **Created**: 2026-07-02
- **Status**: OPEN
- **Symptoms**: 终端已在线并发送 0x0704（媒体文件）和 0x0200（位置）数据，但点击视频按钮后无法获取视频流。

## Hypotheses

### H1: 0x9206 命令未成功发送到终端
- **Description**: 可能由于设备连接管理器(DCM)中找不到对应的设备连接，导致命令发送失败。
- **Verification Point**: 检查 `dcm.send_to()` 返回结果，确认命令是否成功发送。
- **Log Point**: `video.rs:703-706` 发送结果日志

### H2: 0x9206 帧编码格式不正确
- **Description**: 帧编码使用了错误的协议版本或终端号码格式，导致终端无法正确解析。
- **Verification Point**: 检查 `encode_jt808_frame()` 的参数，确认版本和号码格式。
- **Log Point**: `video.rs:692-695` 帧编码参数日志

### H3: 终端应答未被正确处理或丢失
- **Description**: 终端可能回复了 0x9206 的应答（结果代码），但服务器端未正确解析或处理。
- **Verification Point**: 检查 TCP 接收处理逻辑，确认是否收到终端应答。
- **Log Point**: `finalize.rs` 中 0x0001/0x8001 应答处理逻辑

### H4: 服务器IP/端口配置错误
- **Description**: 终端收到 0x9206 后，尝试连接错误的服务器IP或端口发送UDP视频数据。
- **Verification Point**: 检查 `SERVER_HOST` 和 `JT1078_PORT` 环境变量值。
- **Log Point**: `video.rs:680-683` 服务器IP/端口日志

## Instrumentation Plan

1. 在 `video.rs:play_stream` 函数中添加详细日志：
   - 发送前：打印完整帧数据（hex格式）
   - 发送后：打印发送结果
   
2. 在 `finalize.rs` 的消息处理中添加 0x0001/0x8001 应答的详细解析：
   - 打印应答消息的完整内容，特别是结果代码

3. 在 `encode_jt808_frame` 函数中添加帧编码后的hex输出

## Debug Server Config
- Server URL: http://localhost:3030
- Log file: trae-debug-log-jt808-9206-video.ndjson
