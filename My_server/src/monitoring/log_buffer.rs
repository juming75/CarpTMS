//! 内存环形日志缓冲区
use std::collections::VecDeque;
use std::sync::{OnceLock, RwLock};

use serde::Serialize;
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::Layer;

#[derive(Debug, Clone, Serialize)]
pub struct BufferedLogEntry {
    pub timestamp: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

const BUFFER_CAPACITY: usize = 500;

struct LogBuffer {
    entries: RwLock<VecDeque<BufferedLogEntry>>,
}

impl LogBuffer {
    fn new() -> Self {
        Self {
            entries: RwLock::new(VecDeque::with_capacity(BUFFER_CAPACITY)),
        }
    }

    fn push(&self, entry: BufferedLogEntry) {
        if let Ok(mut guard) = self.entries.write() {
            if guard.len() >= BUFFER_CAPACITY {
                guard.pop_front();
            }
            guard.push_back(entry);
        }
    }

    fn recent(&self, limit: usize) -> Vec<BufferedLogEntry> {
        let guard = match self.entries.read() {
            Ok(g) => g,
            Err(_) => return Vec::new(),
        };
        let take = limit.min(guard.len());
        guard.iter().rev().take(take).rev().cloned().collect()
    }
}

static LOG_BUFFER: OnceLock<LogBuffer> = OnceLock::new();

fn buffer() -> &'static LogBuffer {
    LOG_BUFFER.get_or_init(LogBuffer::new)
}

pub fn get_recent_logs(limit: usize) -> Vec<BufferedLogEntry> {
    buffer().recent(limit)
}

pub struct LogBufferLayer;

#[derive(Default)]
struct MessageVisitor {
    message: Option<String>,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = Some(format!("{:?}", value));
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_string());
        }
    }
}

impl<S: Subscriber> Layer<S> for LogBufferLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let level = metadata.level().as_str().to_string();
        let target = metadata.target().to_string();
        let timestamp = chrono::Local::now().to_rfc3339();

        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        let message = visitor.message.unwrap_or_else(|| metadata.name().to_string());

        buffer().push(BufferedLogEntry {
            timestamp,
            level,
            target,
            message,
        });
    }
}
