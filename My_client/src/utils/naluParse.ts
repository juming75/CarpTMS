/**
 * H.264 AnnexB 码流纯函数解析层（无 DOM/浏览器 API 依赖，可单测）
 *
 * 从 h264Decoder.ts 抽取，供以下消费方共用：
 * - H264MsePlayer（MSE 硬解路径）
 * - WebCodecsPlayer（WebCodecs 低延迟路径）
 *
 * 能力：
 * - splitNalUnits：AnnexB 起始码切分 + 博实结裸 NALU 参数集拼接检测（v13 严格闸门）
 * - FuAReassembler：FU-A/FU-B 分片重组（RFC 3984 §5.8）
 * - StapAParser：STAP-A 聚合包展开（RFC 3984 §5.7.1）
 * - expandRtpContainer：RTP 容器类型分发（24/28/29）
 * - SPS/PPS 合法性校验与 codec string 构建
 */

/** H.264 ISO 14496-10 合法 profile_idc 白名单 */
export const LEGAL_PROFILES = new Set<number>([
  44, 66, 77, 83, 86, 88, 100, 103, 110, 118, 122, 126, 128, 134, 138, 139, 244,
])

/** 车载终端标准 H.264 流只会出现的 NAL type */
export const VALID_NAL_TYPES = new Set<number>([1, 5, 6, 7, 8, 9, 24, 28, 29])

/** 剥离 NALU 起始码（兼容 AnnexB 4B/3B 起始码与博实结裸 NALU） */
export function stripStartCode(nal: Uint8Array): Uint8Array {
  if (nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1) {
    return nal.slice(4)
  }
  if (nal.length >= 3 && nal[0] === 0 && nal[1] === 0 && nal[2] === 1) {
    return nal.slice(3)
  }
  // 裸 NALU（无起始码），原样返回
  return nal
}

/** FU-A 分片重组器（有状态，按流隔离实例） */
export class FuAReassembler {
  private currentNalu: Uint8Array | null = null
  private inProgress = false

  /**
   * 喂入一个 FU-A/FU-B 分片（裸 NALU，无起始码）。
   * 返回重组完成的完整 NALU（无起始码），未完成返回 null。
   */
  processFuA(nalData: Uint8Array): Uint8Array | null {
    if (nalData.length < 3) return null

    // FU-A 头结构:
    // FU indicator (1B): [forbidden_zero(1)][nal_ref_idc(2)][fu_type(5)=28]
    // FU header (1B):    [start_bit(1)][end_bit(1)][reserved(1)][original_nal_type(5)]
    const fuIndicator = nalData[0]
    const fuHeader = nalData[1]
    const startBit = (fuHeader >> 7) & 0x01
    const endBit = (fuHeader >> 6) & 0x01
    const originalNalType = fuHeader & 0x1f

    if (startBit === 1) {
      this.inProgress = true
      // 恢复原始 NALU 头：保留 forbidden_zero 和 nal_ref_idc
      const newHeader = (fuIndicator & 0xe0) | originalNalType
      this.currentNalu = new Uint8Array([newHeader])
      this.currentNalu = concatU8(this.currentNalu, nalData.slice(2))
    } else if (this.inProgress && this.currentNalu) {
      this.currentNalu = concatU8(this.currentNalu, nalData.slice(2))
    } else {
      // continuation 在 start 丢失后到达（丢包/乱序/通道切换）：静默重置等待下一个 NALU
      this.reset()
      return null
    }

    if (endBit === 1 && this.currentNalu) {
      this.inProgress = false
      const result = this.currentNalu
      this.currentNalu = null
      return result
    }
    return null
  }

  reset() {
    this.currentNalu = null
    this.inProgress = false
  }
}

/** STAP-A 聚合包解析器（无状态） */
export class StapAParser {
  /** 展开 STAP-A 包体（已去掉 NALU 头），返回内部各 NALU（无起始码） */
  parse(stapData: Uint8Array): Uint8Array[] {
    const result: Uint8Array[] = []
    let offset = 0

    while (offset + 2 <= stapData.length) {
      const naluLen = (stapData[offset] << 8) | stapData[offset + 1]

      if (naluLen === 0) {
        // 长度字段为 0：跳过 1 字节继续（容忍部分截断的 STAP-A）
        offset += 1
        continue
      }
      if (offset + 2 + naluLen > stapData.length) {
        // 长度越界（截断/畸形包）：跳过 1 字节尝试恢复后续 NALU
        offset += 1
        continue
      }

      offset += 2
      const naluData = stapData.slice(offset, offset + naluLen)
      offset += naluLen

      if (naluData.length > 0) {
        const nalType = naluData[0] & 0x1f
        if ((1 <= nalType && nalType <= 12) || (14 <= nalType && nalType <= 31)) {
          result.push(naluData)
        }
      }
    }
    return result
  }
}

/**
 * RTP 容器类型展开：FU-A(28)/FU-B(29) 走有状态重组器，STAP-A(24) 无状态展开，
 * 其余类型原样返回。返回裸 NALU 数组（无起始码）。
 */
export function expandRtpContainer(
  nal: Uint8Array,
  fuA: FuAReassembler,
  stapA: StapAParser,
): Uint8Array[] {
  if (nal.length === 0) return []
  const nalType = nal[0] & 0x1f

  switch (nalType) {
    case 28: // FU-A
    case 29: // FU-B
      const reassembled = fuA.processFuA(nal)
      return reassembled ? [reassembled] : []
    case 24: {
      // STAP-A (RFC 3984 §5.7.1): [NALU头(1B)] [长度(2B)+数据] ...
      // 注意：只跳过 1 字节 NALU 头，没有 FU indicator/header
      if (nal.length >= 3) {
        return stapA.parse(nal.slice(1))
      }
      return []
    }
    default:
      return [nal]
  }
}

/**
 * 拆分 AnnexB 格式 NAL 单元（00 00 00 01 或 00 00 01 分隔）。
 *
 * v13 严格闸门（防 RBSP 内部字节误切）：
 * 仅当 整包只切出 1 个 NAL 且首 NAL 是合法 SPS 且总长 < 512B 时，
 * 才扫描"参数集裸拼接"边界（博实结终端 SPS→PPS→IDR 无起始码拼接），
 * 且每个边界都要通过 profile/level/长度校验。
 */
export function splitNalUnits(data: Uint8Array): Uint8Array[] {
  const nals: Uint8Array[] = []
  let start = 0
  let foundFirst = false

  for (let i = 0; i < data.length - 2; i++) {
    if (data[i] === 0 && data[i + 1] === 0) {
      let scLen = 0
      if (i + 3 < data.length && data[i + 2] === 0 && data[i + 3] === 1) {
        scLen = 4
      } else if (data[i + 2] === 1) {
        scLen = 3
      }
      if (scLen > 0) {
        if (foundFirst) {
          nals.push(data.slice(start, i))
        }
        start = i + scLen
        foundFirst = true
        i += scLen - 1
      }
    }
  }
  if (start < data.length) {
    nals.push(data.slice(start))
  }

  // 裸 NALU 参数集拼接检测（仅 SPS 首包 + 短包场景）
  if (nals.length === 1 && nals[0].length > 4) {
    const singleNalu = nals[0]
    const headerByte = singleNalu[0]
    const nalType = headerByte & 0x1f
    const forbiddenZero = (headerByte >> 7) & 0x01
    const rbsp = singleNalu.slice(1)

    if (forbiddenZero === 0 && nalType === 7 && singleNalu.length < 512 && rbsp.length > 8) {
      const origProfileOk = LEGAL_PROFILES.has(rbsp[0])
      const origLevelOk = rbsp.length >= 3 && rbsp[2] >= 0 && rbsp[2] <= 62
      if (origProfileOk && origLevelOk) {
        const boundaries: number[] = [0]
        for (let i = 4; i < rbsp.length; i++) {
          const b = rbsp[i]
          const fz = (b >> 7) & 0x01
          const nt = b & 0x1f
          if (fz !== 0) continue
          // SPS 边界：profile+level 必须合法
          if (b === 0x67 && nt === 7) {
            const remain = rbsp.length - i
            if (remain < 4) continue
            const p = rbsp[i + 1]
            const lv = rbsp[i + 3]
            if (LEGAL_PROFILES.has(p) && lv >= 0 && lv <= 62) {
              boundaries.push(i)
              continue
            }
          }
          // PPS 边界：到下一个边界的距离 < 68
          if (b === 0x68 && nt === 8) {
            let nextB = rbsp.length
            for (let j = i + 3; j < Math.min(rbsp.length, i + 40); j++) {
              const bb = rbsp[j]
              const f = (bb >> 7) & 1
              const n = bb & 0x1f
              if (
                f === 0 &&
                ((bb === 0x67 && n === 7 && LEGAL_PROFILES.has(rbsp[j + 1] || 0)) ||
                  (n === 5 && (bb & 0x60) >= 0x20))
              ) {
                nextB = j
                break
              }
            }
            if (nextB - i < 68) {
              boundaries.push(i)
              continue
            }
          }
          // IDR 边界：nal_ref_idc>=2 且剩余段 >= 128B
          if (nt === 5 && (b & 0x60) >= 0x40) {
            const segLen = rbsp.length - i
            if (segLen >= 128) {
              boundaries.push(i)
              continue
            }
          }
        }

        if (boundaries.length > 1) {
          nals.length = 0
          for (let idx = 0; idx < boundaries.length; idx++) {
            const bStart = boundaries[idx]
            const bEnd = idx + 1 < boundaries.length ? boundaries[idx + 1] : rbsp.length
            if (idx === 0) {
              const out = new Uint8Array(1 + bEnd)
              out[0] = headerByte
              out.set(rbsp.slice(0, bEnd), 1)
              nals.push(out)
            } else {
              const out = new Uint8Array(bEnd - bStart)
              out.set(rbsp.slice(bStart, bEnd))
              nals.push(out)
            }
          }
        }
      }
    }
  }

  return nals
}

/**
 * SPS 结构合法性校验（闸门1-3：长度/profile/level）。
 * @param nal 可含起始码的 SPS NALU
 * @returns null 表示合法；否则返回拒绝原因
 */
export function validateSps(nal: Uint8Array): string | null {
  const body = stripStartCode(nal)
  if (body.length < 4 || body.length > 128) {
    return `len=${body.length}B out of [4,128]`
  }
  // body[0]=NAL头(0x67), body[1]=profile_idc, body[2]=compat, body[3]=level_idc
  const profile = body[1]
  const level = body[3]
  if (!LEGAL_PROFILES.has(profile)) {
    return `profile=0x${profile.toString(16)} not in whitelist`
  }
  if (level < 0 || level > 62) {
    return `level=${level} out of [0,62]`
  }
  return null
}

/** PPS 结构合法性校验（长度闸门） */
export function validatePps(nal: Uint8Array): string | null {
  const body = stripStartCode(nal)
  if (body.length < 2 || body.length > 64) {
    return `len=${body.length}B out of [2,64]`
  }
  return null
}

/**
 * 从 SPS 构建 MSE codec string（avc1.PPCCLL）。
 * @param sps 可含起始码的 SPS NALU；非法/缺失时返回默认 baseline 3.0
 */
export function buildCodecString(sps: Uint8Array | null): string {
  if (!sps) return 'avc1.42001E'
  const body = stripStartCode(sps)
  if (body.length < 4) return 'avc1.42001E'
  const hex = (n: number) => n.toString(16).toUpperCase().padStart(2, '0')
  return `avc1.${hex(body[1])}${hex(body[2])}${hex(body[3])}`
}

function concatU8(a: Uint8Array, b: Uint8Array): Uint8Array {
  const result = new Uint8Array(a.length + b.length)
  result.set(a, 0)
  result.set(b, a.length)
  return result
}
