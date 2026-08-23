/**
 * naluParse 单元测试（技术债治理：视频解析核心逻辑补测试）
 *
 * 覆盖：AnnexB 切分、非标终端裸 NALU 拼接检测、FU-A 重组、STAP-A 展开、
 * RTP 容器分发、SPS/PPS 校验闸门、codec string 构建。
 */
import { describe, expect, it } from 'vitest'
import {
  FuAReassembler,
  StapAParser,
  VALID_NAL_TYPES,
  buildCodecString,
  expandRtpContainer,
  splitNalUnits,
  stripStartCode,
  validatePps,
  validateSps,
} from './naluParse'

const SC4 = [0x00, 0x00, 0x00, 0x01]
const SC3 = [0x00, 0x00, 0x01]

/** 真实车载终端常见 baseline SPS（profile=66, compat=0, level=30） */
const SPS = [0x67, 0x42, 0x00, 0x1e, 0xab, 0x40, 0xf0, 0x28, 0xd0, 0x80]
/** 典型短 PPS */
const PPS = [0x68, 0xce, 0x3c, 0x80]

describe('stripStartCode', () => {
  it('剥离 4 字节起始码', () => {
    const out = stripStartCode(new Uint8Array([...SC4, 0x65, 0x88]))
    expect(Array.from(out)).toEqual([0x65, 0x88])
  })

  it('剥离 3 字节起始码', () => {
    const out = stripStartCode(new Uint8Array([...SC3, 0x65]))
    expect(Array.from(out)).toEqual([0x65])
  })

  it('裸 NALU 原样返回', () => {
    const out = stripStartCode(new Uint8Array(SPS))
    expect(Array.from(out)).toEqual(SPS)
  })
})

describe('splitNalUnits', () => {
  it('按 4 字节起始码切分多个 NALU', () => {
    const data = new Uint8Array([...SC4, ...SPS, ...SC4, ...PPS])
    const nals = splitNalUnits(data)
    expect(nals.length).toBe(2)
    expect(Array.from(nals[0])).toEqual(SPS)
    expect(Array.from(nals[1])).toEqual(PPS)
  })

  it('混合 3/4 字节起始码', () => {
    const data = new Uint8Array([...SC4, 0x67, 0x42, ...SC3, 0x68, 0xce])
    const nals = splitNalUnits(data)
    expect(nals.length).toBe(2)
    expect(Array.from(nals[1])).toEqual([0x68, 0xce])
  })

  it('无起始码的裸 NALU 整体返回', () => {
    const nals = splitNalUnits(new Uint8Array([0x65, 0x88, 0x84, 0x21]))
    expect(nals.length).toBe(1)
    expect(Array.from(nals[0])).toEqual([0x65, 0x88, 0x84, 0x21])
  })

  it('非标终端裸拼接：SPS+PPS+IDR 无起始码包能切出 3 段', () => {
    // 构造合法裸拼接：SPS(10B) + PPS(4B) + IDR(>=128B, ref_idc=3 → 0x65)
    // IDR 负载用常量 0x88（type=8，不命中任何边界规则），避免伪随机数据误触发扫描
    const idr: number[] = [0x65, 0x88, 0x84]
    for (let i = 0; i < 160; i++) idr.push(0x88)
    const data = new Uint8Array([...SPS, ...PPS, ...idr])
    const nals = splitNalUnits(data)
    expect(nals.length).toBe(3)
    expect(Array.from(nals[0])).toEqual(SPS)
    expect(Array.from(nals[1])).toEqual(PPS)
    expect(Array.from(nals[2])).toEqual(idr)
  })

  it('大帧（>512B）不触发裸拼接扫描，整包返回', () => {
    // 首字节伪装成 SPS 头，但总长 > 512 → 前置 A 拒绝切分
    const big: number[] = [0x67, 0x42, 0x00, 0x1e]
    for (let i = 0; i < 600; i++) big.push(0x67)
    const nals = splitNalUnits(new Uint8Array(big))
    expect(nals.length).toBe(1)
    expect(nals[0].length).toBe(big.length)
  })
})

describe('FuAReassembler', () => {
  it('start + continuation + end 重组出完整 NALU', () => {
    const fuA = new FuAReassembler()
    // 原始 NALU type=5, ref_idc=3 → indicator = 0x7c
    const start = new Uint8Array([0x7c, 0x85, 0xaa, 0xbb]) // start=1
    const mid = new Uint8Array([0x7c, 0x05, 0xcc]) // 中间片
    const end = new Uint8Array([0x7c, 0x45, 0xdd, 0xee]) // end=1

    expect(fuA.processFuA(start)).toBeNull()
    expect(fuA.processFuA(mid)).toBeNull()
    const result = fuA.processFuA(end)
    expect(result).not.toBeNull()
    // 恢复的 NALU 头 = (0x7c & 0xe0) | 5 = 0x65
    expect(Array.from(result!)).toEqual([0x65, 0xaa, 0xbb, 0xcc, 0xdd, 0xee])
  })

  it('continuation 在 start 丢失后到达 → 静默重置返回 null', () => {
    const fuA = new FuAReassembler()
    expect(fuA.processFuA(new Uint8Array([0x7c, 0x05, 0xcc]))).toBeNull()
    // 重置后下一个完整分片序列仍可正常工作
    expect(fuA.processFuA(new Uint8Array([0x7c, 0x85, 0x11]))).toBeNull()
    const r = fuA.processFuA(new Uint8Array([0x7c, 0x45, 0x22]))
    expect(Array.from(r!)).toEqual([0x65, 0x11, 0x22])
  })

  it('过短分片（<3B）返回 null', () => {
    const fuA = new FuAReassembler()
    expect(fuA.processFuA(new Uint8Array([0x7c, 0x85]))).toBeNull()
  })
})

describe('StapAParser', () => {
  it('展开 SPS+PPS 聚合包', () => {
    const parser = new StapAParser()
    const spsBody = [0x67, 0x42, 0x00, 0x1e]
    const ppsBody = [0x68, 0xce, 0x3c, 0x80]
    const body = new Uint8Array([
      0x00,
      spsBody.length,
      ...spsBody,
      0x00,
      ppsBody.length,
      ...ppsBody,
    ])
    const nals = parser.parse(body)
    expect(nals.length).toBe(2)
    expect(Array.from(nals[0])).toEqual(spsBody)
    expect(Array.from(nals[1])).toEqual(ppsBody)
  })

  it('长度越界的畸形包跳过 1 字节恢复', () => {
    const parser = new StapAParser()
    // 第一个长度字段声明 500B 但实际只剩 2B → 跳过恢复，最终解析出尾部合法 NALU
    const body = new Uint8Array([0x01, 0xf4, 0x00, 0x00, 0x02, 0x68, 0xce])
    const nals = parser.parse(body)
    expect(nals.some((n) => n.length === 2 && n[0] === 0x68)).toBe(true)
  })

  it('零长度字段跳过不崩溃', () => {
    const parser = new StapAParser()
    const nals = parser.parse(new Uint8Array([0x00, 0x00, 0x00, 0x02, 0x68, 0xce]))
    expect(nals.length).toBe(1)
  })
})

describe('expandRtpContainer', () => {
  it('FU-A(28) 走重组器', () => {
    const fuA = new FuAReassembler()
    const stapA = new StapAParser()
    expect(expandRtpContainer(new Uint8Array([0x7c, 0x85, 0x11]), fuA, stapA)).toEqual([])
    const out = expandRtpContainer(new Uint8Array([0x7c, 0x45, 0x22]), fuA, stapA)
    expect(out.length).toBe(1)
    expect(Array.from(out[0])).toEqual([0x65, 0x11, 0x22])
  })

  it('STAP-A(24) 展开内部 NALU（只跳过 1 字节 NALU 头）', () => {
    const fuA = new FuAReassembler()
    const stapA = new StapAParser()
    const spsBody = [0x67, 0x42, 0x00, 0x1e]
    const nal = new Uint8Array([0x78, 0x00, spsBody.length, ...spsBody]) // 0x78 = type 24
    const out = expandRtpContainer(nal, fuA, stapA)
    expect(out.length).toBe(1)
    expect(Array.from(out[0])).toEqual(spsBody)
  })

  it('普通类型原样返回', () => {
    const fuA = new FuAReassembler()
    const stapA = new StapAParser()
    const nal = new Uint8Array([0x65, 0x88])
    const out = expandRtpContainer(nal, fuA, stapA)
    expect(out.length).toBe(1)
    expect(out[0]).toBe(nal)
  })
})

describe('validateSps / validatePps', () => {
  it('合法 SPS 通过（baseline profile=66, level=30）', () => {
    expect(validateSps(new Uint8Array(SPS))).toBeNull()
  })

  it('非法 profile 拒绝', () => {
    const bad = [...SPS]
    bad[1] = 0xfe
    expect(validateSps(new Uint8Array(bad))).toContain('profile')
  })

  it('level 超范围拒绝', () => {
    const bad = [...SPS]
    bad[3] = 99
    expect(validateSps(new Uint8Array(bad))).toContain('level')
  })

  it('过短 SPS 拒绝', () => {
    expect(validateSps(new Uint8Array([0x67, 0x42, 0x00]))).toContain('len')
  })

  it('合法 PPS 通过 / 超长 PPS 拒绝', () => {
    expect(validatePps(new Uint8Array(PPS))).toBeNull()
    const tooLong = new Uint8Array(100).fill(0xce)
    tooLong[0] = 0x68
    expect(validatePps(tooLong)).toContain('len')
  })
})

describe('buildCodecString', () => {
  it('从 SPS 提取 avc1.PPCCLL', () => {
    expect(buildCodecString(new Uint8Array(SPS))).toBe('avc1.42001E')
  })

  it('含起始码的 SPS 同样正确', () => {
    expect(buildCodecString(new Uint8Array([...SC4, ...SPS]))).toBe('avc1.42001E')
  })

  it('null/过短回退默认值', () => {
    expect(buildCodecString(null)).toBe('avc1.42001E')
    expect(buildCodecString(new Uint8Array([0x67, 0x42]))).toBe('avc1.42001E')
  })

  it('high profile SPS 正确编码', () => {
    const high = [0x67, 0x64, 0x00, 0x28, 0xac, 0x2c]
    expect(buildCodecString(new Uint8Array(high))).toBe('avc1.640028')
  })
})

describe('VALID_NAL_TYPES', () => {
  it('车载标准流 9 种类型均在白名单', () => {
    for (const t of [1, 5, 6, 7, 8, 9, 24, 28, 29]) {
      expect(VALID_NAL_TYPES.has(t)).toBe(true)
    }
  })

  it('伪 NAL 类型不在白名单', () => {
    for (const t of [17, 18, 19, 20, 41, 42]) {
      expect(VALID_NAL_TYPES.has(t)).toBe(false)
    }
  })
})
