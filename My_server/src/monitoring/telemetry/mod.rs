//! OpenTelemetry 遥测模块（从 src/telemetry.rs 迁移至 monitoring/）
use opentelemetry_otlp::WithExportConfig;
use std::sync::OnceLock;
use tracing_subscriber::prelude::__tracing_subscriber_SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

static TELEMETRY_GUARD: OnceLock<opentelemetry_sdk::trace::TracerProvider> = OnceLock::new();

pub fn init_telemetry(service_name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let env_filter = tracing_subscriber::EnvFilter::from_default_env();

    let version = env!("CARGO_PKG_VERSION");
    let environment = std::env::var("RUST_ENV").unwrap_or_else(|_| "development".to_string());

    let log_format = std::env::var("LOG_FORMAT").unwrap_or_default();
    let otel_enabled = std::env::var("OTEL_TRACING_ENABLED")
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);

    if otel_enabled {
        init_with_otel(service_name, version, &environment, env_filter)
    } else if log_format == "json" {
        init_json(env_filter, service_name, version, &environment)
    } else {
        init_pretty(env_filter)
    }
}

fn init_with_otel(
    service_name: &str,
    version: &str,
    environment: &str,
    env_filter: tracing_subscriber::EnvFilter,
) -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .unwrap_or_else(|_| "http://localhost:4317".to_string());

    let exporter = opentelemetry_otlp::new_exporter()
        .tonic()
        .with_endpoint(&endpoint);

    let tracer = opentelemetry_otlp::new_pipeline()
        .tracing()
        .with_exporter(exporter)
        .with_trace_config(opentelemetry_sdk::trace::config().with_resource(
            opentelemetry_sdk::Resource::new(vec![
                opentelemetry::KeyValue::new("service.name", service_name.to_string()),
                opentelemetry::KeyValue::new("service.version", version.to_string()),
                opentelemetry::KeyValue::new("deployment.environment", environment.to_string()),
            ]),
        ))
        .install_batch(opentelemetry_sdk::runtime::Tokio)?;

    let _ = TELEMETRY_GUARD;

    let otel_layer = tracing_opentelemetry::layer().with_tracer(tracer);

    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .json()
        .with_target(true)
        .with_file(true)
        .with_line_number(true);

    let log_buffer_layer = crate::monitoring::log_buffer::LogBufferLayer;

    tracing_subscriber::registry()
        .with(env_filter)
        .with(otel_layer)
        .with(fmt_layer)
        .with(log_buffer_layer)
        .try_init()?;

    tracing::info!(
        service_name,
        version,
        environment,
        "Telemetry initialized with OpenTelemetry OTLP exporter"
    );

    Ok(())
}

fn init_json(
    env_filter: tracing_subscriber::EnvFilter,
    service_name: &str,
    version: &str,
    environment: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let fmt_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .json()
        .with_target(true)
        .with_file(true)
        .with_line_number(true);

    let log_buffer_layer = crate::monitoring::log_buffer::LogBufferLayer;

    tracing_subscriber::registry()
        .with(env_filter)
        .with(fmt_layer)
        .with(log_buffer_layer)
        .try_init()?;

    tracing::info!(
        service_name,
        version,
        environment,
        "Telemetry initialized with JSON format"
    );

    Ok(())
}

fn init_pretty(
    env_filter: tracing_subscriber::EnvFilter,
) -> Result<(), Box<dyn std::error::Error>> {
    let log_buffer_layer = crate::monitoring::log_buffer::LogBufferLayer;

    tracing_subscriber::registry()
        .with(env_filter)
        .with(tracing_subscriber::fmt::layer().with_ansi(false))
        .with(log_buffer_layer)
        .try_init()?;

    Ok(())
}

pub fn shutdown_telemetry() {
    opentelemetry::global::shutdown_tracer_provider();
}

#[macro_export]
macro_rules! enter_span {
    ($span:expr) => {
        let _enter = $span.enter();
    };
}

#[macro_export]
macro_rules! trace_event {
    ($name:expr) => {
        tracing::event!(tracing::Level::INFO, $name);
    };
    ($name:expr, $($key:expr => $value:expr),*) => {
        tracing::event!(tracing::Level::INFO, $name, $($key => $value),*);
    };
}

#[macro_export]
macro_rules! trace_error {
    ($name:expr, $error:expr) => {
        tracing::event!(tracing::Level::ERROR, $name, error = ?$error);
    };
    ($name:expr, $error:expr, $($key:expr => $value:expr),*) => {
        tracing::event!(tracing::Level::ERROR, $name, error = ?$error, $($key => $value),*);
    };
}

#[macro_export]
macro_rules! trace_info {
    ($name:expr) => {
        tracing::event!(tracing::Level::INFO, $name);
    };
    ($name:expr, $($key:expr => $value:expr),*) => {
        tracing::event!(tracing::Level::INFO, $name, $($key => $value),*);
    };
}

#[macro_export]
macro_rules! trace_warn {
    ($name:expr) => {
        tracing::event!(tracing::Level::WARN, $name);
    };
    ($name:expr, $($key:expr => $value:expr),*) => {
        tracing::event!(tracing::Level::WARN, $name, $($key => $value),*);
    };
}
