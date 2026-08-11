//! Phase 7.3 — IoT CQRS 核心链路集成测试
//!
//! 覆盖 IoT 领域事件体系：
//! - IotEventBus 发布/订阅
//! - 15 种领域事件类型覆盖
//! - 背压保护 (broadcast lagged)
//! - GpsLocation 值对象校验
//! - FrameSource 属性
//! - 多消费者广播

use carptms::domain::iot::events::*;
use carptms::domain::iot::models::GpsLocation;
use carptms::protocols::jt808::version::Jt808Version;
use chrono::Utc;
use std::net::SocketAddr;

// ============================================================
// § 辅助工具
// ============================================================

fn test_heartbeat(phone: &str) -> IotDomainEvent {
    IotDomainEvent::TerminalHeartbeat {
        phone: phone.to_string(),
        timestamp: Utc::now(),
    }
}

fn test_location(_phone: &str) -> GpsLocation {
    GpsLocation {
        latitude: 39.9,
        longitude: 116.4,
        speed: 60.0,
        direction: 90.0,
        altitude: 50.0,
        alarm_flag: 0,
        status: 1,
        timestamp: Utc::now(),
    }
}

fn test_addr() -> SocketAddr {
    "127.0.0.1:8988".parse().unwrap()
}

// ============================================================
// § 1. EventBus 基本发布/订阅
// ============================================================

#[test]
fn publish_subscribe_single() {
    let bus = IotEventBus::new(64);
    let mut rx = bus.subscribe();
    bus.publish(test_heartbeat("13800138000"));
    let event = rx.try_recv().unwrap();
    assert_eq!(event.phone(), "13800138000");
    assert_eq!(event.event_type(), "iot.terminal.heartbeat");
}

#[test]
fn multiple_subscribers_receive_same_event() {
    let bus = IotEventBus::new(64);
    let mut rx1 = bus.subscribe();
    let mut rx2 = bus.subscribe();
    let mut rx3 = bus.subscribe();

    bus.publish(test_heartbeat("phone_abc"));

    assert_eq!(rx1.try_recv().unwrap().phone(), "phone_abc");
    assert_eq!(rx2.try_recv().unwrap().phone(), "phone_abc");
    assert_eq!(rx3.try_recv().unwrap().phone(), "phone_abc");
    assert_eq!(bus.receiver_count(), 3);
}

#[test]
fn metrics_track_published_count() {
    let bus = IotEventBus::new(64);
    let _rx = bus.subscribe();
    for i in 0..100 {
        bus.publish(test_heartbeat(&format!("phone_{}", i)));
    }
    let (published, dropped) = bus.metrics();
    assert_eq!(published, 100);
    assert_eq!(dropped, 0);
}

#[test]
fn no_subscribers_counts_as_dropped() {
    let bus = IotEventBus::new(64);
    // 无订阅者
    bus.publish(test_heartbeat("lonely_phone"));
    let (published, dropped) = bus.metrics();
    assert_eq!(published, 0);
    assert_eq!(dropped, 1);
}

// ============================================================
// § 2. 15 种事件类型全覆盖
// ============================================================

#[test]
fn all_15_event_types_have_correct_type_string() {
    let addr = test_addr();
    let loc = test_location("a");
    let events: Vec<(IotDomainEvent, &str)> = vec![
        (
            IotDomainEvent::TerminalConnected {
                phone: "a".into(),
                addr,
                version: Jt808Version::V2011,
                port: 8988,
            },
            "iot.terminal.connected",
        ),
        (
            IotDomainEvent::TerminalAuthenticated {
                phone: "a".into(),
                method: AuthMethod::AuthCode,
                version: Jt808Version::V2019,
            },
            "iot.terminal.authenticated",
        ),
        (
            IotDomainEvent::TerminalDisconnected {
                phone: "a".into(),
                addr,
                reason: DisconnectReason::PeerClosed,
            },
            "iot.terminal.disconnected",
        ),
        (test_heartbeat("a"), "iot.terminal.heartbeat"),
        (
            IotDomainEvent::LocationReceived {
                phone: "a".into(),
                location: loc.clone(),
            },
            "iot.location.received",
        ),
        (
            IotDomainEvent::BatchLocationReceived {
                phone: "a".into(),
                locations: vec![],
            },
            "iot.location.batch_received",
        ),
        (
            IotDomainEvent::VideoFrameReceived {
                phone: "a".into(),
                channel: 1,
                frame_size: 1024,
                source: FrameSource::Tcp8988,
            },
            "iot.video.frame_received",
        ),
        (
            IotDomainEvent::VideoStreamStarted {
                phone: "a".into(),
                channel: 1,
            },
            "iot.video.stream_started",
        ),
        (
            IotDomainEvent::VideoStreamStopped {
                phone: "a".into(),
                channel: 1,
                reason: "done".into(),
            },
            "iot.video.stream_stopped",
        ),
        (
            IotDomainEvent::CommandSent {
                phone: "a".into(),
                cmd_id: 0x8001,
                flow_no: 1,
            },
            "iot.command.sent",
        ),
        (
            IotDomainEvent::CommandAcknowledged {
                phone: "a".into(),
                cmd_id: 0x8001,
                flow_no: 1,
                result: 0,
            },
            "iot.command.acknowledged",
        ),
        (
            IotDomainEvent::AlarmTriggered {
                phone: "a".into(),
                alarm_flag: 1,
                location: loc,
            },
            "iot.alarm.triggered",
        ),
        (
            IotDomainEvent::RouteDeviated {
                phone: "a".into(),
                vehicle_id: 1,
                distance_meters: 500.0,
                threshold_meters: 300.0,
            },
            "iot.alarm.route_deviated",
        ),
        (
            IotDomainEvent::ProtocolVersionMismatch {
                phone: "a".into(),
                terminal_version: Jt808Version::V2019,
                configured_version: Jt808Version::V2011,
            },
            "iot.system.version_mismatch",
        ),
        (
            IotDomainEvent::UnmatchedDevice {
                phone: "a".into(),
                addr,
            },
            "iot.system.unmatched_device",
        ),
    ];
    assert_eq!(events.len(), 15, "must cover all 15 event types");
    for (event, expected) in &events {
        assert_eq!(event.event_type(), *expected);
        assert_eq!(event.phone(), "a");
    }
}

// ============================================================
// § 3. 背压保护
// ============================================================

#[test]
fn backpressure_lagged_detection() {
    let bus = IotEventBus::new(4);
    let mut rx = bus.subscribe();
    // 发布 8 个事件超过容量 4
    for i in 0..8 {
        bus.publish(test_heartbeat(&format!("phone_{}", i)));
    }
    let (published, _) = bus.metrics();
    assert_eq!(published, 8);
    // 接收者应收到 Lagged
    match rx.try_recv() {
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => {
            assert!(n > 0);
        },
        other => panic!(
            "expected Lagged, got: {:?}",
            other.map(|e| e.phone().to_string())
        ),
    }
}

#[test]
fn newest_events_survive_after_overflow() {
    let bus = IotEventBus::new(2);
    let mut rx = bus.subscribe();
    bus.publish(test_heartbeat("old"));
    bus.publish(test_heartbeat("mid"));
    bus.publish(test_heartbeat("new"));
    // 最新事件应可读取
    let mut found_new = false;
    for _ in 0..5 {
        match rx.try_recv() {
            Ok(event) if event.phone() == "new" => {
                found_new = true;
                break;
            },
            Ok(_) => continue,
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(_) => break,
        }
    }
    assert!(found_new, "newest event should survive");
}

// ============================================================
// § 4. GpsLocation 值对象
// ============================================================

#[test]
fn gps_location_valid_china_coords() {
    let loc = test_location("phone");
    assert!(loc.is_valid(), "China coords should be valid");
}

#[test]
fn gps_location_zero_zero_invalid() {
    let loc = GpsLocation {
        latitude: 0.0,
        longitude: 0.0,
        speed: 0.0,
        direction: 0.0,
        altitude: 0.0,
        alarm_flag: 0,
        status: 0,
        timestamp: Utc::now(),
    };
    assert!(!loc.is_valid(), "(0,0) should be invalid");
}

// ============================================================
// § 5. FrameSource 属性
// ============================================================

#[test]
fn frame_source_tcp_udp_classification() {
    assert!(FrameSource::Tcp8988.is_tcp());
    assert!(FrameSource::Tcp9788.is_tcp());
    assert!(FrameSource::Tcp9789.is_tcp());
    assert!(FrameSource::Udp8988.is_udp());
    assert!(FrameSource::Udp9788.is_udp());
    assert!(!FrameSource::Tcp8988.is_udp());
    assert!(!FrameSource::Udp8988.is_tcp());
}

#[test]
fn frame_source_port_mapping() {
    assert_eq!(FrameSource::Tcp8988.port(), 8988);
    assert_eq!(FrameSource::Udp8988.port(), 8988);
    assert_eq!(FrameSource::Tcp9788.port(), 9788);
    assert_eq!(FrameSource::Udp9788.port(), 9788);
    assert_eq!(FrameSource::Tcp9789.port(), 9789);
}

#[test]
fn frame_source_display() {
    assert_eq!(format!("{}", FrameSource::Tcp8988), "TCP:8988");
    assert_eq!(format!("{}", FrameSource::Udp9788), "UDP:9788");
}

// ============================================================
// § 6. Default 实现
// ============================================================

#[test]
fn default_event_bus_capacity() {
    let bus = IotEventBus::default();
    let (published, dropped) = bus.metrics();
    assert_eq!(published, 0);
    assert_eq!(dropped, 0);
}
