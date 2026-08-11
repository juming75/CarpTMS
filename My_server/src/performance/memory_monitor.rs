//! Memory Monitoring Module (Unified)
//!
//! This module re-exports the enhanced memory monitoring module as the primary
//! implementation while maintaining backward compatibility with the original API.

pub use super::enhanced_memory_monitor::EnhancedMemoryMonitor as MemoryMonitor;
pub use super::enhanced_memory_monitor::EnhancedMemoryMonitorConfig as MemoryMonitorConfig;
pub use super::enhanced_memory_monitor::EnhancedMemoryMonitoringService as MemoryLimitService;
