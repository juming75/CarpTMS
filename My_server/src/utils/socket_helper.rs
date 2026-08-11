//! Socket binding helpers with SO_REUSEADDR for Windows
//!
//! Fixes the recurring "port already in use" (os error 10048) issue on Windows
//! where TIME_WAIT prevents binding to ports after a service restart.
//!
//! 根治方案：
//! 1. SO_REUSEADDR — 允许绑定处于 TIME_WAIT 状态的端口
//! 2. 指数退避重试 — 30次重试，最大 60 秒等待
//! 3. 启动健康验证 — 所有关键端口必须成功绑定，否则服务启动失败
//! 4. 端口看门狗 — 后台线程监控端口健康状态

use std::net::SocketAddr;
use std::time::Duration;
use tracing::{debug, error, info, warn};

/// Maximum retry attempts for port binding
const MAX_RETRIES: u32 = 30;

/// Base delay between retry attempts (in seconds), with exponential backoff
const BASE_RETRY_DELAY_SECS: u64 = 2;

/// Critical ports that must be bound for the service to function
pub const CRITICAL_PORTS: &[u16] = &[8082, 8988, 9788, 9789, 9808, 9809, 1883, 5060];

/// Bind a TCP listener with SO_REUSEADDR set before bind
///
/// On Windows, this allows binding to ports that are in TIME_WAIT state
/// after a previous process using the port has exited.
/// Uses exponential backoff for retries.
pub fn bind_tcp_listener(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    use socket2::{Domain, Protocol, Type};

    let mut last_error: Option<std::io::Error> = None;

    for attempt in 1..=MAX_RETRIES {
        let result = (|| -> std::io::Result<std::net::TcpListener> {
            let sock = socket2::Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
            sock.set_reuse_address(true)?;
            sock.set_nonblocking(false)?;
            sock.bind(&addr.into())?;
            sock.listen(128)?;
            let std_listener: std::net::TcpListener = sock.into();
            Ok(std_listener)
        })();

        match result {
            Ok(listener) => {
                if attempt > 1 {
                    info!("✅ [PORT] TCP {} bound after {} attempts", addr, attempt);
                }
                return Ok(listener);
            },
            Err(e) => {
                let is_addr_in_use = e.raw_os_error() == Some(10048);
                last_error = Some(e);

                if is_addr_in_use && attempt < MAX_RETRIES {
                    // Exponential backoff: 2s, 4s, 8s, 16s, cap at 30s
                    let delay = std::cmp::min(
                        BASE_RETRY_DELAY_SECS * (1u64 << std::cmp::min(attempt - 1, 4)),
                        30,
                    );
                    if attempt % 5 == 0 || attempt == 1 {
                        warn!(
                            "[PORT] TCP {} attempt {}/{} (port in use, waiting {}s)...",
                            addr, attempt, MAX_RETRIES, delay
                        );
                    }
                    std::thread::sleep(Duration::from_secs(delay));
                    continue;
                } else if !is_addr_in_use {
                    error!(
                        "❌ [PORT] TCP {} bind error (non-10048): {:?}",
                        addr, last_error
                    );
                    return Err(last_error.expect("last_error is Some in non-10048 branch"));
                }
            },
        }
    }

    let err = last_error.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!("Port {} still in use after {} attempts", addr, MAX_RETRIES),
        )
    });
    error!("❌ [PORT] TCP {} FAILED after {} attempts (port stuck in TIME_WAIT or held by zombie process)", addr, MAX_RETRIES);
    Err(err)
}

/// Bind a UDP socket with SO_REUSEADDR set before bind
pub fn bind_udp_socket(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Type};

    let mut last_error: Option<std::io::Error> = None;

    for attempt in 1..=MAX_RETRIES {
        let result = (|| -> std::io::Result<std::net::UdpSocket> {
            let sock = socket2::Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            sock.set_reuse_address(true)?;
            sock.set_nonblocking(false)?;
            sock.bind(&addr.into())?;
            let std_socket: std::net::UdpSocket = sock.into();
            Ok(std_socket)
        })();

        match result {
            Ok(socket) => {
                if attempt > 1 {
                    info!("✅ [PORT] UDP {} bound after {} attempts", addr, attempt);
                }
                return Ok(socket);
            },
            Err(e) => {
                let is_addr_in_use = e.raw_os_error() == Some(10048);
                last_error = Some(e);

                if is_addr_in_use && attempt < MAX_RETRIES {
                    let delay = std::cmp::min(
                        BASE_RETRY_DELAY_SECS * (1u64 << std::cmp::min(attempt - 1, 4)),
                        30,
                    );
                    if attempt % 5 == 0 || attempt == 1 {
                        warn!(
                            "[PORT] UDP {} attempt {}/{} (port in use, waiting {}s)...",
                            addr, attempt, MAX_RETRIES, delay
                        );
                    }
                    std::thread::sleep(Duration::from_secs(delay));
                    continue;
                } else if !is_addr_in_use {
                    error!(
                        "❌ [PORT] UDP {} bind error (non-10048): {:?}",
                        addr, last_error
                    );
                    return Err(last_error.expect("last_error is Some in non-10048 branch"));
                }
            },
        }
    }

    let err = last_error.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!("Port {} still in use after {} attempts", addr, MAX_RETRIES),
        )
    });
    error!(
        "❌ [PORT] UDP {} FAILED after {} attempts",
        addr, MAX_RETRIES
    );
    Err(err)
}

/// Convert std::net::TcpListener to tokio::net::TcpListener
pub fn std_to_tokio_tcp(
    std_listener: std::net::TcpListener,
) -> std::io::Result<tokio::net::TcpListener> {
    std_listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(std_listener)
}

/// Convert std::net::UdpSocket to tokio::net::UdpSocket
pub fn std_to_tokio_udp(std_socket: std::net::UdpSocket) -> std::io::Result<tokio::net::UdpSocket> {
    std_socket.set_nonblocking(true)?;
    tokio::net::UdpSocket::from_std(std_socket)
}

/// Wait for a port to become free (not in use by any process)
/// Uses SO_REUSEADDR to properly check if the port is available for binding
pub fn wait_for_port_free(port: u16, timeout_secs: u64) -> bool {
    use socket2::{Domain, Protocol, Type};

    let start = std::time::Instant::now();
    let deadline = Duration::from_secs(timeout_secs);

    while start.elapsed() < deadline {
        let test_addr: SocketAddr = format!("0.0.0.0:{}", port)
            .parse()
            .expect("0.0.0.0:<u16> is valid SocketAddr");

        // Try with SO_REUSEADDR — this is the correct check
        // If we can bind with SO_REUSEADDR, the port is effectively free for our use
        if let Ok(sock) = socket2::Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)) {
            if sock.set_reuse_address(true).is_ok() {
                if sock.bind(&test_addr.into()).is_ok() {
                    info!(
                        "✅ [PORT] Port {} is ready (bindable with SO_REUSEADDR)",
                        port
                    );
                    return true;
                }
            }
        }

        std::thread::sleep(Duration::from_secs(1));
    }

    warn!(
        "⚠️  [PORT] Port {} still not available after {}s timeout",
        port, timeout_secs
    );
    false
}

/// 🔴 启动健康验证：确保所有关键端口都已成功绑定
///
/// 此函数应在所有协议服务器启动完成后调用。
/// 如果任一关键端口未绑定，返回错误，防止服务在降级状态下运行。
///
/// 返回: Ok(Vec<u16>) — 成功绑定的端口列表
///        Err(Vec<u16>) — 未绑定的端口列表（可能致命）
pub fn verify_critical_ports_bound() -> Result<Vec<u16>, Vec<u16>> {
    use std::net::TcpStream;
    use std::time::Instant;

    let mut bound_ports = Vec::new();
    let mut unbound_ports = Vec::new();

    for &port in CRITICAL_PORTS {
        let addr = format!("127.0.0.1:{}", port);
        let start = Instant::now();
        let mut bound = false;

        // 尝试连接，超时 500ms
        while start.elapsed() < Duration::from_millis(500) {
            if TcpStream::connect_timeout(
                &addr.parse().expect("127.0.0.1:<u16> is valid SocketAddr"),
                Duration::from_millis(100),
            )
            .is_ok()
            {
                bound = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        if bound {
            bound_ports.push(port);
            info!(
                "✅ [PORT-VERIFY] Port {} is bound and accepting connections",
                port
            );
        } else {
            unbound_ports.push(port);
            error!(
                "❌ [PORT-VERIFY] Port {} is NOT bound after startup! Service may be degraded.",
                port
            );
        }
    }

    if unbound_ports.is_empty() {
        info!(
            "✅ [PORT-VERIFY] All {} critical ports verified bound: {:?}",
            bound_ports.len(),
            bound_ports
        );
        Ok(bound_ports)
    } else {
        error!(
            "⚠️  [PORT-VERIFY] {}/{} critical ports failed: unbound={:?}, bound={:?}",
            unbound_ports.len(),
            CRITICAL_PORTS.len(),
            unbound_ports,
            bound_ports
        );
        Err(unbound_ports)
    }
}

/// 🔴 端口看门狗：启动后台线程定期检查端口健康
///
/// 每 60 秒检查一次所有关键端口。如果发现端口不健康，记录警告。
/// 这是防御性监控，确保即使某些端口静默失败也能被检测到。
pub fn start_port_watchdog() {
    std::thread::spawn(|| {
        info!("🐕 [PORT-WATCHDOG] Starting port health watchdog (checking every 60s)...");
        loop {
            std::thread::sleep(Duration::from_secs(60));

            let result = verify_critical_ports_bound();
            match &result {
                Ok(ports) => {
                    debug!("🐕 [PORT-WATCHDOG] All {} ports healthy", ports.len());
                },
                Err(unbound) => {
                    warn!(
                        "🐕 [PORT-WATCHDOG] {} ports unhealthy: {:?}",
                        unbound.len(),
                        unbound
                    );
                },
            }
        }
    });
}
