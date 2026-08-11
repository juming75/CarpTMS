// JT1078 命令枚举
//
// 从 protocols/jt1078.rs 拆出的子模块。

/// JT1078命令ID
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Jt1078Command {
    /// 终端通用应答
    TerminalAck = 0x0001,
    /// 终端心跳
    TerminalHeartbeat = 0x0002,
    /// 终端注册
    TerminalRegister = 0x0100,
    /// 终端注销
    TerminalUnregister = 0x0003,
    /// 平台通用应答
    PlatformAck = 0x8001,
    /// 平台心跳
    PlatformHeartbeat = 0x8002,
    /// 摄像头立即拍摄命令（JT808-2019 8.53）
    CameraCapture = 0x8801,
    /// 文件上传完成通知
    FileUploadComplete = 0x1205,
    /// 请求上传音视频数据
    RequestUploadAV = 0x9200,
    /// 实时音视频传输请求（JT1078-2016 §5.5.1）
    RealtimeAVRequest = 0x9101,
    /// 音视频实时传输控制（JT1078-2016 §5.5.2）
    RealtimeAVControl = 0x9102,
    /// 远程录像回放请求（JT1078-2016 §5.6）
    ReplayAVRequest = 0x9201,
    /// 远程录像回放控制（JT1078-2016 §5.6）
    ReplayAVControl = 0x9202,
    /// 查询资源列表（JT1078-2016 §5.6）
    QueryResourceList = 0x9205,
    /// 录像文件上传指令（JT1078-2016 §5.7）
    FileUploadRequest = 0x9206,
    /// 录像文件上传控制（JT1078-2016 §5.7）
    FileUploadControl = 0x9207,
    /// 报警附件上传指令（T/GDRTA 等地方标准）
    AlarmAttachmentUpload = 0x9208,
    /// 报警附件上传完成通知
    AlarmAttachmentUploadComplete = 0x1210,
    // ===== P2 新增：音视频补充命令 =====
    /// 音视频属性查询（终端能力）
    AVAttributeQuery = 0x9106,
    /// 音视频列表查询
    AVListQuery = 0x9107,
    /// 音视频控制
    AVControl = 0x9108,
}

impl TryFrom<u16> for Jt1078Command {
    type Error = String;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        match value {
            0x0001 => Ok(Jt1078Command::TerminalAck),
            0x0002 => Ok(Jt1078Command::TerminalHeartbeat),
            0x0100 => Ok(Jt1078Command::TerminalRegister),
            0x0003 => Ok(Jt1078Command::TerminalUnregister),
            0x8001 => Ok(Jt1078Command::PlatformAck),
            0x8002 => Ok(Jt1078Command::PlatformHeartbeat),
            0x9202 => Ok(Jt1078Command::ReplayAVControl),
            0x8801 => Ok(Jt1078Command::CameraCapture),
            0x1205 => Ok(Jt1078Command::FileUploadComplete),
            0x9200 => Ok(Jt1078Command::RequestUploadAV),
            0x9101 => Ok(Jt1078Command::RealtimeAVRequest),
            0x9102 => Ok(Jt1078Command::RealtimeAVControl),
            0x9201 => Ok(Jt1078Command::ReplayAVRequest),
            0x9205 => Ok(Jt1078Command::QueryResourceList),
            0x9206 => Ok(Jt1078Command::FileUploadRequest),
            0x9207 => Ok(Jt1078Command::FileUploadControl),
            0x9208 => Ok(Jt1078Command::AlarmAttachmentUpload),
            0x1210 => Ok(Jt1078Command::AlarmAttachmentUploadComplete),
            0x9106 => Ok(Jt1078Command::AVAttributeQuery),
            0x9107 => Ok(Jt1078Command::AVListQuery),
            0x9108 => Ok(Jt1078Command::AVControl),
            _ => Err(format!("Unknown JT1078 command: 0x{:04x}", value)),
        }
    }
}

impl Jt1078Command {
    /// 转换为u16
    pub fn as_u16(self) -> u16 {
        self as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_jt1078_command_conversion() {
        assert_eq!(
            Jt1078Command::try_from(0x0001),
            Ok(Jt1078Command::TerminalAck)
        );
        assert_eq!(
            Jt1078Command::try_from(0x0100),
            Ok(Jt1078Command::TerminalRegister)
        );
        assert_eq!(Jt1078Command::TerminalRegister.as_u16(), 0x0100);
    }
}
