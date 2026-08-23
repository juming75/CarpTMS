/**
 * mp4Muxer.ts —— ISO/IEC 14496-12 fMP4 封装器
 *
 * 职责：
 *   1. 构建 fMP4 init segment（ftyp + moov）—— 给 MSE SourceBuffer 喂入
 *   2. 构建 fMP4 media segment（styp + moof + mdat）—— 每帧调用
 *
 * 设计：
 *   - 纯函数，无 DOM 依赖，可在 Node/jsdom 单测
 *   - 字节格式锁死 golden test（见 mp4Muxer.golden.test.ts）
 *   - 命名常量 + ISO 14496-12 节引用，避免散落魔数
 *
 * 双路径共享：当前 xiaoyuPlayer (MSE) 路径使用；Phase 1 录像下载 / 120 路方案 B 未来也可复用。
 *
 * 根因笔记（2026-08-22 MSE 黑屏修复）：
 *   trun flags 必须是 0x000305（data_offset + first_sample_flags + sample_duration + sample_size），
 *   若缺 duration/size 位 → Chrome 用 trex default_sample_size=0 → 无法解码。
 *   data_offset 必须是 moof 长度 + 8（mdat 头），不能差 16B。
 */

/* eslint-disable no-bitwise */

// ============================================================================
// 命名常量（带 ISO/IEC 14496-12 节引用）
// ============================================================================

/** ISO/IEC 14496-12 8.1.1 Box 结构 */
export const BOX_HEADER_SIZE = 8
/** FullBox = Box + 4 字节 version+flags */
export const FULLBOX_HEADER_SIZE = 12

/** ISO/IEC 14496-12 4.3 FileTypeBox (ftyp) */
export const BRAND_ISOM = 0x69736f6d // 'isom' (BE u32)
export const BRAND_AVC1 = 0x61766331 // 'avc1'
export const FtypCompatibleBrands = [BRAND_ISOM, BRAND_AVC1] as const

/** ISO/IEC 14496-12 8.5 TrackHeaderBox (tkhd) flags */
export const TKHD_FLAGS = 0x000007 // track_enabled | track_in_movie | track_in_preview

/** ISO/IEC 14496-12 8.8.2 VideoMediaHeaderBox (vmhd) flags */
export const VMHD_FLAGS = 0x000001

/** ISO/IEC 14496-12 6.2.3 EditListBox 等固定默认 sample 值 */
export const DEFAULT_TIMESCALE = 90000 // 90 kHz（CDN/视频标准）
export const DEFAULT_SAMPLE_DURATION = 3000 // 30 fps @ 90 kHz
export const DEFAULT_TRACK_ID = 1
export const DEFAULT_WIDTH = 1920
export const DEFAULT_HEIGHT = 1080

/** ISO/IEC 14496-12 8.16.3.1 TrackFragmentHeaderBox (tfhd) flags */
export const TFHD_FLAG_DEFAULT_BASE_IS_MOOF = 0x020000

/** ISO/IEC 14496-12 8.16.3.2 TrackFragmentBaseMediaDecodeTimeBox (tfdt) version 1 = u64 */
export const TFDT_VERSION = 1

/** ISO/IEC 14496-12 8.16.3.3 TrackRunBox (trun) flags
 *  data_offset_present(0x1) | first_sample_flags_present(0x4) | sample_duration_present(0x100) | sample_size_present(0x200)
 *  缺一不可：缺 sample_duration/sample_size → Chrome 用 trex default_sample_size=0 → 无法解码 */
export const TRUN_FLAGS = 0x000305

/** ISO/IEC 14496-12 8.16.3.3 sample_flags (u32) 关键位
 *  sample_depends_on 占据 bit[25:24]：2=IDR(独立可解码)，1=P(依赖前序) */
export const SAMPLE_FLAG_KEY = 0x02000000
export const SAMPLE_FLAG_P = 0x01000000

/** sampleDuration 钳位（90kHz tick）
 *  MIN=300 → 上限 ~300 fps；MAX=10000 → 下限 9 fps（异常慢） */
export const SAMPLE_DURATION_MIN = 300
export const SAMPLE_DURATION_MAX = 10000
/** 无 PTS 时的 wall clock fallback 最小值（避免首帧 0 时长） */
export const SAMPLE_DURATION_FALLBACK_MIN = 1350

/** 4 字节 length prefix (AVCC format) */
export const AVC_NAL_LENGTH_PREFIX = 4

// ============================================================================
// styp (Segment Type Box) —— 每帧重建时不变的 24B 常量
//   ISO/IEC 14496-12 8.16.2 SegmentTypeBox
//   major_brand=isom / minor_version=0x200 / compatible_brands=[isom, msdh]
// ============================================================================

const STYP_BOX_BYTES: readonly number[] = (() => {
  const out = new Uint8Array(24)
  const v = new DataView(out.buffer)
  v.setUint32(0, 24) // size
  out.set([0x73, 0x74, 0x79, 0x70], 4) // 'styp'
  out.set([0x69, 0x73, 0x6f, 0x6d], 8) // major_brand = 'isom'
  v.setUint32(12, 0x200) // minor_version
  out.set([0x69, 0x73, 0x6f, 0x6d], 16) // 'isom'
  out.set([0x6d, 0x73, 0x64, 0x68], 20) // 'msdh' (msdh = 微软平滑流兼容标识)
  return Array.from(out)
})()

/** 共享的 24B styp box 字节（不可变） */
export const STYP_BOX: Readonly<Uint8Array> = new Uint8Array(STYP_BOX_BYTES)

// ============================================================================
// 类型定义
// ============================================================================

export interface Fmp4InitParams {
  sps: Uint8Array
  pps: Uint8Array
  videoCodec?: 'avc1' | 'hvc1'
  timescale?: number
  duration?: number
  defaultSampleDuration?: number
  width?: number
  height?: number
  includeNalHeader?: boolean
}

export interface MediaSegmentParams {
  /** mfhd sequence_number（每帧自增） */
  seq: number
  /** 已经过 stripStartCode 的 NAL 单元（不含 start code） */
  nalBody: Uint8Array
  /** 90kHz PTS；null = 用 wall clock 兜底 */
  pts: number | null
  /** 当前帧的 performance.now() */
  wallMs: number
  /** 首帧的 performance.now()（用于 wall clock fallback 时计算 tfdt） */
  startWallMs: number
  /** 首帧 PTS（用于计算 tfdt 偏移；-1 表示未到首帧） */
  firstPts: number
  /** 上一帧 PTS（用于计算 sampleDuration；-1 表示无上一帧） */
  lastPts: number
  /** 是否关键帧（IDR）：true=0x02000000 / false=0x01000000 */
  isKey: boolean
}

export interface MediaSegmentResult {
  /** styp(24) + moof(100) + mdat(8+nalBody) 拼好的 segment，可直接 appendBuffer */
  segment: Uint8Array<ArrayBuffer>
  /** tfdt value（90kHz 偏移） */
  tfdt: number
  /** sampleDuration（90kHz tick） */
  sampleDuration: number
}

// ============================================================================
// 公共 API
// ============================================================================

/** 构建完整 fMP4 init segment（ftyp + moov）。字节格式锁死在 golden test。 */
export function buildFmp4InitSegment(params: Fmp4InitParams): Uint8Array {
  const {
    sps,
    pps,
    videoCodec = 'avc1',
    timescale = DEFAULT_TIMESCALE,
    duration = 0,
    defaultSampleDuration = DEFAULT_SAMPLE_DURATION,
    width: widthOverride,
    height: heightOverride,
  } = params

  const spsBody = stripStartCode(sps)
  const ppsBody = stripStartCode(pps)
  const [parsedW, parsedH] = parseSpsResolution(spsBody)
  const vidW = widthOverride ?? parsedW
  const vidH = heightOverride ?? parsedH

  // avcC (AVCDecoderConfigurationRecord, ISO/IEC 14496-15 5.2.4.1)
  const recordLen = 11 + spsBody.length + ppsBody.length
  const avcC = new Uint8Array(BOX_HEADER_SIZE + recordLen)
  {
    const v = new DataView(avcC.buffer)
    v.setUint32(0, BOX_HEADER_SIZE + recordLen)
    avcC.set([0x61, 0x76, 0x63, 0x43], 4) // 'avcC'
    avcC[8] = 1 // configurationVersion
    avcC[9] = spsBody[1] // AVCProfileIndication
    avcC[10] = spsBody[2] // profile_compatibility
    avcC[11] = spsBody[3] // AVCLevelIndication
    avcC[12] = 0xff // lengthSizeMinusOne = 3 → 4 字节 NAL length
    avcC[13] = 0xe1 // numOfSequenceParameterSets = 1
    v.setUint16(14, spsBody.length)
    avcC.set(spsBody, 16)
    const ppsOff = 16 + spsBody.length
    avcC[ppsOff] = 1 // numOfPictureParameterSets
    v.setUint16(ppsOff + 1, ppsBody.length)
    avcC.set(ppsBody, ppsOff + 3)
  }

  // colr (nclx, ISO/IEC 14496-12 12.1.2.1.2) — 锁死 6/6/6/0x80 防 H264 YUV 颜色空间歧义
  const COLR_SIZE = 19
  const colr = new Uint8Array(COLR_SIZE)
  {
    const v = new DataView(colr.buffer)
    v.setUint32(0, COLR_SIZE)
    colr.set([0x63, 0x6f, 0x6c, 0x72], 4) // 'colr'
    colr.set([0x6e, 0x63, 0x6c, 0x78], 8) // 'nclx'
    v.setUint16(12, 6) // colour_primaries
    v.setUint16(14, 6) // transfer_characteristics
    v.setUint16(16, 6) // matrix_coefficients
    colr[18] = 0x80 // full_range_flag | reserved
  }

  // avc1 (VisualSampleEntry, ISO/IEC 14496-12 12.1.2.1.2)
  //  width/height 在 24/26 偏移（u16 像素），不是 16.16 定点也不是 tkhd 偏移
  const VSE_PREAMBLE = 78
  const avc1Body = new Uint8Array(VSE_PREAMBLE + colr.length + avcC.length)
  {
    const v = new DataView(avc1Body.buffer)
    v.setUint16(6, 1) // data_reference_index
    v.setUint16(24, vidW) // width (u16 像素)
    v.setUint16(26, vidH) // height
    v.setUint32(28, 0x00480000) // horizres (72 dpi)
    v.setUint32(32, 0x00480000) // vertres
    v.setUint16(40, 1) // frame_count
    v.setUint16(74, 0x0018) // depth
    v.setInt16(76, -1) // pre_defined
    avc1Body.set(colr, VSE_PREAMBLE)
    avc1Body.set(avcC, VSE_PREAMBLE + colr.length)
  }
  const avc1 = boxify(videoCodec, [avc1Body])

  // ftyp (ISO/IEC 14496-12 4.3)
  const ftyp = new Uint8Array(24)
  {
    const v = new DataView(ftyp.buffer)
    v.setUint32(0, 24)
    ftyp.set([0x66, 0x74, 0x79, 0x70], 4) // 'ftyp'
    ftyp.set([0x69, 0x73, 0x6f, 0x6d], 8) // major_brand
    v.setUint32(12, 0x200) // minor_version
    ftyp.set([0x69, 0x73, 0x6f, 0x6d], 16) // compat: 'isom'
    ftyp.set([0x61, 0x76, 0x63, 0x31], 20) // compat: 'avc1'
  }

  // mvhd v0 (ISO/IEC 14496-12 8.2.2) — 96B body
  //  matrix 在 32 偏移开始；next_track_ID 在 92
  const mvhdBody = new Uint8Array(96)
  {
    const v = new DataView(mvhdBody.buffer)
    v.setUint32(8, timescale)
    v.setUint32(12, duration)
    v.setUint32(16, 0x00010000) // rate=1.0
    v.setUint16(20, 0x0100) // volume=1.0
    v.setUint32(32, 0x00010000) // matrix[0]
    v.setUint32(48, 0x00010000) // matrix[4]
    v.setUint32(64, 0x40000000) // matrix[8]
    v.setUint32(92, 2) // next_track_ID
  }
  const mvhd = fullBox('mvhd', 0, 0, mvhdBody)

  // tkhd v0 (ISO/IEC 14496-12 8.3.2) — 80B body
  const tkhdBody = new Uint8Array(80)
  {
    const v = new DataView(tkhdBody.buffer)
    v.setUint32(8, DEFAULT_TRACK_ID)
    v.setUint32(36, 0x00010000) // matrix[0]
    v.setUint32(52, 0x00010000) // matrix[4]
    v.setUint32(68, 0x40000000) // matrix[8]
    v.setUint32(72, vidW * 65536) // width (16.16 fixed point)
    v.setUint32(76, vidH * 65536) // height
  }
  const tkhd = fullBox('tkhd', 0, TKHD_FLAGS, tkhdBody)

  // mdhd v0 (ISO/IEC 14496-12 8.4.2) — 20B body
  const mdhdBody = new Uint8Array(20)
  {
    const v = new DataView(mdhdBody.buffer)
    v.setUint32(8, timescale)
    v.setUint16(16, 0x55c4) // language = 'und'
  }
  const mdhd = fullBox('mdhd', 0, 0, mdhdBody)

  // hdlr v0 (ISO/IEC 14496-12 8.4.3) — 33B body
  const hdlrBody = new Uint8Array(4 + 4 + 12 + 13)
  hdlrBody.set([0x76, 0x69, 0x64, 0x65], 4) // handler_type = 'vide'
  hdlrBody.set(new TextEncoder().encode('VideoHandler'), 20)
  const hdlr = fullBox('hdlr', 0, 0, hdlrBody)

  // vmhd v0 — 8B body
  const vmhd = fullBox('vmhd', 0, VMHD_FLAGS, new Uint8Array(8))

  // dref (含一个 self-contained 'url ' box, ISO/IEC 14496-12 8.5.2.2)
  const urlBox = new Uint8Array(12)
  {
    const v = new DataView(urlBox.buffer)
    v.setUint32(0, 12)
    urlBox.set([0x75, 0x72, 0x6c, 0x20], 4) // 'url '
    urlBox[11] = 1 // self-contained flag
  }
  const drefBody = new Uint8Array(4 + urlBox.length)
  new DataView(drefBody.buffer).setUint32(0, 1) // entry_count
  drefBody.set(urlBox, 4)
  const dinf = boxify('dinf', [fullBox('dref', 0, 0, drefBody)])

  // stbl 子盒（ISO/IEC 14496-12 8.5.1）
  const stsdBody = new Uint8Array(4 + avc1.length)
  new DataView(stsdBody.buffer).setUint32(0, 1) // entry_count
  stsdBody.set(avc1, 4)
  const stsd = fullBox('stsd', 0, 0, stsdBody)
  const stts = fullBox('stts', 0, 0, new Uint8Array(4))
  const stsc = fullBox('stsc', 0, 0, new Uint8Array(4))
  const stszBody = new Uint8Array(8)
  new DataView(stszBody.buffer).setUint32(4, 0)
  const stsz = fullBox('stsz', 0, 0, stszBody)
  const stco = fullBox('stco', 0, 0, new Uint8Array(4))
  const stbl = boxify('stbl', [stsd, stts, stsc, stsz, stco])

  // 顶层嵌套组装
  const minf = boxify('minf', [vmhd, dinf, stbl])
  const mdia = boxify('mdia', [mdhd, hdlr, minf])
  const trak = boxify('trak', [tkhd, mdia])
  const trexBody = new Uint8Array(24)
  {
    const v = new DataView(trexBody.buffer)
    v.setUint32(0, DEFAULT_TRACK_ID)
    v.setUint32(4, 1) // default_sample_description_index
    v.setUint32(8, defaultSampleDuration)
    v.setUint32(12, 0) // default_sample_size
    v.setUint32(16, 0) // default_sample_flags
  }
  const mvex = boxify('mvex', [fullBox('trex', 0, 0, trexBody)])
  const moov = boxify('moov', [mvhd, trak, mvex])

  const init = new Uint8Array(ftyp.length + moov.length)
  init.set(ftyp, 0)
  init.set(moov, ftyp.length)
  return init
}

/**
 * 构建完整 fMP4 media segment（styp + moof + mdat）。
 * 给 SourceBuffer 一次 appendBuffer 调用。
 *
 * 字节布局（固定 moof/mfhd/traf 长度，便于断言）：
 *   styp(24) + moof(100) + mdat(8 + sampleSize)
 *     moof: mfhd(16) + traf[头(8) + tfhd(16) + tfdt(20) + trun(32)] = 100
 *     traf: 8 + 16 + 20 + 32 = 76
 *   data_offset = moofLen + 8 = 108（指向 mdat 第一个 sample 的 4B length 前缀）
 *   sample_size = 4 (length prefix) + nalBody.length
 */
export function muxMediaSegment(p: MediaSegmentParams): MediaSegmentResult {
  // === 1. 长度前缀封装 NAL（AVCC 格式） ===
  const nalLen = p.nalBody.length
  const frameData = new Uint8Array(AVC_NAL_LENGTH_PREFIX + nalLen)
  new DataView(frameData.buffer).setUint32(0, nalLen)
  frameData.set(p.nalBody, AVC_NAL_LENGTH_PREFIX)

  const sampleFlags = p.isKey ? SAMPLE_FLAG_KEY : SAMPLE_FLAG_P
  const sampleSize = frameData.length

  // === 2. 计算 tfdt + sampleDuration ===
  // 有 PTS：用真实 90kHz 时戳（终端 ms → 90kHz，浏览器按真实时序消费帧）
  // 无 PTS：退化到 wall clock（兼容旧版/调试）
  let tfdtVal: number
  let sampleDuration: number
  if (p.pts != null && p.pts > 0) {
    tfdtVal = p.pts - (p.firstPts >= 0 ? p.firstPts : p.pts)
    const ptsDelta =
      p.lastPts >= 0 ? p.pts - p.lastPts : Math.max(SAMPLE_DURATION_FALLBACK_MIN, Math.round((p.wallMs - 0) * 90))
    sampleDuration = clampSampleDuration(ptsDelta)
  } else {
    sampleDuration = clampSampleDuration(
      Math.round(p.wallMs * 90),
      SAMPLE_DURATION_FALLBACK_MIN,
    )
    tfdtVal = Math.round((p.wallMs - p.startWallMs) * 90)
  }

  // === 3. 固定长度 moof (100B) 拼装 ===
  //  mfhd(16) + traf{头(8) + tfhd(16) + tfdt(20) + trun(32)} = 100
  const MOOF_LEN = 100
  const dataOffset = MOOF_LEN + 8

  const mfhd = fullBox('mfhd', 0, 0, u32(p.seq))
  const tfhd = fullBox('tfhd', 0, TFHD_FLAG_DEFAULT_BASE_IS_MOOF, u32(DEFAULT_TRACK_ID))

  // tfdt v1 = 8B u64（高 4B / 低 4B）
  const tfdtBody = new Uint8Array(8)
  {
    const v = new DataView(tfdtBody.buffer)
    v.setUint32(0, Math.floor(tfdtVal / 0x100000000))
    v.setUint32(4, tfdtVal >>> 0)
  }
  const tfdt = fullBox('tfdt', TFDT_VERSION, 0, tfdtBody)

  // trun v0 body 20B：sample_count(4) + data_offset(4) + sample_flags(4) + sample_duration(4) + sample_size(4)
  const trunBody = new Uint8Array(20)
  {
    const v = new DataView(trunBody.buffer)
    v.setUint32(0, 1) // sample_count
    v.setUint32(4, dataOffset)
    v.setUint32(8, sampleFlags)
    v.setUint32(12, sampleDuration)
    v.setUint32(16, sampleSize)
  }
  const trun = fullBox('trun', 0, TRUN_FLAGS, trunBody)

  const traf = boxify('traf', [tfhd, tfdt, trun])
  const moof = boxify('moof', [mfhd, traf])

  // === 4. mdat 拼装（AVCC 格式：4B length + NAL；sample_size 已含前缀） ===
  //  mdat 字节布局：[size(4) + 'mdat'(4)] + [length(4) + NAL(nalLen)]
  //  长度前缀大小由 init 段 avcC.lengthSizeMinusOne+1 = 4 决定（见 buildFmp4InitSegment）
  const mdatSize = BOX_HEADER_SIZE + frameData.length
  const mdat = new Uint8Array(mdatSize)
  {
    const v = new DataView(mdat.buffer)
    v.setUint32(0, mdatSize)
    mdat.set([0x6d, 0x64, 0x61, 0x74], 4) // 'mdat'
    mdat.set(frameData, BOX_HEADER_SIZE) // length-prefixed NAL（4 + nalLen）
  }

  // === 5. styp + moof + mdat 拼为单 segment ===
  const segment = new Uint8Array(STYP_BOX.length + moof.length + mdat.length)
  segment.set(STYP_BOX, 0)
  segment.set(moof, STYP_BOX.length)
  segment.set(mdat, STYP_BOX.length + moof.length)

  return { segment, tfdt: tfdtVal, sampleDuration }
}

function clampSampleDuration(raw: number, fallbackMin = SAMPLE_DURATION_MIN): number {
  return Math.max(fallbackMin, Math.min(SAMPLE_DURATION_MAX, raw))
}

function u32(n: number): Uint8Array {
  const b = new Uint8Array(4)
  new DataView(b.buffer).setUint32(0, n)
  return b
}

// ============================================================================
// 工具函数（exported for testing）
// ============================================================================

/** 写入 Box（size + type + children）。ISO/IEC 14496-12 4.2 */
export function boxify(type: string, children: Uint8Array[]): Uint8Array {
  let total = 0
  for (const c of children) total += c.length
  const result = new Uint8Array(BOX_HEADER_SIZE + total)
  const v = new DataView(result.buffer)
  v.setUint32(0, BOX_HEADER_SIZE + total)
  result.set(new TextEncoder().encode(type), 4)
  let off = BOX_HEADER_SIZE
  for (const c of children) {
    result.set(c, off)
    off += c.length
  }
  return result
}

/** 写入 FullBox（size + type + version(u8) + flags(u24) + body）。ISO/IEC 14496-12 4.2 */
export function fullBox(
  type: string,
  version: number,
  flags: number,
  body: Uint8Array,
): Uint8Array {
  const size = FULLBOX_HEADER_SIZE + body.length
  const box = new Uint8Array(size)
  const v = new DataView(box.buffer)
  v.setUint32(0, size)
  box.set(new TextEncoder().encode(type), 4)
  v.setUint8(8, version)
  box[9] = (flags >> 16) & 0xff
  box[10] = (flags >> 8) & 0xff
  box[11] = flags & 0xff
  box.set(body, 12)
  return box
}

/** 去除 H.264/H.265 NAL 起始码（0x000001 或 0x00000001） */
export function stripStartCode(nal: Uint8Array): Uint8Array {
  if (nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1) {
    return nal.slice(4)
  }
  if (nal.length >= 3 && nal[0] === 0 && nal[1] === 0 && nal[2] === 1) {
    return nal.slice(3)
  }
  return nal
}

/** 从 SPS body 解析 width x height（ISO/IEC 14496-10 7.3.2.1.1） */
export function parseSpsResolution(spsBody: Uint8Array): [number, number] {
  if (spsBody.length < 6) return [DEFAULT_WIDTH, DEFAULT_HEIGHT]
  try {
    let bitPos = 0
    const readBits = (n: number): number => {
      let val = 0
      for (let i = 0; i < n; i++) {
        const bi = Math.floor(bitPos / 8)
        const bii = 7 - (bitPos % 8)
        if (bi >= spsBody.length) {
          // 越界也推进 bitPos，避免 readUEG 死循环
          bitPos++
          val <<= 1
          continue
        }
        val = (val << 1) | ((spsBody[bi] >> bii) & 1)
        bitPos++
      }
      return val
    }
    const readUEG = (): number => {
      let leadZ = 0
      while (leadZ < 32 && readBits(1) === 0) leadZ++
      return leadZ === 0 ? 0 : (1 << leadZ) - 1 + readBits(leadZ)
    }
    const profile = spsBody[1]
    bitPos = 32
    const MAX_BIT = 1024
    readUEG() // seq_parameter_set_id
    if (bitPos > MAX_BIT) throw new Error('SPS too long')
    if ([100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134].indexOf(profile) >= 0) {
      const chroma = readUEG()
      if (chroma === 3) readBits(1)
      readUEG()
      readUEG()
      readBits(1)
      if ([100, 110, 122, 244].indexOf(profile) >= 0) {
        if (readBits(1) === 1) readUEG()
      }
    }
    readUEG() // log2_max_frame_num_minus4
    const picOrderCntType = readUEG()
    if (picOrderCntType === 0) readUEG()
    readUEG() // max_num_ref_frames
    readBits(1) // gaps_in_frame_num_value_allowed_flag
    const width = (readUEG() + 1) * 16
    const picHeight = readUEG() + 1
    readBits(1) // frame_mbs_only_flag
    let height = picHeight * 16
    if (readBits(1) === 0) height *= 2
    readBits(1) // direct_8x8_inference
    if (readBits(1) === 1) {
      readUEG()
      readUEG()
      readUEG()
      readUEG()
    }
    if (width >= 32 && height >= 32) return [width, height]
  } catch {
    /* 解析失败 */
  }
  return [DEFAULT_WIDTH, DEFAULT_HEIGHT]
}

// ============================================================================
// 调试辅助（仅开发用，不参与运行时）
// ============================================================================

/** SHA-256 十六进制 */
export async function sha256Hex(data: ArrayBuffer | Uint8Array): Promise<string> {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data)
  if (typeof globalThis !== 'undefined' && (globalThis as any).crypto?.subtle) {
    const buf = await (globalThis as any).crypto.subtle.digest('SHA-256', bytes)
    return Array.from(new Uint8Array(buf))
      .map((b) => b.toString(16).padStart(2, '0'))
      .join('')
  }
  throw new Error('crypto.subtle 不可用，无法计算 SHA-256')
}

/** Uint8Array → hex 字符串（测试用） */
export function toHex(data: Uint8Array, maxBytes = 32): string {
  const n = Math.min(data.length, maxBytes)
  let s = ''
  for (let i = 0; i < n; i++) {
    s += data[i].toString(16).padStart(2, '0')
    if (i < n - 1) s += ' '
  }
  if (data.length > maxBytes) s += ` ... (+${data.length - maxBytes}B)`
  return s
}
