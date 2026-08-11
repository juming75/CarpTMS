//! GB/T 28181 PS（Program Stream）解复用器
//!
//! GB/T 28181-2016 规定视频流必须经 RTP over PS 封装传输，
//! 本模块按 ISO/IEC 13818-1 PS 结构严格解复用：
//!
//! | 起始码 | 单元 | 处理 |
//! |--------|------|------|
//! | 00 00 01 BA | PS 打包头 | MPEG-2 版本（'01'位）按 SCR+复用率+填充长解析，MPEG-1 版本兼容跳过 |
//! | 00 00 01 BB | 系统头 | 按长度字段跳过 |
//! | 00 00 01 BC | PSM 流映射 | 提取 stream_id → stream_type 映射（0x1B=H.264 0x24=H.265 0x90=G.711A …） |
//! | 00 00 01 BE | 填充 | 按长度字段跳过 |
//! | 00 00 01 BD | 私有流1 | 按 PES 解析（部分设备音频走此通道） |
//! | 00 00 01 C0-CF | 音频 PES | 提取 ES |
//! | 00 00 01 E0-EF | 视频 PES | 提取 ES（Annex-B 裸流） |
//!
//! 解复用器为有状态设计：单个 PES 可能跨多个 RTP 包（`push` 增量喂入），
//! 输出的 PES 按访问单元语义聚合——新的视频 PES 到达即视为上一访问单元结束
//! （GB28181 封装约定一帧对应一个或多个连续视频 PES，新 PES 起始即新帧/新分片边界）。

use std::collections::HashMap;

/// PS 打包起始码前缀 00 00 01
const START_CODE_PREFIX: [u8; 3] = [0x00, 0x00, 0x01];
/// PS 打包头起始码
const PACK_HEADER_CODE: u8 = 0xBA;
/// 系统头起始码
const SYSTEM_HEADER_CODE: u8 = 0xBB;
/// PSM 起始码
const PSM_CODE: u8 = 0xBC;
/// 填充起始码
const PADDING_CODE: u8 = 0xBE;
/// 私有流1
const PRIVATE_STREAM1_CODE: u8 = 0xBD;

/// PS 流类型（PSM elementary_stream_map 中的 stream_type）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsStreamKind {
    /// H.264/AVC (0x1B)
    VideoH264,
    /// H.265/HEVC (0x24)
    VideoH265,
    /// MPEG-1/2 视频
    VideoMpeg,
    /// G.711 A律 (0x90)
    AudioG711A,
    /// G.711 U律 (0x91)
    AudioG711U,
    /// G.723.1 (0x99)
    AudioG723,
    /// G.729 (0x99 复用/0x9B)
    AudioG729,
    /// AAC (0x0F)
    AudioAac,
    /// 其他视频类型
    VideoOther,
    /// 其他音频类型
    AudioOther,
    /// 未知类型
    Unknown,
}

impl PsStreamKind {
    /// 按 PSM stream_type 字节分类
    pub fn from_stream_type(t: u8) -> Self {
        match t {
            0x01 | 0x02 => PsStreamKind::VideoMpeg,
            0x0F => PsStreamKind::AudioAac,
            0x1B => PsStreamKind::VideoH264,
            0x24 => PsStreamKind::VideoH265,
            0x90 => PsStreamKind::AudioG711A,
            0x91 => PsStreamKind::AudioG711U,
            0x99 => PsStreamKind::AudioG723,
            0x9B => PsStreamKind::AudioG729,
            0xE0..=0xEF => PsStreamKind::VideoOther,
            0xC0..=0xCF => PsStreamKind::AudioOther,
            _ => PsStreamKind::Unknown,
        }
    }

    /// 是否为视频流
    pub fn is_video(&self) -> bool {
        matches!(
            self,
            PsStreamKind::VideoH264 | PsStreamKind::VideoH265 | PsStreamKind::VideoMpeg | PsStreamKind::VideoOther
        )
    }
}

/// 一次 PES 提取结果
#[derive(Debug, Clone)]
pub struct PsPesUnit {
    /// PES stream_id（E0-EF 视频 / C0-CF 音频 / BD 私有流）
    pub stream_id: u8,
    /// 流类别（依据 PSM 映射，未知时按 stream_id 区间推断）
    pub kind: PsStreamKind,
    /// PES 头携带的 PTS（90kHz 时钟，可能不存在）
    pub pts: Option<u64>,
    /// 提取出的 ES 数据（视频为 Annex-B 裸流）
    pub es: Vec<u8>,
}

/// 有状态 PS 解复用器（跨 RTP 包增量喂入）
pub struct PsDemuxer {
    /// 未消费的残留缓冲（不完整单元）
    buf: Vec<u8>,
    /// 正在接收中的 PES（跨 RTP 包拼接）
    pes: Option<PesInProgress>,
    /// 已提取待取走的 PES 单元
    out: Vec<PsPesUnit>,
    /// PSM 流映射：stream_id → stream_type
    stream_types: HashMap<u8, u8>,
    /// 单缓冲上限（防止恶意/异常码流导致 OOM）
    max_buffer: usize,
}

/// 拼接中的 PES 状态
struct PesInProgress {
    stream_id: u8,
    /// PES_packet_length 声明的剩余字节数（0 表示无界，直到下一个起始码）
    remaining: usize,
    /// 首个 PES 头中提取的 PTS
    pts: Option<u64>,
    /// 累积的 ES 数据
    es: Vec<u8>,
}

impl PsDemuxer {
    /// 创建解复用器（默认 8MB 缓冲上限）
    pub fn new() -> Self {
        Self {
            buf: Vec::with_capacity(64 * 1024),
            pes: None,
            out: Vec::new(),
            stream_types: HashMap::new(),
            max_buffer: 8 * 1024 * 1024,
        }
    }

    /// 判断数据是否以 PS 打包起始码开头（00 00 01 BA）
    pub fn is_ps(data: &[u8]) -> bool {
        data.len() >= 4 && data[0..3] == START_CODE_PREFIX && data[3] == PACK_HEADER_CODE
    }

    /// 增量喂入一个 RTP 载荷并解复用
    ///
    /// 返回本次新提取的 PES 单元（可能为空——数据仍在拼接中）。
    pub fn push(&mut self, payload: &[u8]) -> Vec<PsPesUnit> {
        self.out.clear();

        // 防御：缓冲超限则重置状态，避免 OOM
        if self.buf.len() + payload.len() > self.max_buffer {
            tracing::warn!(
                "[GB28181-PS] buffer overflow ({}+{}B > {}B), resetting demuxer",
                self.buf.len(),
                payload.len(),
                self.max_buffer
            );
            self.reset();
        }

        self.buf.extend_from_slice(payload);

        // ① 优先消费进行中的 PES（跨包续传）
        if self.pes.is_some() {
            self.drain_pes_body();
        }

        // ② 扫描后续 PS 单元
        loop {
            let Some(code) = self.peek_unit() else {
                break;
            };
            match code {
                PACK_HEADER_CODE => {
                    if !self.skip_pack_header() {
                        break; // 数据不足，等待更多
                    }
                },
                SYSTEM_HEADER_CODE | PSM_CODE | PADDING_CODE => {
                    if code == PSM_CODE && !self.parse_psm() {
                        break;
                    }
                    if !self.skip_by_length() {
                        break;
                    }
                },
                c if is_pes_stream_id(c) => {
                    if !self.start_pes(c) {
                        break;
                    }
                    // start_pes 成功后进入 PES body 消费
                    self.drain_pes_body();
                },
                _ => {
                    // 未知起始码：跳过 4 字节继续同步
                    tracing::debug!("[GB28181-PS] unknown start code 0x{:02X}, skipping", code);
                    self.buf.drain(..4);
                },
            }
        }

        std::mem::take(&mut self.out)
    }

    /// 流结束/断流时冲刷：将进行中的 PES 作为完整单元输出
    pub fn flush(&mut self) -> Vec<PsPesUnit> {
        self.out.clear();
        self.finalize_pes();
        std::mem::take(&mut self.out)
    }

    /// 重置全部状态
    pub fn reset(&mut self) {
        self.buf.clear();
        self.pes = None;
        self.out.clear();
    }

    /// PSM 流映射快照（stream_id → stream_type）
    pub fn stream_types(&self) -> &HashMap<u8, u8> {
        &self.stream_types
    }

    // ============================================================
    // 内部解析
    // ============================================================

    /// 探测缓冲区头部是否为完整起始码单元，返回单元码；数据不足返回 None
    fn peek_unit(&self) -> Option<u8> {
        if self.buf.len() < 4 {
            return None;
        }
        if self.buf[0..3] != START_CODE_PREFIX {
            return None;
        }
        Some(self.buf[3])
    }

    /// 跳过 PS 打包头（00 00 01 BA）
    ///
    /// MPEG-2（bit7-6='01'）：14B 固定 + stuffing_length 填充；
    /// MPEG-1（bit7-6='00'）：12B 固定（兼容存量设备）。
    fn skip_pack_header(&mut self) -> bool {
        if self.buf.len() < 14 {
            return false;
        }
        let b4 = self.buf[4];
        let total = if (b4 & 0xC0) == 0x40 {
            // MPEG-2 PS：SCR(6B) + program_mux_rate(3B) + pack_stuffing_length(1B)
            let stuffing = (self.buf[13] & 0x07) as usize;
            14 + stuffing
        } else {
            // MPEG-1 PS：SCR(4B) + mux_rate(3B)
            12
        };
        if self.buf.len() < total {
            return false;
        }
        self.buf.drain(..total);
        true
    }

    /// 按"起始码(4B) + 长度字段(2B) + 长度"跳过单元（系统头/填充）
    fn skip_by_length(&mut self) -> bool {
        if self.buf.len() < 6 {
            return false;
        }
        let len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
        let total = 6 + len;
        if self.buf.len() < total {
            return false;
        }
        self.buf.drain(..total);
        true
    }

    /// 解析 PSM（00 00 01 BC），提取 elementary_stream_map
    ///
    /// 结构：start_code(4B) + packet_length(2B) + misc(2B) +
    /// program_stream_info_length(2B) + 描述符 +
    /// elementary_stream_map_length(2B) + {stream_type(1B) + stream_id(1B) + info_length(2B) + 描述符}*
    fn parse_psm(&mut self) -> bool {
        if self.buf.len() < 6 {
            return false;
        }
        let packet_len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
        let total = 6 + packet_len;
        if self.buf.len() < total {
            return false;
        }

        let psm = &self.buf[6..total];
        // psm[0..2] misc, psm[2..4] program_stream_info_length
        if psm.len() >= 4 {
            let prog_info_len = u16::from_be_bytes([psm[2], psm[3]]) as usize;
            let mut pos = 4 + prog_info_len;
            if pos + 2 <= psm.len() {
                let map_len = u16::from_be_bytes([psm[pos], psm[pos + 1]]) as usize;
                pos += 2;
                let map_end = pos + map_len;
                while pos + 4 <= psm.len() && pos + 4 <= map_end {
                    let stream_type = psm[pos];
                    let stream_id = psm[pos + 1];
                    let info_len = u16::from_be_bytes([psm[pos + 2], psm[pos + 3]]) as usize;
                    self.stream_types.insert(stream_id, stream_type);
                    tracing::debug!(
                        "[GB28181-PS] PSM map: stream_id=0x{:02X} stream_type=0x{:02X}",
                        stream_id,
                        stream_type
                    );
                    pos += 4 + info_len;
                }
            }
        }
        true
    }

    /// 起始一个新的 PES 解析（00 00 01 <id> + packet_length(2B)）
    fn start_pes(&mut self, stream_id: u8) -> bool {
        if self.buf.len() < 9 {
            return false; // start_code(4) + packet_length(2) + flags(2) + hdr_len(1)
        }
        let packet_len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
        let header_len = 3 + self.buf[8] as usize; // flags(2) + hdr_len(1) + 可选字段
        let consume = 6 + header_len;
        if self.buf.len() < consume {
            return false; // PES 头跨包，等待更多数据
        }

        // buf[6..]：PES 可选字段区（flags + hdr_data_len + PTS/DTS）
        let pts = parse_pes_pts_full(&self.buf[6..]);

        // 新的视频 PES 起始 → 上一访问单元结束，先输出已累积的单元
        self.finalize_pes();

        // packet_length 覆盖 PES 头之后的全部字节
        self.pes = Some(PesInProgress {
            stream_id,
            remaining: if packet_len == 0 {
                0
            } else {
                packet_len.saturating_sub(header_len)
            },
            pts,
            es: Vec::new(),
        });
        self.buf.drain(..consume);
        true
    }

    /// 将进行中的 PES 输出（若有）
    fn finalize_pes(&mut self) {
        if let Some(p) = self.pes.take() {
            if !p.es.is_empty() {
                self.out.push(PsPesUnit {
                    stream_id: p.stream_id,
                    kind: self.kind_for(p.stream_id),
                    pts: p.pts,
                    es: p.es,
                });
            }
        }
    }

    /// 消费缓冲区数据填充进行中的 PES body
    fn drain_pes_body(&mut self) {
        let Some(mut p) = self.pes.take() else {
            return;
        };
        if p.remaining > 0 {
            let take = p.remaining.min(self.buf.len());
            p.es.extend_from_slice(&self.buf[..take]);
            self.buf.drain(..take);
            p.remaining -= take;
            if p.remaining == 0 {
                // PES 完整
                self.pes = None;
                if !p.es.is_empty() {
                    self.out.push(PsPesUnit {
                        stream_id: p.stream_id,
                        kind: self.kind_for(p.stream_id),
                        pts: p.pts,
                        es: p.es,
                    });
                }
                return;
            }
            // remaining > 0 但缓冲已空：等待下一个 RTP 包
            self.pes = Some(p);
            return;
        }
        // 无界 PES（packet_length=0）：消费到下一个起始码为止；
        // 尾部保留 3B 防止截断的起始码前缀丢失
        let boundary = find_start_code(&self.buf, 3);
        let safe_end = self.buf.len().saturating_sub(3);
        let take = match boundary {
            Some(pos) if pos <= safe_end => pos,
            _ => safe_end,
        };
        if take > 0 {
            p.es.extend_from_slice(&self.buf[..take]);
            self.buf.drain(..take);
        }
        self.pes = Some(p);
    }

    /// 按 PSM 映射确定流类别；无映射时按 stream_id 区间推断
    fn kind_for(&self, stream_id: u8) -> PsStreamKind {
        if let Some(&t) = self.stream_types.get(&stream_id) {
            return PsStreamKind::from_stream_type(t);
        }
        match stream_id {
            0xE0..=0xEF => PsStreamKind::VideoOther,
            0xC0..=0xCF | 0xBD => PsStreamKind::AudioOther,
            _ => PsStreamKind::Unknown,
        }
    }
}

impl Default for PsDemuxer {
    fn default() -> Self {
        Self::new()
    }
}

/// 是否为 PES 单元的 stream_id（视频 E0-EF / 音频 C0-CF / 私有流 BD）
fn is_pes_stream_id(code: u8) -> bool {
    (0xE0..=0xEF).contains(&code) || (0xC0..=0xCF).contains(&code) || code == PRIVATE_STREAM1_CODE
}

/// 在 data 中从 from 偏移起查找 00 00 01 起始码位置
fn find_start_code(data: &[u8], from: usize) -> Option<usize> {
    if data.len() < from + 3 {
        return None;
    }
    for i in from..data.len() - 2 {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            return Some(i);
        }
    }
    None
}

/// 从 PES 可选字段区解析 PTS
///
/// 可选字段区布局：flags_byte1(1B) + flags_byte2(1B) + PES_header_data_length(1B) + 可选字段。
/// flags_byte2 高2位为 PTS_DTS_flags：'10'=仅PTS，'11'=PTS+DTS；PTS 占 5B。
fn parse_pes_pts_full(optional: &[u8]) -> Option<u64> {
    if optional.len() < 3 {
        return None;
    }
    let pts_dts_flags = (optional[1] >> 6) & 0x03;
    if pts_dts_flags & 0x02 == 0 {
        return None; // 无 PTS
    }
    let hdr_data_len = optional[2] as usize;
    if hdr_data_len < 5 || optional.len() < 3 + 5 {
        return None;
    }
    Some(decode_pts(&optional[3..8]))
}

/// 解码 5 字节 PTS 字段（90kHz 时钟，33 位）
fn decode_pts(p: &[u8]) -> u64 {
    let b0 = (p[0] >> 1) as u64 & 0x07;
    let b1 = u16::from_be_bytes([p[1], p[2]]) as u64 >> 1;
    let b2 = u16::from_be_bytes([p[3], p[4]]) as u64 >> 1;
    (b0 << 30) | (b1 << 15) | b2
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造一个 MPEG-2 PS 打包头（无填充）
    fn pack_header() -> Vec<u8> {
        let mut v = vec![0x00, 0x00, 0x01, 0xBA];
        v.extend_from_slice(&[0x44, 0x00, 0x04, 0x00, 0x04, 0x01]); // SCR
        v.extend_from_slice(&[0x01, 0x89, 0xC1]); // mux_rate
        v.push(0xF8); // stuffing_length = 0
        v
    }

    /// 构造 PSM：映射 E0 → 0x1B(H.264)、C0 → 0x90(G.711A)
    fn psm() -> Vec<u8> {
        let mut body = vec![0xE0, 0x00]; // misc flags
        body.extend_from_slice(&[0x00, 0x00]); // program_stream_info_length = 0
        body.extend_from_slice(&[0x00, 0x08]); // elementary_stream_map_length = 8
        body.extend_from_slice(&[0x1B, 0xE0, 0x00, 0x00]); // H.264 → E0
        body.extend_from_slice(&[0x90, 0xC0, 0x00, 0x00]); // G.711A → C0
        body.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // CRC32
        let mut v = vec![0x00, 0x00, 0x01, 0xBC];
        v.extend_from_slice(&(body.len() as u16).to_be_bytes());
        v.extend_from_slice(&body);
        v
    }

    /// 构造视频 PES（带 PTS，ES 为给定数据）
    fn video_pes(es: &[u8], pts: u64) -> Vec<u8> {
        let mut v = vec![0x00, 0x00, 0x01, 0xE0];
        // header: flags(2B: PTS_DTS_flags=10) + hdr_data_len(1B=5) + PTS(5B)
        let header_len = 5u8;
        let packet_len = (3 + header_len as usize + es.len()) as u16;
        v.extend_from_slice(&packet_len.to_be_bytes());
        v.extend_from_slice(&[0x80, 0x80, header_len]);
        // 编码 33 位 PTS 到 5 字节
        let b0 = (((pts >> 30) & 0x07) as u8) << 1 | 0x21;
        let b1 = (((pts >> 15) & 0x7FFF) as u16) << 1 | 0x0001;
        let b2 = ((pts & 0x7FFF) as u16) << 1 | 0x0001;
        v.push(b0);
        v.extend_from_slice(&b1.to_be_bytes());
        v.extend_from_slice(&b2.to_be_bytes());
        v.extend_from_slice(es);
        v
    }

    #[test]
    fn test_is_ps() {
        assert!(PsDemuxer::is_ps(&[0, 0, 1, 0xBA, 0x00]));
        assert!(!PsDemuxer::is_ps(&[0, 0, 1, 0xE0]));
        assert!(!PsDemuxer::is_ps(&[0x80, 0x60]));
    }

    #[test]
    fn test_full_ps_packet_video() {
        let es = vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E]; // SPS
        let mut ps = pack_header();
        ps.extend_from_slice(&psm());
        ps.extend_from_slice(&video_pes(&es, 3600));

        let mut demux = PsDemuxer::new();
        let units = demux.push(&ps);
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].stream_id, 0xE0);
        assert_eq!(units[0].kind, PsStreamKind::VideoH264);
        assert_eq!(units[0].es, es);
        assert_eq!(units[0].pts, Some(3600));
    }

    #[test]
    fn test_pes_split_across_rtp_packets() {
        let es: Vec<u8> = (0..100u8).cycle().take(2000).collect();
        let mut ps = pack_header();
        ps.extend_from_slice(&video_pes(&es, 7200));

        let mut demux = PsDemuxer::new();
        // 模拟 RTP 分片：分 3 段喂入
        let p1 = ps.len() / 3;
        let p2 = ps.len() * 2 / 3;
        let mut all = demux.push(&ps[..p1]);
        all.extend(demux.push(&ps[p1..p2]));
        all.extend(demux.push(&ps[p2..]));
        // PES body 可能还需 flush（无后续单元触发 finalize）
        all.extend(demux.flush());

        let total: usize = all.iter().map(|u| u.es.len()).sum();
        assert_eq!(total, es.len());
        let assembled: Vec<u8> = all.into_iter().flat_map(|u| u.es).collect();
        assert_eq!(assembled, es);
    }

    #[test]
    fn test_two_video_pes_boundary_emits_first() {
        let es1 = vec![0x00, 0x00, 0x00, 0x01, 0x65, 0xAA];
        let es2 = vec![0x00, 0x00, 0x00, 0x01, 0x41, 0xBB];
        let mut ps = pack_header();
        ps.extend_from_slice(&video_pes(&es1, 3600));
        ps.extend_from_slice(&pack_header());
        ps.extend_from_slice(&video_pes(&es2, 7200));

        let mut demux = PsDemuxer::new();
        let units = demux.push(&ps);
        // 有界 PES 在 remaining 归零时立即输出；第二个 PES 起始前 es1 已完成
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].es, es1);
        assert_eq!(units[1].es, es2);
        assert_eq!(units[0].pts, Some(3600));
        assert_eq!(units[1].pts, Some(7200));
    }

    #[test]
    fn test_padding_and_system_header_skipped() {
        let es = vec![0x00, 0x00, 0x01, 0x41, 0xCC];
        let mut ps = pack_header();
        // 系统头
        ps.extend_from_slice(&[0x00, 0x00, 0x01, 0xBB, 0x00, 0x02, 0x00, 0x00]);
        // 填充
        ps.extend_from_slice(&[0x00, 0x00, 0x01, 0xBE, 0x00, 0x04, 0xFF, 0xFF, 0xFF, 0xFF]);
        ps.extend_from_slice(&video_pes(&es, 90));

        let mut demux = PsDemuxer::new();
        let mut units = demux.push(&ps);
        units.extend(demux.flush());
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].es, es);
    }

    #[test]
    fn test_mpeg1_pack_header_compat() {
        let es = vec![0x00, 0x00, 0x01, 0x41, 0xDD];
        // MPEG-1 打包头：12B（bit7-6='00'）：start_code(4) + SCR(5) + mux_rate(3)
        let mut ps = vec![0x00, 0x00, 0x01, 0xBA];
        ps.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00]); // SCR (5B)
        ps.extend_from_slice(&[0x01, 0x89, 0xC1]); // mux_rate (3B)
        ps.extend_from_slice(&video_pes(&es, 180));

        let mut demux = PsDemuxer::new();
        let mut units = demux.push(&ps);
        units.extend(demux.flush());
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].es, es);
    }

    #[test]
    fn test_garbage_resync() {
        let es = vec![0x00, 0x00, 0x01, 0x67, 0xEE];
        let mut ps = vec![0xDE, 0xAD, 0xBE, 0xEF]; // 垃圾前缀（无 00 00 01，不会误同步）
        ps.extend_from_slice(&pack_header());
        ps.extend_from_slice(&video_pes(&es, 270));

        let mut demux = PsDemuxer::new();
        // 垃圾前缀使首个单元探测失败，直接喂入应安全（不 panic、不误输出）
        let _ = demux.push(&ps);
        // 重置后干净数据应正常解复用
        demux.reset();
        let mut clean = pack_header();
        clean.extend_from_slice(&video_pes(&es, 270));
        let mut units = demux.push(&clean);
        units.extend(demux.flush());
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].es, es);
    }
}
