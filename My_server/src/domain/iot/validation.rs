//! 输入校验 — 所有外部输入白名单校验
//!
//! 安全性加固：对手机号、SIM 卡号、指令参数等进行严格校验，
//! 防止注入攻击和非法数据进入系统。

use crate::domain::iot::traits::{DomainError, DomainResult};

/// 终端编号/SIM 校验 (6-20 位纯数字)
///
/// 下限 6 位与 JT808 TCP 路径 auto_register 门槛对齐（兼容物联网卡号/短 SIM/测试终端）。
/// 此前下限 10 位会把短终端编号的**所有帧**静默丢弃（含 0x0002 心跳与 0x0200 位置），
/// 导致 DCM 永不注册、GPS 永不落库，车辆持续显示离线。
pub fn validate_phone(phone: &str) -> DomainResult<&str> {
    if phone.is_empty() {
        return Err(DomainError::Validation("phone is empty".into()));
    }
    if phone.len() < 6 || phone.len() > 20 {
        return Err(DomainError::Validation(format!(
            "phone length {} out of range [6,20]",
            phone.len()
        )));
    }
    if !phone.chars().all(|c| c.is_ascii_digit()) {
        return Err(DomainError::Validation(format!(
            "phone contains non-digit chars: {}",
            phone
        )));
    }
    Ok(phone)
}

/// SIM 卡号校验 (同手机号规则)
pub fn validate_sim(sim: &str) -> DomainResult<&str> {
    validate_phone(sim) // 复用相同规则
}

/// 鉴权码校验 (最大长度 128，仅可打印 ASCII)
pub fn validate_auth_code(code: &str) -> DomainResult<&str> {
    if code.is_empty() {
        return Err(DomainError::Validation("auth code is empty".into()));
    }
    if code.len() > 128 {
        return Err(DomainError::Validation(format!(
            "auth code too long: {} > 128",
            code.len()
        )));
    }
    if !code.chars().all(|c| c.is_ascii() && !c.is_control()) {
        return Err(DomainError::Validation(
            "auth code contains non-printable chars".into(),
        ));
    }
    Ok(code)
}

/// 通道号校验 (1-31)
pub fn validate_channel(channel: u8) -> DomainResult<u8> {
    if channel >= 1 && channel <= 31 {
        Ok(channel)
    } else {
        Err(DomainError::Validation(format!(
            "channel {} out of range [1,31]",
            channel
        )))
    }
}

/// 指令 ID 校验 (JT808 标准指令集 0x0001-0x00FF，扩展 0x0100-0xFFFF)
pub fn validate_cmd_id(cmd_id: u16) -> DomainResult<u16> {
    if cmd_id == 0 {
        return Err(DomainError::Validation("cmd_id cannot be 0".into()));
    }
    Ok(cmd_id)
}

/// 坐标有效性校验 (中国境内范围)
pub fn validate_coordinates(lat: f64, lng: f64) -> DomainResult<()> {
    if lat >= 18.0 && lat <= 54.0 && lng >= 73.0 && lng <= 136.0 {
        Ok(())
    } else {
        Err(DomainError::Validation(format!(
            "coordinates out of China range: lat={}, lng={}",
            lat, lng
        )))
    }
}

/// 速度校验 (0-300 km/h)
pub fn validate_speed(speed: f64) -> DomainResult<f64> {
    if speed >= 0.0 && speed <= 300.0 {
        Ok(speed)
    } else {
        Err(DomainError::Validation(format!(
            "speed {} out of range [0,300]",
            speed
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── 手机号 ──
    #[test]
    fn test_validate_phone() {
        assert!(validate_phone("13800138000").is_ok());
        assert!(validate_phone("08613800138000").is_ok());
        assert!(validate_phone("").is_err());
        assert!(validate_phone("123").is_err());
        assert!(validate_phone("123456789012345678901").is_err());
        assert!(validate_phone("1380013800a").is_err());
    }

    #[test]
    fn test_validate_phone_boundary() {
        // 最小长度 6（与 auto_register 门槛对齐，兼容短 SIM/物联网卡）
        assert!(validate_phone("123456").is_ok()); // 6位
        assert!(validate_phone("12345").is_err()); // 5位
        assert!(validate_phone("123456789").is_ok()); // 9位短终端编号合法
                                                       // 最大长度 20
        assert!(validate_phone("12345678901234567890").is_ok());
        assert!(validate_phone("123456789012345678901").is_err()); // 21位
    }

    // ── SIM 卡号 ──
    #[test]
    fn test_validate_sim() {
        assert!(validate_sim("13800138000").is_ok());
        assert!(validate_sim("").is_err());
        assert!(validate_sim("abc").is_err());
    }

    // ── 坐标 ──
    #[test]
    fn test_validate_coordinates() {
        assert!(validate_coordinates(39.9, 116.4).is_ok()); // 北京
        assert!(validate_coordinates(0.0, 0.0).is_err());
        assert!(validate_coordinates(55.0, 116.0).is_err()); // 超出中国范围
    }

    #[test]
    fn test_validate_coordinates_boundary() {
        // 中国范围边界: lat [18, 54], lng [73, 136]
        assert!(validate_coordinates(18.0, 73.0).is_ok()); // 西南角
        assert!(validate_coordinates(54.0, 136.0).is_ok()); // 东北角
        assert!(validate_coordinates(17.9, 100.0).is_err()); // 纬度偏低
        assert!(validate_coordinates(54.1, 100.0).is_err()); // 纬度偏高
        assert!(validate_coordinates(30.0, 72.9).is_err()); // 经度偏低
        assert!(validate_coordinates(30.0, 136.1).is_err()); // 经度偏高
    }

    // ── 速度 ──
    #[test]
    fn test_validate_speed() {
        assert!(validate_speed(0.0).is_ok()); // 下限
        assert!(validate_speed(120.5).is_ok()); // 正常高速
        assert!(validate_speed(300.0).is_ok()); // 上限
        assert!(validate_speed(-1.0).is_err()); // 负值
        assert!(validate_speed(300.1).is_err()); // 超限
        assert!(validate_speed(999.0).is_err()); // 极端值
    }

    #[test]
    fn test_validate_speed_returns_value() {
        assert_eq!(validate_speed(88.5).unwrap(), 88.5);
    }

    // ── 通道号 ──
    #[test]
    fn test_validate_channel() {
        assert!(validate_channel(1).is_ok()); // 下限
        assert!(validate_channel(15).is_ok()); // 中间值
        assert!(validate_channel(31).is_ok()); // 上限
        assert!(validate_channel(0).is_err()); // 低于下限
        assert!(validate_channel(32).is_err()); // 超过上限
        assert!(validate_channel(255).is_err()); // 极端值
    }

    #[test]
    fn test_validate_channel_returns_value() {
        assert_eq!(validate_channel(7).unwrap(), 7);
    }

    // ── 鉴权码 ──
    #[test]
    fn test_validate_auth_code() {
        assert!(validate_auth_code("abc123").is_ok()); // 正常
        assert!(validate_auth_code("A".repeat(128).as_str()).is_ok()); // 最大长度
        assert!(validate_auth_code("").is_err()); // 空值
        assert!(validate_auth_code("A".repeat(129).as_str()).is_err()); // 超长
    }

    #[test]
    fn test_validate_auth_code_non_printable() {
        // 包含控制字符
        assert!(validate_auth_code("abc\x00def").is_err());
        assert!(validate_auth_code("abc\n def").is_err());
    }

    #[test]
    fn test_validate_auth_code_returns_value() {
        assert_eq!(validate_auth_code("hello").unwrap(), "hello");
    }

    // ── 指令 ID ──
    #[test]
    fn test_validate_cmd_id() {
        assert!(validate_cmd_id(0x0001).is_ok()); // 标准指令
        assert!(validate_cmd_id(0x00FF).is_ok()); // 标准指令上限
        assert!(validate_cmd_id(0x0100).is_ok()); // 扩展指令
        assert!(validate_cmd_id(0xFFFF).is_ok()); // 最大值
        assert!(validate_cmd_id(0).is_err()); // 0 无效
    }

    #[test]
    fn test_validate_cmd_id_returns_value() {
        assert_eq!(validate_cmd_id(0x8001).unwrap(), 0x8001);
    }
}
