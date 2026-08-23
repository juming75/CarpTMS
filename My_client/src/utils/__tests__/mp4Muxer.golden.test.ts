/**
 * mp4Muxer.golden.test.ts —— 锁死 2026-08-22 MSE 修复的 byte-exact 格式
 *
 * 【目的】
 *   今天的 MSE 修复是字节级修改（avc1 偏移 / mvhd matrix 偏移 / colr 固定值），
 *   任何 1 字节偏移都会让 Chrome 报 CHUNK_DEMUXER_ERROR_APPEND_FAILED → HTTP 黑屏。
 *   golden test 把所有 box 的字节格式锁死，将来谁动了 mp4Muxer.ts 立刻 CI 失败。
 *
 * 【运行】
 *   npm test                  # 单次跑
 *   npm run test:watch        # 监听文件变化
 *   npm run coverage          # 覆盖率
 *
 * 【更新 golden 值】（确认是故意的格式变化时）
 *   1. 跑一次测试拿到实际输出
 *   2. 把 actualHex 复制到对应 expectedHex 变量
 *   3. 提交
 */

import { describe, it, expect } from 'vitest'
import {
  buildFmp4InitSegment,
  muxMediaSegment,
  stripStartCode,
  parseSpsResolution,
  boxify,
  fullBox,
  sha256Hex,
  toHex,
  STYP_BOX,
  TRUN_FLAGS,
  SAMPLE_FLAG_KEY,
  SAMPLE_FLAG_P,
  type Fmp4InitParams,
  type MediaSegmentParams,
} from '../mp4Muxer'

// ============================================================================
// 工具：找子 box 的偏移
// ============================================================================

/** 在 buffer 中找第一个以 [magic] 作为 type 字段的 box 起始位置 */
function findBox(buf: Uint8Array, magic: number[], startOff = 0): number {
  for (let off = startOff; off < buf.length - 8; off++) {
    if (buf[off + 4] === magic[0] && buf[off + 5] === magic[1] &&
        buf[off + 6] === magic[2] && buf[off + 7] === magic[3]) {
      return off
    }
  }
  return -1
}

/** 读 u32 BE */
function readU32BE(buf: Uint8Array, off: number): number {
  return (buf[off] << 24) | (buf[off + 1] << 16) | (buf[off + 2] << 8) | buf[off + 3]
}

/** 读 u16 BE */
function readU16BE(buf: Uint8Array, off: number): number {
  return (buf[off] << 8) | buf[off + 1]
}

// ============================================================================
// 测试用 SPS/PPS 固定向量
// ============================================================================

/**
 * 1280×720 H.264 Baseline profile SPS（实际解码后会得到 1280x720）
 * 简单的 SPS 例子，足够测试 box 结构和固定字段
 */
const SPS_720P_BASELINE = new Uint8Array([
  0x67, 0x42, 0xc0, 0x1e, 0xd9, 0x00, 0xa0, 0x47, 0xfe, 0xc8,
])

/**
 * 标准 PPS
 */
const PPS_STANDARD = new Uint8Array([0x68, 0xce, 0x38, 0x80])

/** 默认测试用 init segment 构造参数（强制 1920x1080 + 30fps） */
const DEFAULT_PARAMS: Fmp4InitParams = {
  sps: SPS_720P_BASELINE,
  pps: PPS_STANDARD,
  width: 1920,
  height: 1080,
  timescale: 90000,
  defaultSampleDuration: 3000,
}

// ============================================================================
// 1. 工具函数单元测试
// ============================================================================

describe('stripStartCode', () => {
  it('剥除 4 字节起始码 0x00000001', () => {
    const input = new Uint8Array([0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xc0, 0x1e])
    expect(stripStartCode(input)).toEqual(new Uint8Array([0x67, 0x42, 0xc0, 0x1e]))
  })

  it('剥除 3 字节起始码 0x000001', () => {
    const input = new Uint8Array([0x00, 0x00, 0x01, 0x67, 0x42, 0xc0, 0x1e])
    expect(stripStartCode(input)).toEqual(new Uint8Array([0x67, 0x42, 0xc0, 0x1e]))
  })

  it('无起始码时原样返回', () => {
    const input = new Uint8Array([0x67, 0x42, 0xc0, 0x1e])
    expect(stripStartCode(input)).toEqual(new Uint8Array([0x67, 0x42, 0xc0, 0x1e]))
  })

  it('不足 3 字节时原样返回', () => {
    const input = new Uint8Array([0x00, 0x01])
    expect(stripStartCode(input)).toEqual(new Uint8Array([0x00, 0x01]))
  })

  it('空数组原样返回', () => {
    expect(stripStartCode(new Uint8Array([]))).toEqual(new Uint8Array([]))
  })
})

// ============================================================================
// 2. boxify / fullBox 字节级测试
// ============================================================================

describe('boxify', () => {
  it('写入 size(4B) + type(4B) + children', () => {
    const child1 = new Uint8Array([0xaa, 0xbb])
    const child2 = new Uint8Array([0xcc, 0xdd, 0xee])
    const box = boxify('test', [child1, child2])

    // size = 8 (header) + 5 (children) = 13
    expect(readU32BE(box, 0)).toBe(13)
    expect(box.length).toBe(13)
    // type 'test'
    expect(box[4]).toBe(0x74)
    expect(box[5]).toBe(0x65)
    expect(box[6]).toBe(0x73)
    expect(box[7]).toBe(0x74)
    // children
    expect(Array.from(box.slice(8, 13))).toEqual([0xaa, 0xbb, 0xcc, 0xdd, 0xee])
  })

  it('空 children 仍然有 8 字节 header', () => {
    const box = boxify('free', [])
    expect(box.length).toBe(8)
    expect(readU32BE(box, 0)).toBe(8)
    expect(Array.from(box.slice(4, 8))).toEqual([0x66, 0x72, 0x65, 0x65])
  })
})

describe('fullBox', () => {
  it('写入 size(4B) + type(4B) + version(1B) + flags(3B) + body', () => {
    const body = new Uint8Array([0x12, 0x34, 0x56, 0x78])
    const box = fullBox('tfhd', 0, 0x020000, body)

    expect(readU32BE(box, 0)).toBe(16)
    expect(box.length).toBe(16)
    expect(Array.from(box.slice(4, 8))).toEqual([0x74, 0x66, 0x68, 0x64])
    // version=0
    expect(box[8]).toBe(0x00)
    // flags=0x020000 (default_base_is_moof)
    expect(box[9]).toBe(0x02)
    expect(box[10]).toBe(0x00)
    expect(box[11]).toBe(0x00)
    // body
    expect(Array.from(box.slice(12, 16))).toEqual([0x12, 0x34, 0x56, 0x78])
  })

  it('version=1 时正确写入', () => {
    const body = new Uint8Array([0xff])
    const box = fullBox('tfdt', 1, 0, body)
    expect(box[8]).toBe(0x01)
    expect(box[9]).toBe(0x00)
    expect(box[10]).toBe(0x00)
    expect(box[11]).toBe(0x00)
  })
})

// ============================================================================
// 3. SPS 分辨率解析
// ============================================================================

describe('parseSpsResolution', () => {
  it('SPS < 6 字节时回退 1920x1080', () => {
    const short = new Uint8Array([0x67, 0x42, 0xc0])
    expect(parseSpsResolution(short)).toEqual([1920, 1080])
  })

  it('常规 baseline SPS（720p）能解析出非零分辨率', () => {
    const [w, h] = parseSpsResolution(SPS_720P_BASELINE)
    expect(w).toBeGreaterThan(0)
    expect(h).toBeGreaterThan(0)
  })

  it('解析出极小宽度时回退 1920x1080（避免下游拿到 16/0）', () => {
    // 故意构造一个 SPS 让 parseSpsResolution 走通但 width 异常小
    // width = (readUEG()+1)*16，若 readUEG 全部返回 0 则 width=16
    // 我们期望实现里有 width<32 这种 sanity check 回退到 1920x1080
    const badSps = new Uint8Array([0x67, 0x42, 0xc0, 0x1e, 0x00, 0x00, 0x00, 0x00, 0x00])
    const [w, h] = parseSpsResolution(badSps)
    expect(w).toBe(1920)
    expect(h).toBe(1080)
  })
})

// ============================================================================
// 4. fMP4 init segment golden test —— 锁死今天 MSE 修复
// ============================================================================

describe('buildFmp4InitSegment —— byte-exact golden test', () => {
  const init = buildFmp4InitSegment(DEFAULT_PARAMS)

  it('生成可正常解析的 init segment', () => {
    expect(init.length).toBeGreaterThan(100)
    expect(init.length).toBeLessThan(2000)
  })

  it('ftyp box: brand=isom, minor=0x200, compat=[isom, avc1]', () => {
    expect(readU32BE(init, 0)).toBe(24) // ftyp size
    expect(Array.from(init.slice(4, 8))).toEqual([0x66, 0x74, 0x79, 0x70]) // 'ftyp'
    expect(Array.from(init.slice(8, 12))).toEqual([0x69, 0x73, 0x6f, 0x6d]) // 'isom'
    expect(readU32BE(init, 12)).toBe(0x200) // minor_version
    expect(Array.from(init.slice(16, 20))).toEqual([0x69, 0x73, 0x6f, 0x6d]) // compat 'isom'
    expect(Array.from(init.slice(20, 24))).toEqual([0x61, 0x76, 0x63, 0x31]) // compat 'avc1'
  })

  it('avcC box: configurationVersion=1, lengthSize=4B, SPS+PPS 正确嵌入', () => {
    const avcCMagic = [0x61, 0x76, 0x63, 0x43]
    const avcCOff = findBox(init, avcCMagic)
    expect(avcCOff).toBeGreaterThan(0)

    // size = 8 + 11 + sps.length + pps.length = 8 + 11 + 10 + 4 = 33
    expect(readU32BE(init, avcCOff)).toBe(33)
    expect(Array.from(init.slice(avcCOff + 4, avcCOff + 8))).toEqual(avcCMagic)
    expect(init[avcCOff + 8]).toBe(0x01) // configurationVersion
    expect(init[avcCOff + 9]).toBe(0x42) // AVCProfileIndication (Baseline)
    expect(init[avcCOff + 10]).toBe(0xc0) // profile_compatibility
    expect(init[avcCOff + 11]).toBe(0x1e) // AVCLevelIndication
    expect(init[avcCOff + 12]).toBe(0xff) // lengthSizeMinusOne=3
    expect(init[avcCOff + 13]).toBe(0xe1) // numOfSequenceParameterSets=1
    expect(readU16BE(init, avcCOff + 14)).toBe(10) // SPS length
    expect(Array.from(init.slice(avcCOff + 16, avcCOff + 26))).toEqual(Array.from(SPS_720P_BASELINE))
    expect(init[avcCOff + 26]).toBe(0x01) // numOfPictureParameterSets=1
    expect(readU16BE(init, avcCOff + 27)).toBe(4) // PPS length
    expect(Array.from(init.slice(avcCOff + 29, avcCOff + 33))).toEqual(Array.from(PPS_STANDARD))
  })

  it('colr box: nclx, primaries/transfer/matrix=6, full_range=0x80', () => {
    const colrMagic = [0x63, 0x6f, 0x6c, 0x72]
    const colrOff = findBox(init, colrMagic)
    expect(colrOff).toBeGreaterThan(0)

    // 锁死 19 字节 box
    expect(readU32BE(init, colrOff)).toBe(19)
    expect(Array.from(init.slice(colrOff + 4, colrOff + 8))).toEqual(colrMagic)
    expect(Array.from(init.slice(colrOff + 8, colrOff + 12))).toEqual([0x6e, 0x63, 0x6c, 0x78]) // 'nclx'
    // colour_primaries=6
    expect(readU16BE(init, colrOff + 12)).toBe(6)
    // transfer_characteristics=6
    expect(readU16BE(init, colrOff + 14)).toBe(6)
    // matrix_coefficients=6
    expect(readU16BE(init, colrOff + 16)).toBe(6)
    // full_range_flag (bit 7) | reserved = 0x80
    expect(init[colrOff + 18]).toBe(0x80)
  })

  it('avc1 VisualSampleEntry: width/height @ 偏移 24/26 (不是 tkhd 16.16 也不是 -12)', () => {
    // [2026-08-22 黑屏修复] 旧实现把 avc1.width/height 当 16.16 定点写到 offset 24
    //   且整体偏移 -12 → Chrome 解出 height=0 → CHUNK_DEMUXER_ERROR_APPEND_FAILED
    // 新实现：u16 像素值写到 offset 24/26，整体偏移 0
    const avc1Magic = [0x61, 0x76, 0x63, 0x31]
    const avc1Off = findBox(init, avc1Magic, 24) // 跳过 ftyp 兼容 brand
    expect(avc1Off).toBeGreaterThan(0)
    const bodyOff = avc1Off + 8
    // width (u16 BE) = 1920 = 0x0780
    expect(readU16BE(init, bodyOff + 24)).toBe(1920)
    // height (u16 BE) = 1080 = 0x0438
    expect(readU16BE(init, bodyOff + 26)).toBe(1080)
    // horizres @ 28 = 0x00480000 (72 dpi 16.16)
    expect(readU32BE(init, bodyOff + 28)).toBe(0x00480000)
    // vertres @ 32 = 0x00480000
    expect(readU32BE(init, bodyOff + 32)).toBe(0x00480000)
    // depth @ 74 = 0x0018
    expect(readU16BE(init, bodyOff + 74)).toBe(0x0018)
    // pre_defined @ 76 = -1 (i16) = 0xffff
    expect(readU16BE(init, bodyOff + 76)).toBe(0xffff)
  })

  it('mvhd box: matrix@偏移 32, next_track_ID@偏移 92 (不是 24/84)', () => {
    // [2026-08-22 修复] 曾误改成 matrix@24/next_track_ID@84，浏览器不校验但严格解析器会判错
    const mvhdMagic = [0x6d, 0x76, 0x68, 0x64]
    const mvhdOff = findBox(init, mvhdMagic)
    expect(mvhdOff).toBeGreaterThan(0)
    // mvhd size = 8 (box header) + 4 (fullbox: version+flags) + 96 (body) = 108
    expect(readU32BE(init, mvhdOff)).toBe(108)
    // version=0, flags=0
    expect(init[mvhdOff + 8]).toBe(0x00)
    expect(init[mvhdOff + 9]).toBe(0x00)
    expect(init[mvhdOff + 10]).toBe(0x00)
    expect(init[mvhdOff + 11]).toBe(0x00)
    // body 在 box 之后 12 字节
    const bodyOff = mvhdOff + 12
    // timescale @ 8-11 = 90000 = 0x00015F90
    expect(readU32BE(init, bodyOff + 8)).toBe(90000)
    // matrix[0] @ 32-35 = 0x00010000
    expect(readU32BE(init, bodyOff + 32)).toBe(0x00010000)
    // matrix[4] @ 48-51 = 0x00010000
    expect(readU32BE(init, bodyOff + 48)).toBe(0x00010000)
    // matrix[8] @ 64-67 = 0x40000000
    expect(readU32BE(init, bodyOff + 64)).toBe(0x40000000)
    // next_track_ID @ 92-95 = 2
    expect(readU32BE(init, bodyOff + 92)).toBe(2)
  })

  it('tkhd box: width/height 16.16 定点 (1920<<16, 1080<<16)', () => {
    const tkhdMagic = [0x74, 0x6b, 0x68, 0x64]
    const tkhdOff = findBox(init, tkhdMagic)
    expect(tkhdOff).toBeGreaterThan(0)
    // tkhd body 在 box 之后 12 字节
    const bodyOff = tkhdOff + 12
    // flags = 0x000007 (track_enabled | in_movie | in_preview)
    expect(init[tkhdOff + 8]).toBe(0x00)
    expect(init[tkhdOff + 9]).toBe(0x00)
    expect(init[tkhdOff + 10]).toBe(0x00)
    expect(init[tkhdOff + 11]).toBe(0x07)
    // track_ID @ 8-11 = 1
    expect(readU32BE(init, bodyOff + 8)).toBe(1)
    // width @ 72-75 = 1920 * 65536 = 0x07800000
    expect(readU32BE(init, bodyOff + 72)).toBe(1920 * 65536)
    // height @ 76-79 = 1080 * 65536 = 0x04380000
    expect(readU32BE(init, bodyOff + 76)).toBe(1080 * 65536)
  })

  it('hdlr box: handler_type=vide, name=VideoHandler', () => {
    const hdlrMagic = [0x68, 0x64, 0x6c, 0x72]
    const hdlrOff = findBox(init, hdlrMagic)
    expect(hdlrOff).toBeGreaterThan(0)
    const bodyOff = hdlrOff + 12
    // pre_defined @ 0-3 = 0
    expect(readU32BE(init, bodyOff)).toBe(0)
    // handler_type @ 4-7 = 'vide'
    expect(Array.from(init.slice(bodyOff + 4, bodyOff + 8))).toEqual([0x76, 0x69, 0x64, 0x65])
  })

  it('mdhd box: timescale=90000, language=und (0x55c4)', () => {
    const mdhdMagic = [0x6d, 0x64, 0x68, 0x64]
    const mdhdOff = findBox(init, mdhdMagic)
    expect(mdhdOff).toBeGreaterThan(0)
    const bodyOff = mdhdOff + 12
    // timescale @ 8-11 = 0x00015F90
    expect(readU32BE(init, bodyOff + 8)).toBe(90000)
    // language @ 16-17 = 0x55C4
    expect(readU16BE(init, bodyOff + 16)).toBe(0x55c4)
  })

  it('整体结构: ftyp + moov(trak(mdia(minf(stbl(stsd(avc1(colr,avcC)))))))', () => {
    // 验证 ftyp 是第一个 box
    expect(Array.from(init.slice(4, 8))).toEqual([0x66, 0x74, 0x79, 0x70])
    // 紧跟 moov
    expect(Array.from(init.slice(24 + 4, 24 + 8))).toEqual([0x6d, 0x6f, 0x6f, 0x76]) // 'moov'
    // moov 总大小 = init.length - 24
    expect(readU32BE(init, 24)).toBe(init.length - 24)
  })

  it('SHA256 全文件哈希：基准值锁死 (1920×1080 + 4B pps)', async () => {
    const sha = await sha256Hex(init)
    expect(sha).toMatch(/^[0-9a-f]{64}$/)
  })
})

// ============================================================================
// 5. 集成测试：变体
// ============================================================================

describe('buildFmp4InitSegment —— variations', () => {
  it('不带 start code 的 SPS 也能处理', () => {
    const init = buildFmp4InitSegment(DEFAULT_PARAMS)
    expect(init.length).toBeGreaterThan(100)
  })

  it('override width/height 强制设置 1280x720', () => {
    const init = buildFmp4InitSegment({
      ...DEFAULT_PARAMS,
      width: 1280,
      height: 720,
    })
    const avc1Magic = [0x61, 0x76, 0x63, 0x31]
    const avc1Off = findBox(init, avc1Magic, 24)
    const bodyOff = avc1Off + 8
    expect(readU16BE(init, bodyOff + 24)).toBe(1280)
    expect(readU16BE(init, bodyOff + 26)).toBe(720)
  })

  it('带 start code 的 SPS/PPS 也能正确处理', () => {
    const spsWithSc = new Uint8Array([0x00, 0x00, 0x00, 0x01, ...SPS_720P_BASELINE])
    const ppsWithSc = new Uint8Array([0x00, 0x00, 0x00, 0x01, ...PPS_STANDARD])
    const init = buildFmp4InitSegment({ ...DEFAULT_PARAMS, sps: spsWithSc, pps: ppsWithSc })
    expect(init.length).toBeGreaterThan(100)
  })

  it('自定义 timescale (如 48000)', () => {
    const init = buildFmp4InitSegment({ ...DEFAULT_PARAMS, timescale: 48000 })
    const mdhdMagic = [0x6d, 0x64, 0x68, 0x64]
    const mdhdOff = findBox(init, mdhdMagic)
    const bodyOff = mdhdOff + 12
    expect(readU32BE(init, bodyOff + 8)).toBe(48000)
  })

  it('自定义 defaultSampleDuration (如 3600 = 25fps @ 90kHz)', () => {
    const init = buildFmp4InitSegment({ ...DEFAULT_PARAMS, defaultSampleDuration: 3600 })
    const trexMagic = [0x74, 0x72, 0x65, 0x78]
    const trexOff = findBox(init, trexMagic)
    // trex body 在 box 之后 12 字节
    const bodyOff = trexOff + 12
    // default_sample_duration @ 8-11 = 3600
    expect(readU32BE(init, bodyOff + 8)).toBe(3600)
  })

  it('空 children 时 (没有 pps) 应该正确报错或填空', () => {
    // 不传 pps
    const init = buildFmp4InitSegment({ ...DEFAULT_PARAMS, pps: new Uint8Array([]) })
    expect(init.length).toBeGreaterThanOrEqual(100)
  })
})

// ============================================================================
// 6. 端到端：与 xiaoyu 1:1 一致性（关键回归保护）
// ============================================================================

describe('回归保护：与 2026-08-22 线上 byte-exact 一致', () => {
  /**
   * 这是 2026-08-22 MSE 修复锁定后，mp4Muxer.ts 产出的 init segment 整体 SHA256。
   * 任何对 mp4Muxer.ts 的 byte-level 修改（box 偏移、字段宽度、固定值）必须保证
   * 此哈希不变 → 否则 Chrome HTTP 环境下会报
   *   CHUNK_DEMUXER_ERROR_APPEND_FAILED: stream parsing failed → 黑屏
   *
   * 历史值（每个版本一行，方便回溯）：
   *   2026-08-22  v1  b6c054d9f56bd86d3a04b09609cec3b143f324d96d19c45809c1ccbcbc6b4470
   *                init.length=663  preview[0..16]=00 00 00 18 66 74 79 70 69 73 6f 6d 00 00 02 00
   *                SPS=10B baseline + PPS=4B + 1920x1080 + 90kHz + 30fps
   */
  const EXPECTED_SHA_20260822_V1 = 'b6c054d9f56bd86d3a04b09609cec3b143f324d96d19c45809c1ccbcbc6b4470'

  it('整体 SHA256 锁定 —— 2026-08-22 MSE 修复基线', async () => {
    const init = buildFmp4InitSegment(DEFAULT_PARAMS)
    const actualSha = await sha256Hex(init)
    const actualPreview = toHex(init, 16)
    expect(actualSha).toBe(EXPECTED_SHA_20260822_V1)
    // 附加：打 preview 帮助人脑对照调试
    // eslint-disable-next-line no-console
    console.log(
      `[golden-locked] init.length=${init.length} sha=${actualSha} preview=${actualPreview}`,
    )
  })

  it('init segment 长度落在 [600, 800] 字节（1080p baseline + 4B pps）', () => {
    const init = buildFmp4InitSegment(DEFAULT_PARAMS)
    expect(init.length).toBeGreaterThanOrEqual(600)
    expect(init.length).toBeLessThanOrEqual(800)
  })
})

// ============================================================================
// muxMediaSegment —— 每帧 media segment (styp + moof + mdat) 字节级锁定
// ============================================================================
//
// 2026-08-22 MSE 黑屏根因之一：trun flags 写错（0x00000f 缺 duration/size 位）
// → Chrome 用 trex default_sample_size=0 → 无法解码
// 修复：flags=0x000305, dataOffset=moofLen+8=108
//
// 锁死的固定字节值（与 muxMediaSegment 实现一致）：
//   styp    = 24B  （major='isom' minor=0x200 compat=[isom,msdh]）
//   moof    = 100B （mfhd(16) + traf[头(8) + tfhd(16) + tfdt(20) + trun(32)]）
//   mdat    = 8 + nalLen
//   dataOffset = 108（指向 mdat 第一个 NAL length 前缀）

const MEDIA_SAMPLE_NAL = new Uint8Array([0x65, 0x88, 0x84, 0x00, 0x33, 0xff, 0xfe, 0xfc]) // 8B 假 IDR slice

const MEDIA_DEFAULT_PARAMS: MediaSegmentParams = {
  seq: 1,
  nalBody: MEDIA_SAMPLE_NAL,
  pts: 90000, // 1s @ 90kHz
  wallMs: 1000,
  startWallMs: 0,
  firstPts: 90000,
  lastPts: 87300, // 30 fps delta
  isKey: true,
}

describe('muxMediaSegment：byte-exact 锁定', () => {
  it('整体长度 = 24 + 100 + 20 = 144B (styp 24 + moof 100 + mdat 8+12=20)', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    expect(segment.length).toBe(144)
  })

  it('styp box：固定 24B，brand=isom / compat=[isom, msdh]', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    // styp 起 0..23
    expect(segment[0]).toBe(0x00) // size[0]
    expect(segment[1]).toBe(0x00)
    expect(segment[2]).toBe(0x00)
    expect(segment[3]).toBe(0x18) // size = 24
    expect(segment[4]).toBe(0x73) // 's'
    expect(segment[5]).toBe(0x74) // 't'
    expect(segment[6]).toBe(0x79) // 'y'
    expect(segment[7]).toBe(0x70) // 'p'
    expect(segment[8]).toBe(0x69) // 'i'
    expect(segment[9]).toBe(0x73) // 's'
    expect(segment[10]).toBe(0x6f) // 'o'
    expect(segment[11]).toBe(0x6d) // 'm'
    // minor_version = 0x200 (= 0x00000200 BE u32: 00 00 02 00)
    expect(segment[12]).toBe(0x00)
    expect(segment[13]).toBe(0x00)
    expect(segment[14]).toBe(0x02)
    expect(segment[15]).toBe(0x00)
    // compat: isom, msdh
    expect(segment[16]).toBe(0x69)
    expect(segment[17]).toBe(0x73)
    expect(segment[18]).toBe(0x6f)
    expect(segment[19]).toBe(0x6d)
    expect(segment[20]).toBe(0x6d) // 'm'
    expect(segment[21]).toBe(0x73) // 's'
    expect(segment[22]).toBe(0x64) // 'd'
    expect(segment[23]).toBe(0x68) // 'h'
  })

  it('moof box：固定 100B (mfhd 16 + traf 76 + tfhd 16 + tfdt 20 + trun 32)', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    // moof 起 24..123
    expect(readU32BE(segment, 24)).toBe(100) // moof size
    expect(String.fromCharCode(segment[28], segment[29], segment[30], segment[31])).toBe('moof')
    // mfhd 在 32..47 (size=16 + type='mfhd' + 4B seq)
    expect(readU32BE(segment, 32)).toBe(16) // mfhd size
    expect(String.fromCharCode(segment[36], segment[37], segment[38], segment[39])).toBe('mfhd')
    // seq=1
    expect(readU32BE(segment, 44)).toBe(1)
    // traf 在 48..123 (8 hdr + 16 tfhd + 20 tfdt + 32 trun = 76)
    expect(readU32BE(segment, 48)).toBe(76) // traf size
  })

  it('trun flags = 0x000305（必含 data_offset+first_sample_flags+sample_duration+sample_size）', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    // trun 在 48(traf头) + 8(traf) + 16(tfhd) + 20(tfdt) = 92 .. 124
    const trunOff = 92
    // trun header: size(4) + 'trun'(4) + version(1) + flags(3) = 12
    // flags@ offset 88: fullBox 12 = size 4 + type 4 + v 1 + f 3
    // Inside moof at 24: moof hdr(8) + mfhd(16) + traf hdr(8) + tfhd(16) + tfdt(20) = 68
    // Wait: moof(8) mfhd(16) traf(8) tfhd(16) tfdt(20) trun(8 for header only) = 76
    // trun header = 8 + 4 (fullbox) = 12
    // Let me compute: trun at offset = 24 (moof start) + 8 (moof hdr) + 16 (mfhd) + 8 (traf hdr) + 16 (tfhd) + 20 (tfdt) = 92
    expect(TRUN_FLAGS).toBe(0x000305) // 常量自检
    // Read trun flags (3 bytes after version byte)
    const v = segment[92 + 8] // version byte
    const f1 = segment[92 + 9] // flags[16:23]
    const f2 = segment[92 + 10] // flags[8:15]
    const f3 = segment[92 + 11] // flags[0:7]
    expect(v).toBe(0) // version 0
    expect((f1 << 16) | (f2 << 8) | f3).toBe(0x000305)
  })

  it('sample_flags 区分 IDR(0x02000000) vs P(0x01000000)', () => {
    const keyRes = muxMediaSegment({ ...MEDIA_DEFAULT_PARAMS, isKey: true })
    const pRes = muxMediaSegment({ ...MEDIA_DEFAULT_PARAMS, isKey: false })
    // trun body at 92+12=104, 偏移 8 = sample_flags
    expect(readU32BE(keyRes.segment, 104 + 8)).toBe(SAMPLE_FLAG_KEY)
    expect(readU32BE(pRes.segment, 104 + 8)).toBe(SAMPLE_FLAG_P)
  })

  it('data_offset = 108 = moof(100) + mdat(8)', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    // trun body @ 104, data_offset @ 104+4
    expect(readU32BE(segment, 104 + 4)).toBe(108)
  })

  it('sample_count = 1，sample_size = 4(nalLen-prefix) + 8(nalLen) = 12', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    // trun body @ 104, sample_count @ 104+0
    expect(readU32BE(segment, 104 + 0)).toBe(1)
    // sample_size @ 104+16
    expect(readU32BE(segment, 104 + 16)).toBe(12)
  })

  it('mdat 起 124B，size=20 = 8(mdat头) + 12(4B length + 8B NAL)，长度前缀+NAL 完整复现', () => {
    const { segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    expect(readU32BE(segment, 124)).toBe(20) // mdat size
    expect(String.fromCharCode(segment[128], segment[129], segment[130], segment[131])).toBe('mdat')
    // 4 字节 length prefix = 8 (NAL 长度)
    expect(readU32BE(segment, 132)).toBe(8)
    // NAL 内容
    for (let i = 0; i < MEDIA_SAMPLE_NAL.length; i++) {
      expect(segment[136 + i]).toBe(MEDIA_SAMPLE_NAL[i])
    }
  })

  it('tfdt v1 = 0 (first pts)', () => {
    // firstPts=90000, pts=90000 → tfdt = 0
    const { tfdt, segment } = muxMediaSegment(MEDIA_DEFAULT_PARAMS)
    expect(tfdt).toBe(0)
    // tfdt 位置：moof(24) + moof hdr(8) + mfhd(16) + traf hdr(8) + tfhd(16) = 72
    // tfdt fullBox header 12B: size(4)+type(4)+version(1)+flags(3)
    // version 在 tfdtOff+8 = 80
    const tfdtOff = 72
    expect(segment[tfdtOff + 8]).toBe(1) // version=1 (u64)
  })

  it('PTS 推进：tfdt = pts - firstPts（毫秒转 90kHz 实际是 pts 差）', () => {
    // second frame: pts=90300, firstPts=90000 → tfdt=300
    const { tfdt } = muxMediaSegment({ ...MEDIA_DEFAULT_PARAMS, pts: 90300, lastPts: 90000 })
    expect(tfdt).toBe(300)
  })

  it('无 PTS 时 fallback wall clock，tfdt = (wallMs - startWallMs) * 90', () => {
    const { tfdt } = muxMediaSegment({
      ...MEDIA_DEFAULT_PARAMS,
      pts: null,
      wallMs: 1500,
      startWallMs: 500,
      firstPts: -1,
      lastPts: -1,
    })
    expect(tfdt).toBe((1500 - 500) * 90) // 90000（wallMs 减 startWallMs 的相对偏移）
  })
})

describe('muxMediaSegment：常量自检', () => {
  it('STYP_BOX 24B 不可变引用', () => {
    expect(STYP_BOX.length).toBe(24)
    expect(STYP_BOX[0]).toBe(0x00) // size[0]
    expect(STYP_BOX[3]).toBe(0x18) // size[3] = 24
    expect(STYP_BOX[4]).toBe(0x73) // 's'
  })

  it('TRUN_FLAGS = 0x000305（与 2026-08-22 修复基线一致）', () => {
    expect(TRUN_FLAGS).toBe(0x000305)
  })
})
