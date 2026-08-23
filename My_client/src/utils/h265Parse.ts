/**
 * H.265/HEVC NALU 解析纯函数层（无 DOM/浏览器 API 依赖，可单测）
 *
 * 与 naluParse.ts 对应，但针对 H.265/HEVC 语法：
 * - 2 字节 NAL 头：[forbidden(1)] [type(6)] [layer_id(6)] [tid(3)]
 * - VPS(32)/SPS(33)/PPS(34) 三参数集（H.264 只有 SPS/PPS 两个）
 * - IDR_W_RADL(19)/IDR_N_LP(20)/CRA(21) 为关键帧
 *
 * 消费方：
 * - WebCodecsPlayer（hvc1.* codec + hvcC description）
 * - H264MsePlayer（HEVC fMP4 init segment：hvc1 box + hvcC box）
 */

/** H.265 NAL Unit Types (ISO/IEC 23008-2) */
export enum H265NalType {
  TRAIL_N = 0, // 非参考P/B帧
  TRAIL_R = 1, // 参考P/B帧
  TSA_N = 2,
  TSA_R = 3,
  STSA_N = 4,
  STSA_R = 5,
  RADL_N = 6,
  RADL_R = 7,
  RASL_N = 8,
  RASL_R = 9,
  IDR_W_RADL = 19, // IDR帧
  IDR_N_LP = 20, // IDR帧（无前置）
  CRA_NUT = 21, // CRA帧
  VPS_NUT = 32, // 视频参数集
  SPS_NUT = 33, // 序列参数集
  PPS_NUT = 34, // 图像参数集
  PREFIX_SEI = 39, // SEI
  SUFFIX_SEI = 40,
}

/** H.265 NAL 头是 2 字节: [forbidden(1)] [type(6)] [layer_id(6)] [tid(3)] */
export function getH265NalType(naluHeader: Uint8Array): number {
  if (naluHeader.length < 1) return -1
  return (naluHeader[0] >> 1) & 0x3f
}

/** 判断是否为 H.265 关键帧（IDR_W_RADL / IDR_N_LP） */
export function isH265KeyFrame(naluType: number): boolean {
  return naluType === H265NalType.IDR_W_RADL || naluType === H265NalType.IDR_N_LP
}

/** 判断是否为 H.265 参数集（VPS/SPS/PPS） */
export function isH265ParameterSet(naluType: number): boolean {
  return (
    naluType === H265NalType.VPS_NUT ||
    naluType === H265NalType.SPS_NUT ||
    naluType === H265NalType.PPS_NUT
  )
}

/** H.265 NALU 单元（含类型、RBSP 与原始字节） */
export interface H265NaluUnit {
  type: number
  /** 去掉起始码和 2 字节 NAL 头的纯 RBSP 数据 */
  rbsp: Uint8Array
  /** 包含起始码的完整 NALU（用于调试/校验） */
  raw: Uint8Array
}

/** 剥离 NALU 起始码（兼容 AnnexB 4B/3B 起始码与裸 NALU） */
export function stripStartCode(nal: Uint8Array): Uint8Array {
  if (nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1) {
    return nal.slice(4)
  }
  if (nal.length >= 3 && nal[0] === 0 && nal[1] === 0 && nal[2] === 1) {
    return nal.slice(3)
  }
  return nal
}

/**
 * 解析 H.265 AnnexB 码流，提取所有 NALU。
 *
 * H.265 NAL 头是 2 字节，rbsp 去掉起始码后的前 2 字节是 NAL 头，
 * 故 rbsp = body.slice(2)。
 *
 * 起始码切分逻辑参考 naluParse.ts 的 splitNalUnits（兼容 00 00 00 01 / 00 00 01）。
 */
export function parseH265NaluUnits(data: Uint8Array): H265NaluUnit[] {
  const result: H265NaluUnit[] = []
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

  for (const nal of nals) {
    if (nal.length < 2) continue
    const body = stripStartCode(nal)
    if (body.length < 2) continue
    const type = (body[0] >> 1) & 0x3f
    result.push({
      type,
      rbsp: body.slice(2),
      raw: nal,
    })
  }
  return result
}

/** 从码流中提取 VPS/SPS/PPS（rbsp 数据，不含起始码与 NAL 头） */
export function extractH265ParameterSets(data: Uint8Array): {
  vps: Uint8Array | null
  sps: Uint8Array | null
  pps: Uint8Array | null
} {
  const nalus = parseH265NaluUnits(data)
  let vps: Uint8Array | null = null
  let sps: Uint8Array | null = null
  let pps: Uint8Array | null = null
  for (const nalu of nalus) {
    if (nalu.type === H265NalType.VPS_NUT) vps = nalu.rbsp
    else if (nalu.type === H265NalType.SPS_NUT) sps = nalu.rbsp
    else if (nalu.type === H265NalType.PPS_NUT) pps = nalu.rbsp
  }
  return { vps, sps, pps }
}

/**
 * 检测是否为 H.265 码流。
 *
 * 策略：按 NAL 起始码切分后检查首个 NAL 的类型，若为 VPS/SPS/PPS/IDR/CRA 等
 * H.265 典型类型，则判定为 H.265。H.264 与 H.265 NAL type 共用 0..31 区间，
 * 但 H.265 SPS=33/PPS=34/VPS=32 在 H.264 中是非法值，故可作为判别依据。
 */
export function isH265Bitstream(data: Uint8Array): boolean {
  const nalus = parseH265NaluUnits(data)
  for (const nalu of nalus) {
    if (
      (nalu.type === H265NalType.VPS_NUT ||
        nalu.type === H265NalType.SPS_NUT ||
        nalu.type === H265NalType.PPS_NUT) &&
      // ★ [P2-2 1:1 xiaoyu L998] HEVC 参数集强证据长度 ≤ 256B
      //   真实 VPS/SPS/PPS 尺寸极小（H.265 标准参数集 <128B）。
      //   H.264 P 帧 body 首字节如果是 0x40/0x42/0x44（type 32/33/34）
      //   且长度 >256B（典型切片 1000B+），会被误判成 HEVC 参数集，
      //   前端 H.265 初始化后又被 SPS/PPS 推翻 → 重建 decoder，首屏慢 200ms+。
      nalu.raw.length <= 260 // (≤256B body + 4B Annex-B start code 冗余)
    ) {
      return true
    }
  }
  return false
}

/**
 * 构建 HEVCDecoderConfigurationRecord (hvcC)，ISO/IEC 14496-15 Section 8.3.3.1。
 *
 * 注意：vps/sps/pps 入参为完整 NALU（含 2 字节 NAL 头，不含起始码），
 * 与 buildH265CodecString 入参（SPS RBSP，无 NAL 头）不同。
 */
export function buildHvcC(vps: Uint8Array, sps: Uint8Array, pps: Uint8Array): Uint8Array {
  // 从 SPS 提取 profile/level 信息（SPS body 前几个字节为 profile_tier_level）
  // sps 入参含 2 字节 NAL 头：sps[0..1] = NAL header, sps[2..] = SPS RBSP
  // SPS RBSP 结构（简化）：
  //   sps_video_parameter_set_id(4bit)
  //   sps_max_sub_layers_minus1(3bit)
  //   sps_temporal_id_nesting_flag(1bit)
  //   profile_tier_level(...)
  // profile_tier_level 前 12 字节：
  //   general_profile_space(2) + general_tier_flag(1) + general_profile_idc(5)  → 1 byte
  //   general_profile_compatibility_flags                                            → 4 bytes
  //   general_constraint_indicator_flags                                             → 6 bytes
  //   general_level_idc                                                              → 1 byte
  // 故从 SPS RBSP 偏移 1 字节后开始读取 profile_tier_level
  const spsRbsp = sps.length >= 2 ? sps.slice(2) : sps
  const ptlOff = 1 // 跳过 sps_video_parameter_set_id/max_sub_layers/nesting_flag 1 字节

  const profileSpace = 0
  const tierFlag = 0
  const profileIdc = spsRbsp.length > ptlOff ? spsRbsp[ptlOff] & 0x1f : 1
  const profileCompat0 = spsRbsp.length > ptlOff + 1 ? spsRbsp[ptlOff + 1] : 0
  // general_constraint_indicator_flags 共 6 字节（长度不足时补零）
  const cfRaw = spsRbsp.slice(ptlOff + 2, ptlOff + 8)
  const constraintFlags = new Uint8Array(6)
  constraintFlags.set(cfRaw.slice(0, 6), 0)
  return buildHvcCWithParams(
    vps,
    sps,
    pps,
    profileSpace,
    tierFlag,
    profileIdc,
    profileCompat0,
    constraintFlags,
  )
}

function buildHvcCWithParams(
  vps: Uint8Array,
  sps: Uint8Array,
  pps: Uint8Array,
  profileSpace: number,
  tierFlag: number,
  profileIdc: number,
  profileCompat0: number,
  constraintFlags: Uint8Array,
): Uint8Array {
  // general_level_idc 位于 profile_tier_level 第 12 字节
  const spsRbsp = sps.length >= 2 ? sps.slice(2) : sps
  const ptlOff = 1
  const levelIdc = spsRbsp.length > ptlOff + 11 ? spsRbsp[ptlOff + 11] : 93

  const profileCompat = new Uint8Array(4)
  profileCompat[0] = profileCompat0
  // 高 3 字节从 SPS 提取（若存在）
  if (spsRbsp.length > ptlOff + 4) profileCompat[1] = spsRbsp[ptlOff + 2]
  if (spsRbsp.length > ptlOff + 5) profileCompat[2] = spsRbsp[ptlOff + 3]
  if (spsRbsp.length > ptlOff + 6) profileCompat[3] = spsRbsp[ptlOff + 4]

  const cf = new Uint8Array(6)
  cf.set(constraintFlags.slice(0, 6), 0)

  // num_temporal_layers / temporal_id_nested 简化取默认值
  const numTemporalLayers = 1
  const temporalIdNested = 1
  const lengthSizeMinusOne = 3 // 4 字节长度前缀

  // 每个 NALU array: 1B(completeness|type) + 2B(num_nalus) + N*(2B len + data)
  const writeArray = (nalType: number, nal: Uint8Array): Uint8Array => {
    const out = new Uint8Array(5 + nal.length)
    out[0] = 0xa0 | (nalType & 0x3f) // completeness=1(0x80) + array_completeness=1(0x20) + type
    const view = new DataView(out.buffer)
    view.setUint16(1, 1) // num_nalus = 1
    view.setUint16(3, nal.length)
    out.set(nal, 5)
    return out
  }

  const vpsArr = writeArray(H265NalType.VPS_NUT, vps)
  const spsArr = writeArray(H265NalType.SPS_NUT, sps)
  const ppsArr = writeArray(H265NalType.PPS_NUT, pps)

  // HEVCDecoderConfigurationRecord 固定部分 23 字节 + 3 个 array
  const fixedLen = 23
  const recordLen = fixedLen + vpsArr.length + spsArr.length + ppsArr.length
  const out = new Uint8Array(recordLen)
  const view = new DataView(out.buffer)

  out[0] = 1 // configurationVersion
  out[1] =
    ((profileSpace & 0x03) << 6) | ((tierFlag & 0x01) << 5) | (profileIdc & 0x1f)
  out.set(profileCompat, 2) // general_profile_compatibility_flags (4 bytes)
  out.set(cf, 6) // general_constraint_indicator_flags (6 bytes)
  out[12] = levelIdc // general_level_idc
  view.setUint16(13, 0xf000) // min_spatial_segmentation_idc = 0 (4 bit reserved 1111 + 12 bit 0)
  out[15] = 0xfc | 0 // parallelismType = 0 (6 bit reserved 111111 + 2 bit 0)
  out[16] = 0xfc | 1 // chroma_format_idc = 1 (4:2:0)
  out[17] = 0xf8 | 0 // bit_depth_luma_minus8 = 0 (8 bit)
  out[18] = 0xf8 | 0 // bit_depth_chroma_minus8 = 0 (8 bit)
  view.setUint16(19, 0) // avg_frame_rate = 0
  out[21] =
    0x0f |
    ((numTemporalLayers & 0x07) << 3) |
    ((temporalIdNested & 0x01) << 2) |
    (lengthSizeMinusOne & 0x03)
  out[22] = 3 // num_of_arrays = 3 (VPS/SPS/PPS)

  let off = fixedLen
  out.set(vpsArr, off)
  off += vpsArr.length
  out.set(spsArr, off)
  off += spsArr.length
  out.set(ppsArr, off)
  return out
}

/**
 * 构建 HEVC codec string: "hvc1.PP.LL.BB"
 * - PP = general_profile_idc (hex)
 * - LL = general_level_idc (hex)
 * - BB = general_profile_compatibility_flags byte0 (hex)
 *
 * @param sps SPS RBSP（去掉起始码与 2 字节 NAL 头的纯数据）
 */
export function buildH265CodecString(sps: Uint8Array | null): string {
  if (!sps || sps.length < 13) return 'hvc1.1.6.L93.B0'
  // SPS RBSP 结构：sps[0] = sps_video_parameter_set_id(4) + max_sub_layers_minus1(3) + nesting_flag(1)
  // sps[1] = profile_space(2) + tier_flag(1) + profile_idc(5)
  // sps[2..5] = profile_compatibility_flags (4 bytes)
  // sps[6..11] = constraint_indicator_flags (6 bytes)
  // sps[12] = general_level_idc
  const profileIdc = sps.length > 1 ? sps[1] & 0x1f : 1
  const levelIdc = sps.length > 12 ? sps[12] : 93
  const profileCompat = sps.length > 2 ? sps[2] : 0
  const profileSpace = sps.length > 1 ? (sps[1] >> 6) & 0x03 : 0
  const hex = (n: number) => n.toString(16).toUpperCase()
  return `hvc1.${profileSpace}.${hex(profileIdc)}.L${levelIdc}.${profileCompat
    .toString(16)
    .toUpperCase()
    .padStart(2, '0')}`
}
