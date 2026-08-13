/**
 * AV1 OBU 解析纯函数层（无 DOM/浏览器 API 依赖，可单测）
 *
 * 与 naluParse.ts / h265Parse.ts 对应，但针对 AV1 的 OBU（Open Bitstream Unit）语法：
 * - OBU Header 是 1 字节：[forbidden(1)] [type(4)] [extension(1)] [has_size(1)] [reserved(1)]
 * - OBU_SEQUENCE_HEADER(1) 携带序列参数（类比 H.264 SPS）
 * - OBU_FRAME(6) / OBU_FRAME_HEADER(3) 携带帧数据
 *
 * 消费方：
 * - WebCodecsPlayer（av01.* codec + av1C description）
 * - H264MsePlayer（AV1 fMP4 init segment：av01 box + av1C box）
 */

// AV1 OBU 类型
export enum Av1ObuType {
  SequenceHeader = 1,
  TemporalDelimiter = 2,
  FrameHeader = 3,
  TileGroup = 4,
  Metadata = 5,
  Frame = 6,
  RedundantFrameHeader = 7,
  TileList = 8,
  Padding = 15,
}

// 从 OBU header 字节获取类型
export function getAv1ObuType(headerByte: number): number {
  return (headerByte >> 3) & 0x0f
}

// OBU 信息
export interface Av1ObuUnit {
  type: number
  data: Uint8Array // OBU 数据（含 header）
  offset: number
  length: number
}

// 读取 LEB128 编码
function readLeb128(data: Uint8Array, offset: number): { value: number; bytesRead: number } {
  let value = 0
  let bytesRead = 0
  for (let i = 0; offset + i < data.length; i++) {
    value |= (data[offset + i] & 0x7f) << (7 * i)
    bytesRead = i + 1
    if ((data[offset + i] & 0x80) === 0) break
  }
  return { value, bytesRead }
}

// 解析 AV1 OBU 单元
export function parseAv1ObuUnits(data: Uint8Array): Av1ObuUnit[] {
  const units: Av1ObuUnit[] = []
  let offset = 0

  while (offset < data.length) {
    const header = data[offset]
    const obuType = getAv1ObuType(header)
    const hasExtension = (header & 0x04) !== 0
    const hasSize = (header & 0x02) !== 0

    let pos = offset + 1
    if (hasExtension) pos += 1

    let obuSize: number
    let sizeBytes: number
    if (hasSize) {
      const result = readLeb128(data, pos)
      obuSize = result.value
      sizeBytes = result.bytesRead
      pos += sizeBytes
    } else {
      obuSize = data.length - pos
      sizeBytes = 0
    }

    units.push({
      type: obuType,
      data: data.slice(offset, offset + pos + obuSize),
      offset,
      length: pos + obuSize,
    })

    offset = pos + obuSize
  }

  return units
}

// 提取 OBU_SEQUENCE_HEADER
export function extractAv1SequenceHeader(data: Uint8Array): Uint8Array | null {
  const units = parseAv1ObuUnits(data)
  for (const unit of units) {
    if (unit.type === Av1ObuType.SequenceHeader) {
      return unit.data
    }
  }
  return null
}

// 检测是否为 AV1 码流
export function isAv1Bitstream(data: Uint8Array): boolean {
  if (data.length === 0) return false
  const firstType = getAv1ObuType(data[0])
  return firstType === 1 || firstType === 2 || firstType === 6
}

// 判断是否为关键帧 OBU（按 OBU 类型粗判，仅用于码流探测）
export function isAv1KeyFrame(obuType: number): boolean {
  return obuType === Av1ObuType.Frame || obuType === Av1ObuType.FrameHeader
}

/**
 * 从 OBU_FRAME / OBU_FRAME_HEADER 的 payload 解析 frame_type。
 *
 * AV1 无压缩帧头起始位为 show_existing_frame(1)：
 *  - 为 1 时引用已解码帧（按非关键帧处理）
 *  - 为 0 时紧接着 frame_type(2)：0=KEY_FRAME, 1=INTER_FRAME, 2=INTRA_ONLY_FRAME, 3=S_FRAME
 *
 * WebCodecs 的 EncodedVideoChunk 要求准确标注 key/delta，故需从码流真实解析，
 * 而非仅凭 OBU 类型判断（OBU 类型无法区分关键帧与 P 帧）。
 *
 * @returns 0=KEY_FRAME, 1=INTER_FRAME, 2=INTRA_ONLY_FRAME, 3=S_FRAME, -1=无法解析
 */
export function getAv1FrameType(obuData: Uint8Array): number {
  if (obuData.length < 1) return -1
  const header = obuData[0]
  const hasExtension = (header & 0x04) !== 0
  const hasSize = (header & 0x02) !== 0
  let pos = 1
  if (hasExtension) pos += 1
  if (hasSize) {
    const r = readLeb128(obuData, pos)
    pos += r.bytesRead
  }
  if (pos >= obuData.length) return -1

  // 位读取器（MSB 优先）
  let bitIdx = 0
  const readBits = (n: number): number => {
    let v = 0
    for (let i = 0; i < n; i++) {
      const byteIdx = pos + Math.floor(bitIdx / 8)
      if (byteIdx >= obuData.length) return -1
      const bit = (obuData[byteIdx] >> (7 - (bitIdx % 8))) & 1
      v = (v << 1) | bit
      bitIdx++
    }
    return v
  }
  const showExisting = readBits(1)
  if (showExisting !== 0) return -1 // show_existing_frame，引用已解码帧，按非关键帧处理
  const frameType = readBits(2)
  return frameType < 0 ? -1 : frameType
}

/**
 * 判断 OBU 数据是否为关键帧（frame_type == KEY_FRAME 或 INTRA_ONLY_FRAME）。
 * INTRA_ONLY_FRAME 仅帧内预测但非 IDR，可与 KEY_FRAME 一并按关键帧处理。
 */
export function isAv1KeyFrameData(obuData: Uint8Array): boolean {
  const ft = getAv1FrameType(obuData)
  return ft === 0 || ft === 2
}

// 构建 AV1CodecConfigurationRecord (av1C)
export function buildAv1C(sequenceHeader: Uint8Array): Uint8Array {
  // 默认值：Main Profile, Level 0, 8-bit, 4:2:0
  const seqProfile = 0
  const seqLevelIdx0 = 0
  const seqTier0 = 0
  const highBitdepth = 0
  const twelveBit = 0
  const monochrome = 0
  const chromaSubsamplingX = 1
  const chromaSubsamplingY = 1
  const chromaSamplePosition = 0

  const av1c = new Uint8Array(4 + sequenceHeader.length)
  // Byte 0: marker(1) | version(7) = 1
  av1c[0] = 0x81
  // Byte 1: seq_profile(3) | seq_level_idx_0(5)
  av1c[1] = (seqProfile << 5) | seqLevelIdx0
  // Byte 2: flags
  av1c[2] =
    (seqTier0 << 7) |
    (highBitdepth << 6) |
    (twelveBit << 5) |
    (monochrome << 4) |
    (chromaSubsamplingX << 3) |
    (chromaSubsamplingY << 2) |
    chromaSamplePosition
  // Byte 3: reserved
  av1c[3] = 0x00
  // configOBUs
  av1c.set(sequenceHeader, 4)

  return av1c
}

// 构建 AV1 codec string: av01.P.LLT.DD
export function buildAv1CodecString(): string {
  // 默认: Main Profile, Level 2.1, Main tier, 8-bit
  return 'av01.0.15M.08'
}
