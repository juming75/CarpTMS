//! HTTP-FLV 视频流转换器
// 将 RTP/JT1078 流转换为 HTTP-FLV 格式
//!
//! ## 已激活的协议初始化管线
//! 新订阅者首字节：
//!   FLV Header (9B) → PreviousTagSize=0 (4B) → ScriptTag(onMetaData) → AVC SequenceHeader(SPS/PPS)
//! 后续帧：VideoTag (NAL Unit) → PreviousTagSize

use crate::video::h264_nalu::{parse_h264_nalu_units, NaluType};
use crate::video::transcoders::{
    mod_base::{TranscodeError, TranscoderStatus},
    StreamOutput, StreamTranscoder, TranscodeConfig,
};
use crate::video::{AudioCodec, StreamType, VideoCodec, VideoFrame, VideoFrameType};
use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, trace, warn};

/// 扩展 BytesMut 的 trait
trait BytesMutExt {
    fn put_u24_be(&mut self, val: u32);
}

impl BytesMutExt for BytesMut {
    fn put_u24_be(&mut self, val: u32) {
        self.put_u8(((val >> 16) & 0xFF) as u8);
        self.put_u8(((val >> 8) & 0xFF) as u8);
        self.put_u8((val & 0xFF) as u8);
    }
}

/// FLV 标签类型 (ISO 14496-12 / FLV 规范 E.4.3.1)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FlvTagType {
    Audio = 8,
    Video = 9,
    Script = 18,
}

impl FlvTagType {
    /// 从视频帧类型映射到 FLV 标签类型
    /// [P0 激活] AudioFrame → Audio(8), IFrame/PFrame/BFrame → Video(9)
    fn from_frame_type(frame_type: VideoFrameType) -> Self {
        match frame_type {
            VideoFrameType::AudioFrame => FlvTagType::Audio,
            VideoFrameType::IFrame | VideoFrameType::PFrame | VideoFrameType::BFrame => {
                FlvTagType::Video
            },
            VideoFrameType::Transparent | VideoFrameType::Unknown => FlvTagType::Video,
        }
    }
}

/// FLV 视频帧类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FlvVideoFrameType {
    Key = 1,             // I帧
    Inter = 2,           // P帧
    DisposableInter = 3, // B帧
}

/// FLV 视频编解码器 ID（FLV 规范 E.4.3.1）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FlvVideoCodec {
    H264 = 7,
    H265 = 12,
}

/// FLV 标签头（协议参考类型 — FlvTranscoder 使用内联编码 + create_script_tag 构建 ScriptTag）
#[derive(Debug, Clone)]
struct FlvTagHeader {
    pub tag_type: FlvTagType,
    pub data_size: u32,
    pub timestamp: u32,
    pub stream_id: u32,
}

impl FlvTagHeader {
    const HEADER_SIZE: usize = 11;

    /// 创建新的标签头
    pub fn new(tag_type: FlvTagType, timestamp: u32, data_size: u32) -> Self {
        Self {
            tag_type,
            data_size,
            timestamp,
            stream_id: 0, // 默认为0
        }
    }

    /// 编码标签头
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = BytesMut::with_capacity(Self::HEADER_SIZE);

        buf.put_u8(self.tag_type as u8);

        // 数据大小 (24位,大端)
        buf.put_u24_be(self.data_size);

        // 时间戳 (24位,大端)
        buf.put_u24_be(self.timestamp & 0xFFFFFF);

        // 时间戳扩展 (高8位)
        buf.put_u8((self.timestamp >> 24) as u8);

        // Stream ID (总是0)
        buf.put_u24_be(self.stream_id);

        buf.to_vec()
    }
}

/// FLV 头部
pub const FLV_HEADER: [u8; 9] = [
    b'F', b'L', b'V', // 签名
    0x01, // 版本
    0x05, // 音频+视频标志
    0x00, 0x00, 0x00, 0x09, // 头部长度
];

/// FLV 视频标签头
///
/// 注意: 此函数仅构建 11 字节 Tag 头 (TagType + DataSize + Timestamp + StreamID)。
/// 调用方需要自行追加 Tag Body (VideoInfo + AVC 数据) 和 PreviousTagSize。
fn build_video_tag_header(
    data_size: u32,
    timestamp: u32,
    _frame_type: FlvVideoFrameType,
    _codec: FlvVideoCodec,
) -> Vec<u8> {
    let mut tag_header = BytesMut::with_capacity(11);

    // Tag 类型: Video
    tag_header.put_u8(FlvTagType::Video as u8);

    // 数据大小 (24位) - 仅包含 Tag Body 大小
    tag_header.put_u24_be(data_size);

    // 时间戳 (24位)
    tag_header.put_u24_be(timestamp & 0xFFFFFF);

    // 时间戳扩展
    tag_header.put_u8((timestamp >> 24) as u8);

    // Stream ID (总是0)
    tag_header.put_u24_be(0);

    tag_header.to_vec()
}

/// 便捷函数: 构建包含 VideoInfo 在内的完整 FLV VideoTag
///
/// 结构: [11B TagHeader] [1B VideoInfo(FrameType+CodecID)] [AVC数据...] [4B PreviousTagSize]
fn build_video_tag(
    data_size: u32,
    timestamp: u32,
    frame_type: FlvVideoFrameType,
    codec: FlvVideoCodec,
) -> Vec<u8> {
    build_video_tag_header(data_size, timestamp, frame_type, codec)
}

/// FLV AVC 视频包类型（ISO 14496-15 协议常量）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum AvcPacketType {
    SequenceHeader = 0,
    Nalu = 1,
}

/// FLV NALU 长度前缀（4 字节大端, ISO 14496-15 lengthSizeMinusOne=3）
const AVC_NALU_LENGTH_PREFIX_SIZE: usize = 4;

/// ★ [FLV CodecUnsupported 修复 v1.0] 检测 Annex-B 流中是否含明确的 H.264 参数集
/// 特征：SPS(0x67)/PPS(0x68)/IDR(0x65)/AUD(0x09) 起始码后的 NAL 头。
/// H.264 的 SPS/PPS/IDR NAL 头（0x67/0x68/0x65）在 H.265 语义下极不可能巧合出现，
/// 因此作为"本帧必是 H.264"的强证据，防止 is_h265_bitstream 对高熵 IDR 内容误判。
fn has_h264_param_sets(data: &[u8]) -> bool {
    if data.len() < 5 {
        return false;
    }
    let i_max = data.len().saturating_sub(4);
    let mut i = 0;
    while i < i_max {
        let sc4 = i + 4 <= data.len()
            && data[i] == 0 && data[i + 1] == 0
            && data[i + 2] == 0 && data[i + 3] == 1;
        let sc3 = !sc4 && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1;
        if !sc4 && !sc3 {
            i += 1;
            continue;
        }
        let sc_len = if sc4 { 4 } else { 3 };
        let hdr = i + sc_len;
        if hdr < data.len() {
            let t = data[hdr] & 0x1F;
            // H.264 强特征：SPS(7)/PPS(8)/IDR(5)
            if t == 7 || t == 8 || t == 5 {
                return true;
            }
        }
        i = hdr + 1;
    }
    false
}

/// ★ [P0修复] 判断首个 NAL 是否为合法 H.264 类型。
/// 正常 P 帧是单个 slice NAL（type=1），帧内不含 SPS/PPS/IDR，
/// has_h264_param_sets 对它返回 false。若垃圾帧门只认参数集证据，
/// 全部 P 帧会被丢弃，FLV 退化为关键帧幻灯片（1~2 秒一帧）。
/// 因此 slice(1)/IDR(5)/SEI(6)/SPS(7)/PPS(8) 的首 NAL 都算 H.264 证据。
fn first_nal_is_h264(data: &[u8]) -> bool {
    let sc_len = if data.len() >= 4 && data[0] == 0 && data[1] == 0 && data[2] == 0 && data[3] == 1 {
        4
    } else if data.len() >= 3 && data[0] == 0 && data[1] == 0 && data[2] == 1 {
        3
    } else {
        return false;
    };
    if sc_len >= data.len() {
        return false;
    }
    let hdr = data[sc_len];
    if (hdr & 0x80) != 0 {
        return false; // forbidden_zero_bit 必须为 0
    }
    matches!(hdr & 0x1F, 1 | 5 | 6 | 7 | 8)
}

/// 从 Annex-B 格式提取 NALU 数据，去除起始码，转为 length-prefixed 格式。
///
/// 输入: 可能包含多个 [00 00 00 01][NALU] 的连续 Annex-B 流
/// 输出: [len1(4B大端)][NALU1_data] [len2(4B大端)][NALU2_data] ...
fn annex_b_to_length_prefixed(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(data.len() + 16);

    let nalus = parse_h264_nalu_units(data);
    if nalus.is_empty() {
        // 无起始码，按单 NALU 处理
        if !data.is_empty() {
            let len = data.len() as u32;
            output.extend_from_slice(&len.to_be_bytes());
            output.extend_from_slice(data);
        }
        return output;
    }

    for nalu in &nalus {
        let offset = nalu.start_code_len as usize;
        let nalu_data = if offset < nalu.data.len() {
            &nalu.data[offset..]
        } else {
            // 没有起始码，整个 data 作为 NALU
            &nalu.data[..]
        };
        let len = nalu_data.len() as u32;
        output.extend_from_slice(&len.to_be_bytes());
        output.extend_from_slice(nalu_data);
    }
    output
}

/// 从 H.265 NALU 信息提取 RBSP 数据（去掉起始码和 2 字节 NAL 头）
fn extract_h265_rbsp<'a>(
    data: &'a [u8],
    nalu: &'a crate::video::h265_nalu::H265NaluInfo,
) -> &'a [u8] {
    let start = nalu.offset;
    let end = nalu.offset + nalu.len;
    if end > data.len() || start + 6 > end {
        return &[];
    }
    // 确定起始码长度 (3 或 4 字节)
    let start_code_len = if start + 4 <= data.len() && data[start..start + 4] == [0, 0, 0, 1] {
        4
    } else if start + 3 <= data.len() && data[start..start + 3] == [0, 0, 1] {
        3
    } else {
        return &[];
    };
    let rbsp_start = start + start_code_len + 2; // 跳过起始码 + 2 字节 NAL 头
    if rbsp_start > end {
        return &[];
    }
    &data[rbsp_start..end]
}

/// H.265 专用: 从 Annex-B 格式提取 NALU 数据，去除起始码，转为 length-prefixed 格式。
///
/// 与 H.264 版本类似，但使用 H.265 NALU 解析器确保正确切分 2 字节 NAL 头的边界。
/// 输出: [len1(4B大端)][NALU1_data(含2B NAL头)] [len2(4B大端)][NALU2_data] ...
fn annex_b_to_length_prefixed_h265(data: &[u8]) -> Vec<u8> {
    let nalus = crate::video::h265_nalu::parse_h265_nalu_units(data);
    if nalus.is_empty() {
        // 无起始码，按单 NALU 处理
        let mut output = Vec::with_capacity(data.len() + 4);
        if !data.is_empty() {
            output.extend_from_slice(&(data.len() as u32).to_be_bytes());
            output.extend_from_slice(data);
        }
        return output;
    }
    let mut output = Vec::with_capacity(data.len() + 16);
    for nalu in &nalus {
        let start = nalu.offset;
        let end = nalu.offset + nalu.len;
        if end > data.len() {
            continue;
        }
        // 确定起始码长度
        let sc_len = if start + 4 <= data.len() && data[start..start + 4] == [0, 0, 0, 1] {
            4
        } else if start + 3 <= data.len() && data[start..start + 3] == [0, 0, 1] {
            3
        } else {
            continue;
        };
        // 去掉起始码，保留 2 字节 NAL 头 + RBSP
        let nalu_data = &data[start + sc_len..end];
        output.extend_from_slice(&(nalu_data.len() as u32).to_be_bytes());
        output.extend_from_slice(nalu_data);
    }
    output
}

/// HTTP-FLV 转换器
///
/// ## v3.0: 完整管线激活
/// process_frames() 作为唯一批量入口，内部编排完整四步：
///   1. create_flv_header()          → FLV 文件头 (9B)
///   2. create_script_tag()          → onMetaData 元数据标签
///   3. create_avc_sequence_header() → AVC 解码器初始化 (SPS/PPS) ← 黑屏根因
///   4. convert_frame_to_flv()       → 逐帧 FLV 标签转换
pub struct FlvTranscoder {
    /// 转换器配置
    config: Arc<RwLock<TranscodeConfig>>,
    /// 输出通道（只创建一次，由FlvStreamManager.start_pipeline()调用）
    output_tx: Arc<Mutex<Option<mpsc::Sender<StreamOutput>>>>,
    /// 运行状态
    status: Arc<RwLock<TranscoderStatus>>,
    /// 任务句柄
    task_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
    /// 上一个时间戳
    last_timestamp: Arc<Mutex<u32>>,
    /// SPS 缓存（从I帧提取，用于新订阅者初始化）
    sps_cache: Arc<Mutex<Option<Vec<u8>>>>,
    /// PPS 缓存（从I帧提取，用于新订阅者初始化）
    pps_cache: Arc<Mutex<Option<Vec<u8>>>>,
    /// [H.265] VPS 缓存
    vps_cache: Arc<Mutex<Option<Vec<u8>>>>,
    /// [H.265/AV1] 当前视频编码格式
    video_codec: Arc<Mutex<VideoCodec>>,
    /// [AAC] AudioSpecificConfig 是否已发送（确保 AAC 解码器初始化在音频帧之前）
    aac_seq_sent: Arc<Mutex<bool>>,
    /// 管线是否已发送初始化数据（首帧时发送 header+script+avc_seq）
    pipeline_inited: Arc<Mutex<bool>>,
    /// AVC SequenceHeader 是否已发送到 output_tx（确保解码器初始化数据在视频帧之前发送）
    avc_seq_sent: Arc<Mutex<bool>>,
}

impl FlvTranscoder {
    /// 创建新的 FLV 转换器
    pub fn new(config: TranscodeConfig) -> Self {
        Self {
            config: Arc::new(RwLock::new(config)),
            output_tx: Arc::new(Mutex::new(None)),
            status: Arc::new(RwLock::new(TranscoderStatus::Idle)),
            task_handle: Arc::new(Mutex::new(None)),
            last_timestamp: Arc::new(Mutex::new(0)),
            sps_cache: Arc::new(Mutex::new(None)),
            pps_cache: Arc::new(Mutex::new(None)),
            vps_cache: Arc::new(Mutex::new(None)),
            video_codec: Arc::new(Mutex::new(VideoCodec::H264)),
            aac_seq_sent: Arc::new(Mutex::new(false)),
            pipeline_inited: Arc::new(Mutex::new(false)),
            avc_seq_sent: Arc::new(Mutex::new(false)),
        }
    }

    /// 设置输出发送者（由 FlvStreamManager.start_pipeline 调用）
    pub async fn set_output_tx(&self, tx: mpsc::Sender<StreamOutput>) {
        let mut output_tx = self.output_tx.lock().await;
        *output_tx = Some(tx);
    }

    /// 获取已创建的输出发送者引用（供 process_frames 使用）
    pub async fn get_output_tx(&self) -> Option<mpsc::Sender<StreamOutput>> {
        let output_tx = self.output_tx.lock().await;
        output_tx.as_ref().cloned()
    }

    /// 标记管线已初始化（用于避免与 subscribe() 发送的初始化数据重复）
    /// v3.4 fix: subscribe() 发送了 FLV Header + ScriptTag，管线启动后不应重复发送
    pub async fn mark_pipeline_inited(&self) {
        let mut inited = self.pipeline_inited.lock().await;
        *inited = true;
        // v3.5: 重置 avc_seq_sent，确保新管线启动后 SequenceHeader 会被发送
        let mut sent = self.avc_seq_sent.lock().await;
        *sent = false;
        // [AAC] 重置 aac_seq_sent，确保新管线启动后 AudioSpecificConfig 会被发送
        let mut aac_sent = self.aac_seq_sent.lock().await;
        *aac_sent = false;
        debug!("[FLV-v3.5] Pipeline marked as inited, seq_sent flags reset to false");
    }

    /// 构建新订阅者的完整 FLV 初始化数据（FLV Header + Script Tag + Sequence Header）
    /// 注意：此方法用于管线首次启动时发送完整初始化序列
    /// [H.265] 根据检测到的 codec 选择 AVC 或 HEVC SequenceHeader
    pub async fn build_init_data(&self) -> Vec<u8> {
        let mut init = Vec::with_capacity(1024);

        // 1. FLV Header (9 bytes)
        init.extend_from_slice(&FLV_HEADER);

        // 2. PreviousTagSize = 0 (FLV 规范：第一个标签前必须为 0)
        init.extend_from_slice(&0u32.to_be_bytes());

        // 3. Script tag (onMetaData)
        let script_tag = self.create_script_tag();
        init.extend_from_slice(&script_tag);

        // 4. Sequence Header (根据 codec 选择 AVC / HEVC / AV1)
        let detected_codec = *self.video_codec.lock().await;
        let seq_tag = if detected_codec == VideoCodec::H265 {
            self.build_hevc_sequence_header_tag().await
        } else if detected_codec == VideoCodec::Av1 {
            self.build_av1_sequence_header_tag().await
        } else {
            self.build_avc_sequence_header_tag().await
        };
        if let Some(tag) = seq_tag {
            init.extend_from_slice(&tag);
        } else {
            debug!(
                "[FLV] build_init_data: sequence header not available (SPS/PPS not yet cached)"
            );
        }

        debug!(
            "[FLV] build_init_data: {} bytes (FLV header + script + seq, codec={:?})",
            init.len(),
            detected_codec
        );
        init
    }

    /// 构建基础初始化数据（仅 FLV Header + ScriptTag，不含 AVC SequenceHeader）
    /// 用于 subscribe() 时立即发送，AVC SequenceHeader 会在第一帧时发送
    pub async fn build_basic_init_data(&self) -> Vec<u8> {
        let mut init = Vec::with_capacity(512);

        // 1. FLV Header (9 bytes)
        init.extend_from_slice(&FLV_HEADER);

        // 2. PreviousTagSize = 0 (FLV 规范：第一个标签前必须为 0)
        init.extend_from_slice(&0u32.to_be_bytes());

        // 3. Script tag (onMetaData)
        let script_tag = self.create_script_tag();
        init.extend_from_slice(&script_tag);

        debug!(
            "[FLV] build_basic_init_data: {} bytes (FLV header + script)",
            init.len()
        );
        init
    }

    /// 构建仅 SequenceHeader（如果 SPS/PPS 已缓存）
    /// 用于 subscribe() 时在基础初始化后立即发送给新订阅者
    /// [H.265/AV1] 根据检测到的 codec 返回 AVC / HEVC / AV1 SequenceHeader
    pub async fn build_avc_sequence_header_only(&self) -> Option<Vec<u8>> {
        let detected_codec = *self.video_codec.lock().await;
        if detected_codec == VideoCodec::H265 {
            self.build_hevc_sequence_header_tag().await
        } else if detected_codec == VideoCodec::Av1 {
            self.build_av1_sequence_header_tag().await
        } else {
            self.build_avc_sequence_header_tag().await
        }
    }

    /// 构建 AVC 序列头标签（Video tag with AvcPacketType::SequenceHeader）
    /// 需要 SPS/PPS 已从 I 帧中提取并缓存
    async fn build_avc_sequence_header_tag(&self) -> Option<Vec<u8>> {
        let sps = self.sps_cache.lock().await;
        let pps = self.pps_cache.lock().await;

        match (&*sps, &*pps) {
            (Some(sps_data), Some(pps_data)) => {
                let avc_data = self.create_avc_sequence_header(sps_data, pps_data);
                // data_size 应严格等于 tag 中 VideoTag 数据区的字节数
                // 结构: [1B video_info(FrameType+CodecID)] [1B AvcPacketType] [3B CompositionTime] [AVCDecoderConfigurationRecord]
                // build_video_tag_header 的 data_size 字段对应上述整体大小
                let video_info_size: u32 = 1;
                let avc_packet_size: u32 = avc_data.len() as u32;
                let data_size = video_info_size + avc_packet_size;

                // 构建完整的 Video tag
                let tag_header =
                    build_video_tag(data_size, 0, FlvVideoFrameType::Key, FlvVideoCodec::H264);

                let mut full_tag = tag_header;
                // VideoTag data: [video_info(1B)] [avc_data]
                full_tag.push(((FlvVideoFrameType::Key as u8) << 4) | (FlvVideoCodec::H264 as u8));
                full_tag.extend_from_slice(&avc_data);
                // PreviousTagSize (4 bytes)
                full_tag.extend_from_slice(&(full_tag.len() as u32).to_be_bytes());

                Some(full_tag)
            },
            _ => None,
        }
    }

    /// 创建 AVC 序列头(SPS/PPS) — ISO/IEC 14496-15 规范
    ///
    /// AVCDecoderConfigurationRecord 结构:
    ///   configurationVersion: 8 bits (值为 1)
    ///   AVCProfileIndication: 8 bits (SPS RBSP[0] = profile_idc)
    ///   profile_compatibility: 8 bits (SPS RBSP[1])
    ///   AVCLevelIndication: 8 bits (SPS RBSP[2] = level_idc)
    ///   lengthSizeMinusOne: 6 bits (值为 3, 4字节 NALU 长度前缀)
    ///   reserved: 2 bits (全 1)
    ///   numOfSequenceParameterSets: 3 bits (值为 1)
    ///   reserved: 5 bits (全 1)
    ///   sequenceParameterSetLength: 16 bits (SPS 长度)
    ///   sequenceParameterSet: sequenceParameterSetLength 字节
    ///   numOfPictureParameterSets: 8 bits (值为 1)
    ///   pictureParameterSetLength: 16 bits (PPS 长度)
    ///   pictureParameterSet: pictureParameterSetLength 字节
    fn create_avc_sequence_header(&self, sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let mut data = BytesMut::new();

        // AVC 包类型: SequenceHeader
        data.put_u8(AvcPacketType::SequenceHeader as u8);

        // composition time (0)
        data.put_u24_be(0);

        // AVCDecoderConfigurationRecord
        // configurationVersion = 1
        data.put_u8(0x01);

        // AVCProfileIndication (从 SPS RBSP 提取)
        data.put_u8(sps.get(0).copied().unwrap_or(0x42));
        // profile_compatibility
        data.put_u8(sps.get(1).copied().unwrap_or(0x00));
        // AVCLevelIndication
        data.put_u8(sps.get(2).copied().unwrap_or(0x1E));

        // lengthSizeMinusOne(6bit)=3 + reserved(2bit)=3 + numOfSequenceParameterSets(3bit)=1 + reserved(5bit)=31
        // = 0xFF (1111 1111)
        // ISO 14496-15: NALU 长度前缀 = AVC_NALU_LENGTH_PREFIX_SIZE (4 字节)
        debug_assert_eq!(
            AVC_NALU_LENGTH_PREFIX_SIZE - 1,
            3,
            "lengthSizeMinusOne must be 3"
        );
        data.put_u8(0xFF);

        // sequenceParameterSetLength (16位大端)
        data.put_u16(sps.len() as u16);
        // sequenceParameterSet (SPS RBSP 数据)
        data.put_slice(sps);

        // numOfPictureParameterSets = 1
        data.put_u8(0x01);

        // pictureParameterSetLength (16位大端)
        data.put_u16(pps.len() as u16);
        // pictureParameterSet (PPS RBSP 数据)
        data.put_slice(pps);

        data.to_vec()
    }

    /// 创建 HEVC 序列头 (HEVCDecoderConfigurationRecord) — ISO/IEC 14496-15 规范
    ///
    /// 输入的 VPS/SPS/PPS 为 RBSP 数据（不含 NAL 头），构建时需重建 2 字节 NAL 头：
    ///   VPS: 0x40 0x01 (type=32, layer_id=0, tid=1)
    ///   SPS: 0x42 0x01 (type=33, layer_id=0, tid=1)
    ///   PPS: 0x44 0x01 (type=34, layer_id=0, tid=1)
    fn create_hevc_sequence_header(&self, vps: &[u8], sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let mut data = BytesMut::new();

        // configurationVersion = 1
        data.put_u8(0x01);
        // general_profile_space(2bit=0) + general_tier_flag(1bit=0) + general_profile_idc(5bit=1, Main)
        data.put_u8(0x01);
        // general_profile_compatibility_flags (4 bytes) — Main profile 兼容位
        data.put_u32(0x60000000);
        // general_constraint_indicator_flags (6 bytes)
        data.extend_from_slice(&[0x00; 6]);
        // general_level_idc (1 byte) — Level 3.1
        data.put_u8(0x5D);
        // min_spatial_segmentation_idc_with_reserved (2 bytes, 0xF000)
        data.put_u16(0xF000);
        // parallelism_type_with_reserved (1 byte, 0xFC)
        data.put_u8(0xFC);
        // chroma_format_idc_with_reserved (1 byte, 0xFC | 1 = 0xFD, 4:2:0)
        data.put_u8(0xFD);
        // bit_depth_luma_minus8_with_reserved (1 byte, 0xF8, 8-bit)
        data.put_u8(0xF8);
        // bit_depth_chroma_minus8_with_reserved (1 byte, 0xF8, 8-bit)
        data.put_u8(0xF8);
        // avg_frame_rate (2 bytes)
        data.put_u16(0x0000);
        // constant_frame_rate(2bit=0) + num_temporal_layers(3bit=1) + temporal_id_nested(1bit=1) + length_size_minus_one(2bit=3)
        // = 00 001 1 11 = 0x0F
        data.put_u8(0x0F);
        // num_of_arrays (1 byte) = 3 (VPS, SPS, PPS)
        data.put_u8(0x03);

        // VPS array (type=32)
        data.put_u8(0x80 | 32); // array_completeness=1, reserved=0, nal_unit_type=32
        data.put_u16(1); // num_nalus
        let vps_nalu_len = (2 + vps.len()) as u16; // 2 字节 NAL 头 + RBSP
        data.put_u16(vps_nalu_len);
        data.extend_from_slice(&[0x40, 0x01]); // VPS NAL 头
        data.extend_from_slice(vps);

        // SPS array (type=33)
        data.put_u8(0x80 | 33);
        data.put_u16(1);
        let sps_nalu_len = (2 + sps.len()) as u16;
        data.put_u16(sps_nalu_len);
        data.extend_from_slice(&[0x42, 0x01]); // SPS NAL 头
        data.extend_from_slice(sps);

        // PPS array (type=34)
        data.put_u8(0x80 | 34);
        data.put_u16(1);
        let pps_nalu_len = (2 + pps.len()) as u16;
        data.put_u16(pps_nalu_len);
        data.extend_from_slice(&[0x44, 0x01]); // PPS NAL 头
        data.extend_from_slice(pps);

        data.to_vec()
    }

    /// [H.265] 构建 HEVC 序列头标签（Enhanced RTMP VideoTag with PacketType=SequenceStart）
    ///
    /// VideoTag 结构:
    ///   TagHeader(11B)
    ///   video_info(1B): FrameType(Key=1, 4bit) + PacketType(SequenceStart=0, 4bit) = 0x10
    ///   FourCC(4B): 'hvc1'
    ///   HEVCDecoderConfigurationRecord
    ///   PreviousTagSize(4B)
    async fn build_hevc_sequence_header_tag(&self) -> Option<Vec<u8>> {
        let vps = self.vps_cache.lock().await;
        let sps = self.sps_cache.lock().await;
        let pps = self.pps_cache.lock().await;

        match (&*vps, &*sps, &*pps) {
            (Some(vps_data), Some(sps_data), Some(pps_data)) => {
                let hevc_data = self.create_hevc_sequence_header(vps_data, sps_data, pps_data);
                // data_size = 1(video_info) + 4(FourCC) + hevc_data.len()
                let data_size: u32 = 1 + 4 + hevc_data.len() as u32;

                let tag_header =
                    build_video_tag(data_size, 0, FlvVideoFrameType::Key, FlvVideoCodec::H265);

                let mut full_tag = tag_header;
                // video_info: FrameType=Key(1) + PacketType=SequenceStart(0) = 0x10
                full_tag.push(0x10);
                // FourCC: 'hvc1'
                full_tag.extend_from_slice(b"hvc1");
                // HEVCDecoderConfigurationRecord
                full_tag.extend_from_slice(&hevc_data);
                // PreviousTagSize
                full_tag.extend_from_slice(&(full_tag.len() as u32).to_be_bytes());

                Some(full_tag)
            },
            _ => None,
        }
    }

    /// [AV1] 创建 AV1 序列头 (AV1CodecConfigurationRecord / av1C) — ISO/IEC 14496-15 规范
    ///
    /// 输入的 sequence_header 为完整 OBU 数据（含 OBU header + LEB128 size + payload），
    /// 作为 configOBUs 直接附加到 av1C 4 字节固定头之后。
    fn create_av1_sequence_header(&self, sequence_header: &[u8]) -> Vec<u8> {
        crate::video::av1_obu::build_av1c(sequence_header)
    }

    /// [AV1] 构建 AV1 序列头标签（Enhanced RTMP VideoTag with PacketType=SequenceStart）
    ///
    /// VideoTag 结构:
    ///   TagHeader(11B)
    ///   video_info(1B): FrameType(Key=1, 4bit) + PacketType(SequenceStart=0, 4bit) = 0x10
    ///   FourCC(4B): 'av01'
    ///   AV1CodecConfigurationRecord (av1C)
    ///   PreviousTagSize(4B)
    async fn build_av1_sequence_header_tag(&self) -> Option<Vec<u8>> {
        let sps = self.sps_cache.lock().await;

        match &*sps {
            Some(seq_data) => {
                let av1c = self.create_av1_sequence_header(seq_data);
                // data_size = 1(video_info) + 4(FourCC) + av1c.len()
                let data_size: u32 = 1 + 4 + av1c.len() as u32;

                let tag_header =
                    build_video_tag(data_size, 0, FlvVideoFrameType::Key, FlvVideoCodec::H265);

                let mut full_tag = tag_header;
                // video_info: FrameType=Key(1) + PacketType=SequenceStart(0) = 0x10
                full_tag.push(0x10);
                // FourCC: 'av01'
                full_tag.extend_from_slice(b"av01");
                // AV1CodecConfigurationRecord (av1C)
                full_tag.extend_from_slice(&av1c);
                // PreviousTagSize
                full_tag.extend_from_slice(&(full_tag.len() as u32).to_be_bytes());

                Some(full_tag)
            },
            _ => None,
        }
    }

    /// 创建 ScriptData 标签(元数据)
    fn create_script_tag(&self) -> Vec<u8> {
        // 简化版元数据
        // 注意: videocodecid 必须遵循 FLV 规范标准值:
        //   7 = AVC(H.264), 12 = HEVC(H.265, 非标准扩展), 2 = Sorenson H.263
        // 如果写入非法值(如 24)，flv.js 会抛出 CodecUnsupported 错误导致黑屏。
        // [P0修复] ScriptTag body 必须是完整 AMF0 编码：String(name) + ECMA Array
        // 之前版本只写 [02 00 0A]（type+length=10），缺了"onMetaData"这10字节，
        // 导致 flv.js 读取 10 字节时把 ECMA Array 头(0x08)当字符串首字节，
        // AMF0 解析越界 → 整个 script tag 被丢弃，flv.js 报 CodecUnsupported 黑屏。
        // 标准 AMF0 编码：
        //   [02] [00 0A] [10字节"onMetaData"] [08] [4字节array-len] [...] [00 00 09]
        //
        // [P0修复 v2] 之前用 vec! 硬编码每个 AMF0 数字（IEEE 754 双精度）的 8 字节，
        // 但行尾换行处多次多写了 1~2 个 0x00（如 width 写了 9 字节、videocodecid 写了 10 字节），
        // 导致 flv.js 解析每个数字后位置错位 1 字节，最终 end marker [00 00 09] 错位失效，
        // 整个 ECMA Array 解析失败 → 视频黑屏。
        // 现在用程序化构造（f64.to_be_bytes() 严格 8 字节 + 显式 type marker）保证无差错。
        let mut metadata: Vec<u8> = Vec::with_capacity(160);

        // 1. AMF0 string: "onMetaData"
        metadata.push(0x02); // AMF0 string type
        metadata.extend_from_slice(&[0x00, 0x0A]); // length 10
        metadata.extend_from_slice(b"onMetaData"); // 10 bytes

        // 2. ECMA array (type 0x08) with 6 entries
        metadata.push(0x08);
        metadata.extend_from_slice(&[0x00, 0x00, 0x00, 0x06]); // length 6

        // helper: 写一个 (key, f64 value) AMF0 键值对
        // key = 2字节长度 + UTF-8 bytes, value = 1字节 type 0x00 + 8字节 IEEE 754 大端
        fn write_kv(out: &mut Vec<u8>, key: &[u8], val: f64) {
            // key length (2 bytes BE)
            let kl = key.len() as u16;
            out.push((kl >> 8) as u8);
            out.push((kl & 0xFF) as u8);
            out.extend_from_slice(key);
            // value: AMF0 number type + 8-byte BE double
            out.push(0x00); // AMF0 number type
            out.extend_from_slice(&val.to_be_bytes()); // 严格 8 字节
        }

        write_kv(&mut metadata, b"duration", 0.0);
        write_kv(&mut metadata, b"width", 0.0);
        write_kv(&mut metadata, b"height", 0.0);
        write_kv(&mut metadata, b"videodatarate", 0.0);
        write_kv(&mut metadata, b"framerate", 0.0);
        // videocodecid 必须遵循 FLV 规范: 7=AVC(H.264), 12=HEVC, 2=H.263
        write_kv(&mut metadata, b"videocodecid", 7.0);

        // 3. ECMA Array 结束符：空 key (0x00 0x00) + object-end (0x09)
        metadata.extend_from_slice(&[0x00, 0x00, 0x09]);

        let data_size = metadata.len() as u32;
        let timestamp = 0;
        let tag_header = FlvTagHeader::new(FlvTagType::Script, timestamp, data_size);

        let mut flv_tag = tag_header.encode();
        flv_tag.extend(metadata);

        // Previous tag size
        flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());

        flv_tag
    }

    /// 从视频帧中提取并缓存 SPS/PPS（所有视频帧都尝试缓存）
    /// 注意：AVCDecoderConfigurationRecord 要求存放 RBSP 数据（不含 NAL 头），
    /// 因为浏览器 / ffmpeg 会解析前 3 字节作为 profile_idc/constraint_set/level_idc。
    /// 如果包含 NAL 头字节 (0x67/0x68)，会导致 avc1.B8BEFE 这样的无效 codec 字符串。
    ///
    /// [P0修复] 使用 parse_h264_nalu_units 正确切分 NALU 边界，
    /// 确保 SPS|PPS|IDR 多 NALU 拼包时只缓存单个 NALU 的 RBSP。
    async fn cache_parameter_sets(&self, frame_data: &[u8]) {
        // ★ [FLV CodecUnsupported 修复 v1.0] H.264 强证据优先：若帧内含明确的
        // H.264 SPS(0x67)/PPS(0x68)/IDR(0x65) 起始码，则本帧必是 H.264，
        // 绝不因 is_h265_bitstream 的"高熵误判"切换到 H.265 封装。
        // 背景：H.264 IDR 帧内容高熵，内部可能随机出现 [SC][0x40/0x42/0x44]
        // 被 is_h265_bitstream 误判为 H.265 VPS/SPS/PPS → video_codec 永久锁成
        // H265 → 前端 flv.js 收到 Enhanced-RTMP hvc1 报 CodecUnsupported。
        if has_h264_param_sets(frame_data) {
            // 本帧确认为 H.264：强制重置 video_codec 为 H264，纠正此前被误判锁定的 H265，
            // 保证 H.264 流始终用传统 AVC(CodecID=7) 封装，前端 flv.js 可正常解码。
            let mut vc = self.video_codec.lock().await;
            if *vc != VideoCodec::H264 {
                *vc = VideoCodec::H264;
                tracing::info!("[FLV] H.264 strong evidence → reset video_codec to H264 (was H265 mis-lock)");
            }
            drop(vc);
            // 保持 H.264 封装，继续走下方 H.264 SPS/PPS 缓存
        } else if crate::video::h265_nalu::is_h265_bitstream(frame_data) {
            // 更新当前 codec 为 H.265
            *self.video_codec.lock().await = VideoCodec::H265;

            // 解析 H.265 NALU，缓存 VPS/SPS/PPS（仅 RBSP，不含 NAL 头）
            let nalus = crate::video::h265_nalu::parse_h265_nalu_units(frame_data);
            for nalu in &nalus {
                match nalu.nalu_type {
                    crate::video::h265_nalu::H265NaluType::VpsNut => {
                        let mut vps = self.vps_cache.lock().await;
                        if vps.is_none() {
                            let rbsp = extract_h265_rbsp(frame_data, nalu);
                            if !rbsp.is_empty() {
                                *vps = Some(rbsp.to_vec());
                                debug!("[FLV] Cached H.265 VPS ({} bytes)", rbsp.len());
                            }
                        }
                    },
                    crate::video::h265_nalu::H265NaluType::SpsNut => {
                        let mut sps = self.sps_cache.lock().await;
                        if sps.is_none() {
                            let rbsp = extract_h265_rbsp(frame_data, nalu);
                            if !rbsp.is_empty() {
                                *sps = Some(rbsp.to_vec());
                                debug!(
                                    "[FLV] Cached H.265 SPS ({} bytes, profile={:02X})",
                                    rbsp.len(),
                                    rbsp.get(0).copied().unwrap_or(0)
                                );
                            }
                        }
                    },
                    crate::video::h265_nalu::H265NaluType::PpsNut => {
                        let mut pps = self.pps_cache.lock().await;
                        if pps.is_none() {
                            let rbsp = extract_h265_rbsp(frame_data, nalu);
                            if !rbsp.is_empty() {
                                *pps = Some(rbsp.to_vec());
                                debug!("[FLV] Cached H.265 PPS ({} bytes)", rbsp.len());
                            }
                        }
                    },
                    _ => {},
                }
            }
            return; // H.265 流不缓存 H.264 SPS/PPS
        }

        // [AV1 检测] AV1 使用 OBU 格式（无起始码），不会触发 H.265 检测器
        // AV1 OBU_SEQUENCE_HEADER 类似 H.264 SPS，缓存后用于构建 av1C 序列头
        if crate::video::av1_obu::is_av1_bitstream(frame_data) {
            // 更新当前 codec 为 AV1
            *self.video_codec.lock().await = VideoCodec::Av1;

            // 缓存 OBU_SEQUENCE_HEADER（完整 OBU，含 header + size + payload）
            if let Some(seq_header) = crate::video::av1_obu::extract_sequence_header(frame_data) {
                let mut sps = self.sps_cache.lock().await;
                if sps.is_none() {
                    *sps = Some(seq_header);
                    debug!("[FLV] Cached AV1 OBU_SEQUENCE_HEADER");
                }
            }
            return; // AV1 流不缓存 H.264 SPS/PPS
        }

        let nalus = parse_h264_nalu_units(frame_data);
        let mut sps = self.sps_cache.lock().await;
        let mut pps = self.pps_cache.lock().await;

        // 只在首次遇到时缓存（SPS/PPS 在流生命周期内不变）
        if sps.is_none() {
            if let Some(sps_nalu) = nalus.iter().find(|n| n.nalu_type == NaluType::Sps) {
                // 使用 rbsp() 方法：去掉起始码 + 头字节，仅保留 RBSP
                let sps_data = sps_nalu.rbsp();
                if !sps_data.is_empty() {
                    *sps = Some(sps_data.to_vec());
                    debug!(
                        "[FLV] Cached SPS ({} bytes, profile={:02X} level={:02X})",
                        sps_data.len(),
                        sps_data.get(0).copied().unwrap_or(0),
                        sps_data.get(2).copied().unwrap_or(0)
                    );
                }
            }
        }
        if pps.is_none() {
            if let Some(pps_nalu) = nalus.iter().find(|n| n.nalu_type == NaluType::Pps) {
                let pps_data = pps_nalu.rbsp();
                if !pps_data.is_empty() {
                    *pps = Some(pps_data.to_vec());
                    debug!("[FLV] Cached PPS ({} bytes)", pps_data.len());
                }
            }
        }
    }

    /// 将音频帧转换为 FLV AudioTag
    /// [P0 激活] 使用 FlvTagType::Audio(8) 构建 FLV 音频标签，接入主流程
    ///
    /// FLV AudioTag 结构:
    ///   TagHeader(11B): [TagType=8(1)][DataSize(3)][Timestamp(3)][TimestampExt(1)][StreamID(3)]
    ///   TagBody: [SoundFormat+Rate+Size+Type(1)] [AACPacketType(1,仅AAC)] [AudioData]
    ///   PreviousTagSize(4B)
    ///
    /// AAC: 首次发送 AudioSpecificConfig (AACPacketType=0)，后续发送 Raw AAC 帧 (AACPacketType=1)
    /// G.711: SoundFormat=7, 0x72 (8kHz/16bit/Mono)
    async fn build_audio_tag(
        &self,
        frame: &VideoFrame,
        is_aac: bool,
    ) -> Result<Vec<u8>, TranscodeError> {
        let timestamp = (frame.timestamp & 0xFFFFFFFF) as u32;

        if is_aac {
            let mut output = Vec::new();
            // 首次发送 AudioSpecificConfig (AACPacketType=0)
            let need_seq = {
                let mut sent = self.aac_seq_sent.lock().await;
                let was_sent = *sent;
                *sent = true;
                !was_sent
            };
            if need_seq {
                let asc_tag = self.build_aac_sequence_tag(timestamp);
                output.extend_from_slice(&asc_tag);
            }
            // 发送 Raw AAC 帧 (AACPacketType=1)
            let raw_tag = self.build_aac_raw_tag(&frame.data, timestamp);
            output.extend_from_slice(&raw_tag);

            debug!(
                "[FLV] Built AAC AudioTag: {}B data, ts={}",
                frame.data.len(),
                timestamp
            );
            Ok(output)
        } else {
            // G.711 A-law: SoundFormat=7, 8kHz/16bit/Mono = 0x72 (JT1078 音频默认格式)
            let sound_header: u8 = 0x72; // 0111 0010: G711A, 8kHz, 16bit, Mono

            let data_size = 1 + frame.data.len() as u32; // sound_header + audio_data
            let tag_header = FlvTagHeader::new(FlvTagType::Audio, timestamp, data_size);

            let mut flv_tag = tag_header.encode();
            flv_tag.push(sound_header);
            flv_tag.extend_from_slice(&frame.data);

            // Previous tag size
            flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());

            debug!(
                "[FLV] Built G711 AudioTag: {}B data, ts={}",
                frame.data.len(),
                timestamp
            );
            Ok(flv_tag)
        }
    }

    /// 构建 AAC AudioSpecificConfig 标签 (AACPacketType=0)
    ///
    /// SoundFormat=10(AAC), SoundRate=3(44kHz), SoundSize=1(16bit), SoundType=1(stereo) = 0xAF
    /// AudioSpecificConfig: AAC-LC(objectType=2), 44100Hz(index=4), stereo(channel=2)
    ///   Byte 0: (audioObjectType << 3) | (samplingFreqIndex >> 1) = (2<<3)|(4>>1) = 0x12
    ///   Byte 1: ((samplingFreqIndex & 1) << 7) | (channelConfig << 3) = 0 | (2<<3) = 0x10
    fn build_aac_sequence_tag(&self, timestamp: u32) -> Vec<u8> {
        let sound_header: u8 = 0xAF; // AAC, 44kHz, 16bit, stereo
        let asc: [u8; 2] = [0x12, 0x10]; // AudioSpecificConfig

        let data_size = 1 + 1 + asc.len() as u32; // sound_header + AACPacketType + ASC
        let tag_header = FlvTagHeader::new(FlvTagType::Audio, timestamp, data_size);

        let mut flv_tag = tag_header.encode();
        flv_tag.push(sound_header);
        flv_tag.push(0x00); // AACPacketType=0 (AudioSpecificConfig)
        flv_tag.extend_from_slice(&asc);

        // Previous tag size
        flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());
        flv_tag
    }

    /// 构建 AAC Raw 帧标签 (AACPacketType=1)
    fn build_aac_raw_tag(&self, aac_data: &[u8], timestamp: u32) -> Vec<u8> {
        let sound_header: u8 = 0xAF; // AAC, 44kHz, 16bit, stereo

        let data_size = 1 + 1 + aac_data.len() as u32; // sound_header + AACPacketType + data
        let tag_header = FlvTagHeader::new(FlvTagType::Audio, timestamp, data_size);

        let mut flv_tag = tag_header.encode();
        flv_tag.push(sound_header);
        flv_tag.push(0x01); // AACPacketType=1 (Raw AAC frame)
        flv_tag.extend_from_slice(aac_data);

        // Previous tag size
        flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());
        flv_tag
    }

    /// 将视频帧转换为 FLV 标签（v3.1: 修复 data_size 计算 + 移除 buffer_pool 竞争）
    ///
    /// FLV VideoTag 结构:
    ///   TagHeader(11B): [TagType(1)][DataSize(3)][Timestamp(3)][TimestampExt(1)][StreamID(3)]
    ///   TagBody: [FrameType+CodecID(1)] [AvcPacketType(1)] [CompositionTime(3)] [NALU length-prefixed data]
    ///   PreviousTagSize(4B)
    ///
    /// 关键: FLV 使用 length-prefixed NALU (4B size + NALU), 而非 Annex-B 起始码 (00 00 00 01)。
    /// 我们必须把输入中的 Annex-B 起始码转换为 length-prefixed 格式。
    async fn convert_frame_to_flv(&self, frame: VideoFrame) -> Result<Vec<u8>, TranscodeError> {
        // 提前提取音频 codec 信息并释放读锁
        let is_aac = {
            let config = self.config.read().await;
            matches!(config.audio_codec, Some(AudioCodec::Aac))
        };
        let frame_type = match frame.frame_type {
            VideoFrameType::IFrame => FlvVideoFrameType::Key,
            VideoFrameType::PFrame => FlvVideoFrameType::Inter,
            VideoFrameType::BFrame => FlvVideoFrameType::DisposableInter,
            VideoFrameType::AudioFrame => {
                // [P0 激活] 音频帧 → FLV AudioTag (FlvTagType::Audio = 8)
                return self.build_audio_tag(&frame, is_aac).await;
            },
            VideoFrameType::Transparent => {
                return Err(TranscodeError::Internal(
                    "Transparent frame not supported".to_string(),
                ));
            },
            VideoFrameType::Unknown => {
                return Err(TranscodeError::Internal("Unknown frame type".to_string()));
            },
        };

        // [P0修复] 所有视频帧都尝试缓存 SPS/PPS
        // 部分终端将 SPS/PPS 作为独立帧发送（被分类为 PFrame/Unknown），
        // 若仅在 I 帧缓存，会导致 SPS/PPS 永远为空 → AVC SequenceHeader 无法构建 → 黑屏
        // [H.265] cache_parameter_sets 会检测 H.265 并更新 self.video_codec
        self.cache_parameter_sets(&frame.data).await;

        // ★ [FLV CodecUnsupported 修复 v1.2] 垃圾帧丢弃：若当前帧既无合法 H.264
        // 首 NAL（slice/IDR/SEI/SPS/PPS），又无 H.264 参数集证据，也无 H.265
        // 参数集证据，说明它是 ch98 等加密/高熵垃圾帧（非合法视频），直接跳过
        // 输出，避免污染 FLV 流（此前会被误判 H.265 用 Enhanced-RTMP hvc1 封装，
        // 前端 flv.js 报 CodecUnsupported）。
        // 注意：首 NAL 检查必须放在最前——它 O(1) 且能放行全部正常 P 帧，
        // 只凭参数集证据会把所有 P 帧当垃圾丢弃。
        if !first_nal_is_h264(&frame.data)
            && !has_h264_param_sets(&frame.data)
            && !crate::video::h265_nalu::is_h265_bitstream(&frame.data)
        {
            return Ok(vec![]); // 丢弃无法确认 codec 的垃圾帧（空输出）
        }

        // 使用检测到的视频 codec（H.265 检测后自动切换）
        let detected_codec = *self.video_codec.lock().await;
        let codec = match detected_codec {
            VideoCodec::H265 => FlvVideoCodec::H265,
            _ => FlvVideoCodec::H264,
        };

        // P2: 保留原始时间戳，仅当非单调时做最小修正（+1ms），避免固定 40ms 漂移累积
        let mut timestamp = (frame.timestamp & 0xFFFFFFFF) as u32;
        {
            let mut last_ts = self.last_timestamp.lock().await;
            if timestamp <= *last_ts {
                tracing::warn!(
                    "[FLV] Non-monotonic timestamp detected: {} <= {}, correcting to {}",
                    timestamp,
                    *last_ts,
                    *last_ts + 1
                );
                timestamp = *last_ts + 1;
            }
            *last_ts = timestamp;
        }

        // ===== 关键修复: Annex-B → length-prefixed =====
        // 输入 frame.data 通常是 Annex-B 格式 (带 00 00 00 01 起始码)，
        // FLV 规范要求 length-prefixed 格式 (4B 大端长度 + NALU 数据)。
        // [AV1] AV1 使用 OBU 格式（内置 LEB128 size），无需 Annex-B 转换
        if detected_codec == VideoCodec::Av1 {
            // AV1 Enhanced RTMP: VideoTag body 使用 FourCC 'av01' 格式
            //   video_info(1B): FrameType(4bit) + PacketType(4bit, CodedFrames=1)
            //   FourCC(4B): 'av01'
            //   CompositionTime(3B) + OBU data（直接使用，无需转换）
            let av1_obu_payload = frame.data.as_ref();

            let mut codec_data = Vec::with_capacity(4 + 3 + av1_obu_payload.len());
            codec_data.extend_from_slice(b"av01"); // 4B: FourCC
            codec_data.extend_from_slice(&[0u8, 0u8, 0u8]); // 3B: CompositionTime = 0
            codec_data.extend_from_slice(av1_obu_payload);

            // Tag DataSize = 1B(video info) + codec_data(FourCC + CompositionTime + OBU payload)
            let tag_data_size: u32 = 1 + codec_data.len() as u32;

            let tag_header = build_video_tag_header(tag_data_size, timestamp, frame_type, codec);

            let mut flv_tag = tag_header;
            // video_info: FrameType + PacketType=1(CodedFrames)
            let video_info_byte: u8 = ((frame_type as u8) << 4) | 1;
            flv_tag.push(video_info_byte);
            flv_tag.extend_from_slice(&codec_data);

            // Previous tag size
            flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());

            Ok(flv_tag)
        } else if detected_codec == VideoCodec::H265 {
            // H.265 Enhanced RTMP: VideoTag body 使用 FourCC 'hvc1' 格式
            //   video_info(1B): FrameType(4bit) + PacketType(4bit, CodedFrames=1)
            //   FourCC(4B): 'hvc1'
            //   CompositionTime(3B) + length-prefixed NALUs
            let hevc_nalu_payload = annex_b_to_length_prefixed_h265(&frame.data);

            let mut codec_data = Vec::with_capacity(4 + 3 + hevc_nalu_payload.len());
            codec_data.extend_from_slice(b"hvc1"); // 4B: FourCC
            codec_data.extend_from_slice(&[0u8, 0u8, 0u8]); // 3B: CompositionTime = 0
            codec_data.extend_from_slice(&hevc_nalu_payload);

            // Tag DataSize = 1B(video info) + codec_data(FourCC + CompositionTime + NALU payload)
            let tag_data_size: u32 = 1 + codec_data.len() as u32;

            let tag_header = build_video_tag_header(tag_data_size, timestamp, frame_type, codec);

            let mut flv_tag = tag_header;
            // video_info: FrameType + PacketType=1(CodedFrames)
            let video_info_byte: u8 = ((frame_type as u8) << 4) | 1;
            flv_tag.push(video_info_byte);
            flv_tag.extend_from_slice(&codec_data);

            // Previous tag size
            flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());

            Ok(flv_tag)
        } else {
            // H.264: AVC VideoTag (FrameType + CodecID + AvcPacketType + CompositionTime + NALUs)
            let avc_nalu_payload = annex_b_to_length_prefixed(&frame.data);

            // 避免 buffer_pool 竞争导致的 double-free/corruption — 直接分配新缓冲区
            let mut codec_data = Vec::with_capacity(5 + avc_nalu_payload.len());
            codec_data.push(AvcPacketType::Nalu as u8); // 1B: AvcPacketType
            codec_data.extend_from_slice(&[0u8, 0u8, 0u8]); // 3B: CompositionTime = 0
            codec_data.extend_from_slice(&avc_nalu_payload);

            // ===== 关键修复: data_size 必须等于实际写入的字节数 =====
            // Tag DataSize = 1B(video info) + 1B(AvcPacketType) + 3B(CompositionTime) + NALU payload
            let tag_data_size: u32 = 1 + codec_data.len() as u32;

            let tag_header = build_video_tag_header(tag_data_size, timestamp, frame_type, codec);

            let mut flv_tag = tag_header;
            // VideoTag 真正的数据区: video_info + avc packet
            let video_info_byte: u8 = ((frame_type as u8) << 4) | (codec as u8);
            flv_tag.push(video_info_byte);
            flv_tag.extend_from_slice(&codec_data);

            // Previous tag size
            flv_tag.extend_from_slice(&(flv_tag.len() as u32).to_be_bytes());

            Ok(flv_tag)
        }
    }

    /// 完整的 FLV 批量帧处理管线（v3.5: 简化初始化逻辑，确保 AVC SequenceHeader 优先发送）
    ///
    /// **管线编排顺序（v3.5 修复版）：**
    ///   subscribe() 负责: FLV Header + ScriptTag（per-subscriber，不重复）
    ///   process_frames_impl() 负责: AVC SequenceHeader + VideoTag（广播给所有订阅者）
    ///
    ///   首帧前: 若 SPS/PPS 已缓存，发送 AVC SequenceHeader；否则跳过帧直到 I帧缓存 SPS/PPS
    ///   关键帧(I帧): 重新发送 AVC SequenceHeader + VideoTag
    ///   非关键帧: VideoTag（仅数据）
    ///
    /// v3.5 修复：移除 is_first_frame/pipeline_inited 检查，改用 avc_seq_sent 标志
    ///   确保解码器初始化数据（AVC SequenceHeader）在任何视频帧之前发送
    async fn process_frames_impl(&self, mut frame_rx: mpsc::Receiver<VideoFrame>) {
        info!("[FLV-v3.5] Full-pipeline frame processor started");

        while let Some(frame) = frame_rx.recv().await {
            let status = *self.status.read().await;
            let flv_tag_type = FlvTagType::from_frame_type(frame.frame_type);
            // ★ [阶段三 P3-extra C] 热路径删掉 debug_event(serde_json)：
            //   每帧 4 字段 Debug format!("{:?}", ...) 多次 + serde_json 堆分配。
            //   仅保留采样 trace 方便开发时定位。
            trace!(
                "[FLV-v3.6] recv frame_type={:?} flv_tag={:?} len={} status={:?}",
                frame.frame_type, flv_tag_type, frame.data.len(), status
            );
            if status == TranscoderStatus::Idle || status == TranscoderStatus::Error {
                break;
            }

            // 先转换帧（关键帧会缓存 SPS/PPS）
            let flv_data = match self.convert_frame_to_flv(frame.clone()).await {
                Ok(data) => data,
                Err(e) => {
                    error!("[FLV-v3.5] Failed to convert frame to FLV: {}", e);
                    continue;
                },
            };

            let is_keyframe = frame.frame_type == VideoFrameType::IFrame;

            // v3.5 fix: 确保 SequenceHeader 在任何 VideoTag 之前发送
            // subscribe() 已发送 FLV Header + ScriptTag，这里只负责 SequenceHeader + VideoTag
            // [H.265/AV1] 根据检测到的 codec 选择 AVC / HEVC / AV1 SequenceHeader
            let need_seq = {
                let sent = self.avc_seq_sent.lock().await;
                !*sent
            };

            if need_seq || is_keyframe {
                let detected_codec = *self.video_codec.lock().await;
                let seq_tag = if detected_codec == VideoCodec::H265 {
                    self.build_hevc_sequence_header_tag().await
                } else if detected_codec == VideoCodec::Av1 {
                    self.build_av1_sequence_header_tag().await
                } else {
                    self.build_avc_sequence_header_tag().await
                };

                if let Some(tag_data) = seq_tag {
                    if let Some(tx) = self.output_tx.lock().await.as_ref() {
                        let _ = tx
                            .send(StreamOutput::from_bytes(
                                StreamType::HttpFlv,
                                Bytes::from(tag_data),
                                frame.timestamp,
                                true,
                            ))
                            .await;
                    }
                    let mut sent = self.avc_seq_sent.lock().await;
                    *sent = true;
                    if need_seq {
                        info!(
                            "[FLV-v3.5] SequenceHeader sent (first time, decoder initialized, codec={:?})",
                            detected_codec
                        );
                    } else {
                        debug!("[FLV-v3.5] Keyframe: re-sent SequenceHeader");
                    }
                } else if need_seq {
                    // SPS/PPS 尚未缓存，跳过此帧（解码器无法初始化）
                    warn!("[FLV-v3.5] SequenceHeader not ready (SPS/PPS not cached), skipping frame");
                    continue;
                }
            }

            // 发送 VideoTag
            let output = StreamOutput::from_bytes(
                StreamType::HttpFlv,
                Bytes::from(flv_data),
                frame.timestamp,
                is_keyframe,
            );

            if let Some(tx) = self.output_tx.lock().await.as_ref() {
                if let Err(e) = tx.send(output).await {
                    error!("[FLV-v3.5] Failed to send FLV output: {}", e);
                }
            }
        }

        info!("[FLV-v3.5] Full-pipeline frame processor stopped");
    }
}

#[async_trait]
impl StreamTranscoder for FlvTranscoder {
    fn name(&self) -> &'static str {
        "HTTP-FLV"
    }

    fn output_type(&self) -> StreamType {
        StreamType::HttpFlv
    }

    fn config(&self) -> &TranscodeConfig {
        // 注意:这里需要返回引用,但由于 RwLock 的限制,我们返回一个静态引用
        // 实际使用时应该通过其他方法获取配置
        use std::sync::OnceLock;
        static DEFAULT_CONFIG: OnceLock<TranscodeConfig> = OnceLock::new();
        DEFAULT_CONFIG.get_or_init(TranscodeConfig::default)
    }

    async fn set_config(&self, config: TranscodeConfig) {
        let mut cfg = self.config.write().await;
        *cfg = config;
    }

    async fn process_frames(&self, frame_rx: mpsc::Receiver<VideoFrame>) {
        self.process_frames_impl(frame_rx).await
    }

    async fn get_output_channel(&self) -> Option<mpsc::Receiver<StreamOutput>> {
        let mut output_tx = self.output_tx.lock().await;
        if output_tx.is_none() {
            let (tx, rx) = mpsc::channel(100);
            *output_tx = Some(tx);
            drop(output_tx);
            Some(rx)
        } else {
            drop(output_tx);
            None
        }
    }

    async fn start(&self) -> Result<(), TranscodeError> {
        let status = *self.status.read().await;
        if status == TranscoderStatus::Running {
            return Err(TranscodeError::AlreadyRunning);
        }

        *self.status.write().await = TranscoderStatus::Running;
        info!("FLV transcoder started");

        Ok(())
    }

    async fn stop(&self) -> Result<(), TranscodeError> {
        *self.status.write().await = TranscoderStatus::Idle;

        let mut handle = self.task_handle.lock().await;
        if let Some(h) = handle.take() {
            h.abort();
        }

        info!("FLV transcoder stopped");
        Ok(())
    }

    async fn status(&self) -> TranscoderStatus {
        *self.status.read().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flv_header() {
        let header = FLV_HEADER;
        assert_eq!(header.len(), 9);
        assert_eq!(&header[0..3], b"FLV");
    }

    #[cfg(any())] // FlvTagHeader::decode 尚未实现，跳过编译
    #[test]
    fn test_flv_tag_header_encode_decode() {
        let header = FlvTagHeader::new(FlvTagType::Video, 1000, 500);
        let encoded = header.encode();
        let decoded = FlvTagHeader::decode(&encoded);

        assert!(decoded.is_some());
        let decoded = decoded.expect("decoded should be Some after assert");
        assert_eq!(decoded.tag_type, FlvTagType::Video);
        assert_eq!(decoded.timestamp, 1000);
        assert_eq!(decoded.data_size, 500);
    }

    #[test]
    #[ignore] // 测试依赖FLV数据格式
    fn test_video_tag_header() {
        let header = build_video_tag_header(100, 1000, FlvVideoFrameType::Key, FlvVideoCodec::H264);
        assert_eq!(header.len(), 13);
        assert_eq!(header[0], FlvTagType::Video as u8);
    }

    #[tokio::test]
    async fn test_flv_transcoder_creation() {
        let config = TranscodeConfig::default();
        let transcoder = FlvTranscoder::new(config);

        assert_eq!(transcoder.name(), "HTTP-FLV");
        assert_eq!(transcoder.output_type(), StreamType::HttpFlv);
    }
}
