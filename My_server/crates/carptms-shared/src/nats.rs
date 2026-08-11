//! NATS Subject 常量与路由键
//!
//! 定义所有服务间通信的 NATS subject 命名规范。

/// NATS Subject 常量
pub struct NatsSubjects;

impl NatsSubjects {
    // ================================================================
    // 设备域 (Device Gateway 发布)
    // ================================================================

    /// 设备上线事件
    pub const DEVICE_CONNECTED: &'static str = "carptms.device.connected";
    /// 设备离线事件
    pub const DEVICE_DISCONNECTED: &'static str = "carptms.device.disconnected";
    /// 设备认证成功
    pub const DEVICE_AUTHENTICATED: &'static str = "carptms.device.authenticated";
    /// 设备心跳
    pub const DEVICE_HEARTBEAT: &'static str = "carptms.device.heartbeat";
    /// GPS 位置上报
    pub const DEVICE_LOCATION: &'static str = "carptms.device.location";
    /// 设备报警
    pub const DEVICE_ALARM: &'static str = "carptms.device.alarm";
    /// 原始传感器数据
    pub const DEVICE_RAW_DATA: &'static str = "carptms.device.raw_data";

    // ================================================================
    // 指令域 (Data Service 发布, Device Gateway 消费)
    // ================================================================

    /// 下发指令 (通配符: carptms.command.send.*)
    pub const COMMAND_SEND: &'static str = "carptms.command.send";
    /// 指令执行结果
    pub const COMMAND_RESULT: &'static str = "carptms.command.result";

    // ================================================================
    // 视频域 (Video Service 发布/消费)
    // ================================================================

    /// 开始拉流请求
    pub const VIDEO_START: &'static str = "carptms.video.start";
    /// 停止推流请求
    pub const VIDEO_STOP: &'static str = "carptms.video.stop";
    /// 视频流已建立
    pub const VIDEO_STREAM_STARTED: &'static str = "carptms.video.stream.started";
    /// 视频流已停止
    pub const VIDEO_STREAM_STOPPED: &'static str = "carptms.video.stream.stopped";
    /// 录制完成
    pub const VIDEO_RECORDING_COMPLETE: &'static str = "carptms.video.recording.complete";

    // ================================================================
    // 业务域 (Data Service 发布)
    // ================================================================

    /// 调度单创建
    pub const DISPATCH_CREATED: &'static str = "carptms.dispatch.created";
    /// 调度单更新
    pub const DISPATCH_UPDATED: &'static str = "carptms.dispatch.updated";
    /// 告警确认
    pub const ALARM_ACKNOWLEDGED: &'static str = "carptms.alarm.acknowledged";

    // ================================================================
    // 通配符订阅
    // ================================================================

    /// 所有设备事件 (通配符)
    pub const ALL_DEVICE_EVENTS: &'static str = "carptms.device.>";
    /// 所有视频事件 (通配符)
    pub const ALL_VIDEO_EVENTS: &'static str = "carptms.video.>";
    /// 所有事件 (通配符)
    pub const ALL_EVENTS: &'static str = "carptms.>";

    /// 按设备 ID 路由的指令 subject
    pub fn command_for_device(phone: &str) -> String {
        format!("carptms.command.send.{}", phone)
    }

    /// 按设备 ID 路由的位置 subject (用于高频数据分流)
    pub fn location_for_device(phone: &str) -> String {
        format!("carptms.device.location.{}", phone)
    }
}

/// 服务标识
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceId {
    DeviceGateway,
    DataService,
    VideoService,
}

impl ServiceId {
    /// NATS queue group name
    pub fn queue_group(&self) -> &'static str {
        match self {
            Self::DeviceGateway => "device-gateway",
            Self::DataService => "data-service",
            Self::VideoService => "video-service",
        }
    }

    /// 服务标识字符串
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DeviceGateway => "device-gateway",
            Self::DataService => "data-service",
            Self::VideoService => "video-service",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_subject_routing() {
        let subject = NatsSubjects::command_for_device("浙GA1234");
        assert_eq!(subject, "carptms.command.send.浙GA1234");

        let location = NatsSubjects::location_for_device("浙GA1234");
        assert_eq!(location, "carptms.device.location.浙GA1234");
    }

    #[test]
    fn test_service_id() {
        assert_eq!(ServiceId::DeviceGateway.queue_group(), "device-gateway");
        assert_eq!(ServiceId::DataService.as_str(), "data-service");
    }
}
