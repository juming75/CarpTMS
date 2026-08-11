//! / 视频流分发服务器模块（Phase 3.3 合并 → Phase 6 拆分）
//!
//! 本模块聚合了所有视频流输出/分发服务器实现：
//! - HTTP-FLV 流式输出（play_flv / FlvStreamManager）
//! - HLS 输出（HlsStreamManager / M3U8 + TS 分片）
//! - RTMP 输出（RtmpStreamManager / RTMP TCP Server）
//! - JT1078 TCP 推流接入（TcpStreamServer）

pub mod flv;
pub mod hls;
pub mod rtmp;
pub mod tcp_stream;

// Re-export all public items for backward compatibility
pub use flv::{
    configure_flv_routes, create_flv_manager, FlvData, FlvPlayQuery, FlvStreamManager,
    FlvStreamStats,
};

pub use hls::{
    build_pat_segment, build_pmt_segment, build_ts_header, configure_hls_routes,
    create_hls_manager, get_hls_playlist, get_hls_segment, get_hls_stats, get_hls_stream_info,
    get_recordings, start_history_playback, stop_history_playback, HistoryPlaybackRequest,
    HlsPlayQuery, HlsServerConfig, HlsStats, HlsStream, HlsStreamManager, TsSegment,
};

pub use rtmp::{
    configure_rtmp_routes, create_rtmp_manager, get_rtmp_stats, start_rtmp_server, RtmpData,
    RtmpServerConfig, RtmpStreamManager, RtmpStreamStats,
};

pub use tcp_stream::{
    configure_tcp_stream_routes, create_tcp_stream_server, TcpStreamClient, TcpStreamServer,
    TcpStreamServerConfig, TcpStreamStats,
};
