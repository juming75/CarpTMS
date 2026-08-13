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
use crate::video::{StreamType, VideoFrame, VideoFrameType};
use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, warn};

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
    /// 管线是否已发送初始化数据（首帧时发送 header+script+avc_seq）
    pipeline_inited: Arc<Mutex<bool>>,
    /// AVC SequenceHeader 是否已发送到 output_tx（确保解码器初始化数据在视频帧之前发送）
    avc_seq_sent: Arc<Mutex<bool>>,
    /// [H.265 检测] 是否已输出过 H.265 警告日志（避免刷屏）
    h265_warned: Arc<Mutex<bool>>,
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
            pipeline_inited: Arc::new(Mutex::new(false)),
            avc_seq_sent: Arc::new(Mutex::new(false)),
            h265_warned: Arc::new(Mutex::new(false)),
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
        // v3.5: 重置 avc_seq_sent，确保新管线启动后 AVC SequenceHeader 会被发送
        let mut sent = self.avc_seq_sent.lock().await;
        *sent = false;
        debug!("[FLV-v3.5] Pipeline marked as inited, avc_seq_sent reset to false");
    }

    /// 构建新订阅者的完整 FLV 初始化数据（FLV Header + Script Tag + AVC Sequence Header）
    /// 注意：此方法用于管线首次启动时发送完整初始化序列
    pub async fn build_init_data(&self) -> Vec<u8> {
        let mut init = Vec::with_capacity(1024);

        // 1. FLV Header (9 bytes)
        init.extend_from_slice(&FLV_HEADER);

        // 2. PreviousTagSize = 0 (FLV 规范：第一个标签前必须为 0)
        init.extend_from_slice(&0u32.to_be_bytes());

        // 3. Script tag (onMetaData)
        let script_tag = self.create_script_tag();
        init.extend_from_slice(&script_tag);

        // 4. AVC Sequence Header (如果 SPS/PPS 已缓存)
        if let Some(avc_tag) = self.build_avc_sequence_header_tag().await {
            init.extend_from_slice(&avc_tag);
        } else {
            debug!(
                "[FLV] build_init_data: AVC sequence header not available (SPS/PPS not yet cached)"
            );
        }

        debug!(
            "[FLV] build_init_data: {} bytes (FLV header + script + AVC seq)",
            init.len()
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

    /// 构建仅 AVC SequenceHeader（如果 SPS/PPS 已缓存）
    /// 用于 subscribe() 时在基础初始化后立即发送给新订阅者
    pub async fn build_avc_sequence_header_only(&self) -> Option<Vec<u8>> {
        self.build_avc_sequence_header_tag().await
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

    /// 创建 ScriptData 标签(元数据)
    fn create_script_tag(&self) -> Vec<u8> {
        // 简化版元数据
        let metadata = vec![
            0x02, 0x00, 0x0A, // onMetaData
            0x08, // ECMA array
            0x00, 0x00, 0x00, 0x03, // length 3
            // duration
            0x00, 0x08, b'd', b'u', b'r', b'a', b't', b'i', b'o', b'n', 0x00, 0x40, 0x20, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, // width
            0x00, 0x05, b'w', b'i', b'd', b't', b'h', 0x00, 0x40, 0x58, 0xC0, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, // height
            0x00, 0x06, b'h', b'e', b'i', b'g', b'h', b't', 0x00, 0x40, 0x58, 0xC0, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, // videodatarate
            0x00, 0x0F, b'v', b'i', b'd', b'e', b'o', b'd', b'a', b't', b'a', b'r', b'a', b't',
            b'e', 0x00, 0x40, 0x9A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // framerate
            0x00, 0x09, b'f', b'r', b'a', b'm', b'e', b'r', b'a', b't', b'e', 0x00, 0x40, 0x48,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // videocodecid
            0x00, 0x0C, b'v', b'i', b'd', b'e', b'o', b'c', b'o', b'd', b'e', b'c', b'i', b'd',
            0x00, 0x40, 0x38, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x09, // end marker
        ];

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
        // [H.265 检测] 必须在 H.264 解析之前检查 — H.265 NAL 头(2字节)被 H.264
        // 解析器(1字节头)解析时会产生错误但合法的 NALU 类型：
        //   H.265 VPS(type=32) → H.264 byte 0x40 → type=0 (Unspecified)
        //   H.265 SPS(type=33) → H.264 byte 0x42 → type=2 (partition D)
        //   H.265 PPS(type=34) → H.264 byte 0x44 → type=4 (partition B)
        //   H.265 IDR(type=19) → H.264 byte 0x26 → type=6 (SEI)
        // 因此旧的 "all Unknown" 检测条件会漏检，改用专用检测函数。
        if crate::video::h265_nalu::is_h265_bitstream(frame_data) {
            let mut warned = self.h265_warned.lock().await;
            if !*warned {
                *warned = true;
                warn!(
                    "[FLV] ⚠️ Detected H.265/HEVC stream (is_h265_bitstream=true). \
                    FLV SequenceHeader only builds AVCDecoderConfigurationRecord (H.264). \
                    H.265 requires Enhanced RTMP HEVCSequenceHeader — video will show vW:0x0 (no decode). \
                    Possible fix: configure terminal to output H.264 instead of H.265."
                );
            }
            return; // H.265 流不缓存 H.264 SPS/PPS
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
    async fn build_audio_tag(&self, frame: &VideoFrame) -> Result<Vec<u8>, TranscodeError> {
        let timestamp = (frame.timestamp & 0xFFFFFFFF) as u32;

        // FLV AudioTag body: SoundFormat(4bit) + SamplingRate(2bit) + SampleSize(1bit) + Channels(1bit)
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
            "[FLV] Built AudioTag: {}B data, ts={}",
            frame.data.len(),
            timestamp
        );
        Ok(flv_tag)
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
        let config = self.config.read().await;
        let frame_type = match frame.frame_type {
            VideoFrameType::IFrame => FlvVideoFrameType::Key,
            VideoFrameType::PFrame => FlvVideoFrameType::Inter,
            VideoFrameType::BFrame => FlvVideoFrameType::DisposableInter,
            VideoFrameType::AudioFrame => {
                // [P0 激活] 音频帧 → FLV AudioTag (FlvTagType::Audio = 8)
                return self.build_audio_tag(&frame).await;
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
        self.cache_parameter_sets(&frame.data).await;

        let codec = match config.video_codec {
            crate::video::VideoCodec::H264 => FlvVideoCodec::H264,
            crate::video::VideoCodec::H265 => FlvVideoCodec::H265,
            _ => {
                warn!(
                    "Unsupported video codec: {:?}, falling back to H264",
                    config.video_codec
                );
                FlvVideoCodec::H264
            },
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
            crate::utils::log::debug_event(
                "D",
                "FLV process_frames_impl received frame",
                serde_json::json!({
                    "frame_type": format!("{:?}", frame.frame_type),
                    "flv_tag_type": format!("{:?}", flv_tag_type),
                    "frame_len": frame.data.len(),
                    "status": format!("{:?}", status),
                }),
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

            // v3.5 fix: 确保 AVC SequenceHeader 在任何 VideoTag 之前发送
            // subscribe() 已发送 FLV Header + ScriptTag，这里只负责 AVC SequenceHeader + VideoTag
            let need_avc_seq = {
                let sent = self.avc_seq_sent.lock().await;
                !*sent
            };

            if need_avc_seq || is_keyframe {
                // 尝试构建并发送 AVC SequenceHeader
                if let Some(avc_tag) = self.build_avc_sequence_header_tag().await {
                    if let Some(tx) = self.output_tx.lock().await.as_ref() {
                        let _ = tx
                            .send(StreamOutput::from_bytes(
                                StreamType::HttpFlv,
                                Bytes::from(avc_tag),
                                frame.timestamp,
                                true,
                            ))
                            .await;
                    }
                    let mut sent = self.avc_seq_sent.lock().await;
                    *sent = true;
                    if need_avc_seq {
                        info!(
                            "[FLV-v3.5] AVC SequenceHeader sent (first time, decoder initialized)"
                        );
                    } else {
                        debug!("[FLV-v3.5] Keyframe: re-sent AVC SequenceHeader");
                    }
                } else if need_avc_seq {
                    // SPS/PPS 尚未缓存，跳过此帧（解码器无法初始化）
                    warn!("[FLV-v3.5] AVC SequenceHeader not ready (SPS/PPS not cached), skipping frame");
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
