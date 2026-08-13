/**
 * WebCodecs 低延迟 H.264 / H.265 播放器（WebSocket 裸流主路径，对标业界一流监控 web 端）
 *
 * 与 MSE 路径的对比：
 * - MSE：NALU → 现场封装 fMP4 → SourceBuffer → <video>，链路长、延迟大（缓冲 1-3s），
 *   且 sourceopen/codec 协商环节多，是历史"解码一直存在问题"的主要来源。
 * - WebCodecs：NALU → AVCC/HVCC → VideoDecoder（浏览器硬件解码）→ VideoFrame → canvas，
 *   无容器封装开销，帧级控制（丢帧追帧、延迟上限），典型延迟 <300ms。
 *
 * 兼容性策略：WebCodecsPlayer.isSupported() 为 false（Safari <16.4 等）时，
 * 调用方回退 H264MsePlayer。
 *
 * 支持 H.264（JT1078 车载终端主流编码）与 H.265/HEVC（部分终端支持）。
 * H.265 走 hvcC description + 'hvc1.*' codec string；H.264 保持原 avcC + 'avc1.*'。
 */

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
import {
  H265NalType,
  buildH265CodecString,
  buildHvcC,
  getH265NalType,
  parseH265NaluUnits,
  stripStartCode as stripH265StartCode,
} from './h265Parse'

/** 解码队列超过该阈值触发丢帧追帧（防止延迟累积） */
const MAX_DECODE_QUEUE = 8
/** 渲染侧最多保留的待渲染帧数（超出丢弃旧帧，保证实时性） */
const MAX_RENDER_QUEUE = 3

interface DecodedFrame {
  frame: VideoFrame
  timestampUs: number
}

export class WebCodecsPlayer {
  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D | null

  private decoder: VideoDecoder | null = null
  private configured = false
  private codecString = ''

  private sps: Uint8Array | null = null
  private pps: Uint8Array | null = null
  /** H.265 专用：VPS（H.264 无此参数集） */
  private vps: Uint8Array | null = null

  /** 当前视频编码：H.264（默认）或 H.265；决定 NALU 解析与 description 构建方式 */
  private videoCodec: 'H264' | 'H265' = 'H264'

  private fuA = new FuAReassembler()
  private stapA = new StapAParser()

  /** 等待 SPS/PPS 期间缓存的关键帧（仅保留最新 1 个） */
  private pendingKey: Uint8Array | null = null

  /** 解码输出帧队列 */
  private renderQueue: DecodedFrame[] = []
  private animId: number | null = null

  /** 内部时间基准（微秒，WebCodecs timestamp 单位） */
  private nextTsUs = 0
  private frameDurationUs = 33333 // 30fps 缺省帧间隔

  /** 解码器连续错误计数（超阈值通知上层回退 MSE） */
  private errorCount = 0
  private static readonly MAX_ERRORS = 10

  /** 帧回调（供上层统计 FPS/帧类型） */
  onFrame?: (type: string, size: number) => void
  /** 解码器持续失败回调（上层据此回退 MSE 路径） */
  onFatal?: (reason: string) => void

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas
    this.ctx = canvas.getContext('2d')
  }

  /** 运行环境是否支持 WebCodecs VideoDecoder */
  static isSupported(): boolean {
    return typeof window !== 'undefined' && typeof window.VideoDecoder === 'function'
  }

  /**
   * 检查运行环境是否支持 HEVC 解码。
   *
   * WebCodecs HEVC 支持依赖硬件/平台解码器，并非所有浏览器都支持。
   * 通过 VideoDecoder.isConfigSupported 异步探测，但同步返回保守判断
   * （window.VideoDecoder 存在即认为可能支持，真正可用性在 configure 时验证）。
   */
  static isHevcSupported(): boolean {
    return typeof window !== 'undefined' && typeof window.VideoDecoder === 'function'
  }

  /** 设置视频编码类型（需在 feed() 之前调用） */
  setVideoCodec(codec: 'H264' | 'H265') {
    if (this.videoCodec === codec) return
    this.videoCodec = codec
    // 切换编码时重置解码器状态，避免旧参数集污染新流
    this.closeDecoder()
    this.sps = null
    this.pps = null
    this.vps = null
    this.pendingKey = null
    this.fuA.reset()
  }

  start() {
    if (this.animId == null) {
      this.animId = requestAnimationFrame(() => this.renderLoop())
    }
  }

  stop() {
    if (this.animId != null) {
      cancelAnimationFrame(this.animId)
      this.animId = null
    }
    this.closeDecoder()
    for (const { frame } of this.renderQueue) {
      try {
        frame.close()
      } catch {}
    }
    this.renderQueue = []
    this.sps = null
    this.pps = null
    this.vps = null
    this.pendingKey = null
    this.fuA.reset()
    this.nextTsUs = 0
    this.errorCount = 0
  }

  /** 喂入 WebSocket 原始数据（AnnexB 或裸 NALU），按 videoCodec 分发解析 */
  feed(rawData: ArrayBuffer) {
    const data = new Uint8Array(rawData)
    if (this.videoCodec === 'H265') {
      // H.265：直接按 AnnexB 起始码切分，NAL 头为 2 字节
      const nalus = parseH265NaluUnits(data)
      for (const nalu of nalus) {
        this.processH265Nal(nalu.raw)
      }
      return
    }
    // H.264：保持原逻辑（含 FU-A/STAP-A 展开）
    const nals = splitNalUnits(data)
    for (const nal of nals) {
      for (const expanded of expandRtpContainer(nal, this.fuA, this.stapA)) {
        this.processNal(expanded)
      }
    }
  }

  /**
   * H.265 NALU 处理（与 H.264 processNal 对应）。
   *
   * H.265 NAL 头 2 字节，NAL type 在 byte[0] 的 bit6-1（右移1再&0x3F）。
   * 参数集：VPS=32 / SPS=33 / PPS=34；关键帧：IDR_W_RADL=19 / IDR_N_LP=20。
   */
  private processH265Nal(nal: Uint8Array) {
    if (nal.length < 2) return
    const body = stripH265StartCode(nal)
    if (body.length < 2) return
    const nalType = getH265NalType(body)

    switch (nalType) {
      case H265NalType.VPS_NUT: {
        // VPS
        if (!this.paramsChanged(this.vps, body)) break
        this.vps = new Uint8Array(body)
        this.reconfigure()
        break
      }
      case H265NalType.SPS_NUT: {
        // SPS
        if (!this.paramsChanged(this.sps, body)) break
        this.sps = new Uint8Array(body)
        this.reconfigure()
        break
      }
      case H265NalType.PPS_NUT: {
        // PPS
        if (!this.paramsChanged(this.pps, body)) break
        this.pps = new Uint8Array(body)
        // 若解码器在 PPS 缺席时配置过，补齐后重配置
        if (this.configured) {
          this.reconfigure()
        }
        break
      }
      case H265NalType.PREFIX_SEI:
      case H265NalType.SUFFIX_SEI:
        return
      case H265NalType.IDR_W_RADL:
      case H265NalType.IDR_N_LP: {
        // IDR 关键帧
        this.fuA.reset()
        if (!this.configured) {
          if (!this.tryConfigure()) {
            this.pendingKey = new Uint8Array(nal)
            return
          }
        }
        this.decodeH265Nal(nal, true)
        break
      }
      case H265NalType.TRAIL_N:
      case H265NalType.TRAIL_R:
      case H265NalType.CRA_NUT:
      case H265NalType.TSA_N:
      case H265NalType.TSA_R:
      case H265NalType.STSA_N:
      case H265NalType.STSA_R:
      case H265NalType.RADL_N:
      case H265NalType.RADL_R:
      case H265NalType.RASL_N:
      case H265NalType.RASL_R: {
        // 非 IDR slice
        if (!this.configured) return // 参数集未就绪，P 帧无法解码
        this.decodeH265Nal(nal, nalType === H265NalType.CRA_NUT)
        break
      }
      default:
        return
    }
  }

  /** 比较新参数集与已缓存值是否不同（用于判断是否需要重配置解码器） */
  private paramsChanged(cached: Uint8Array | null, incoming: Uint8Array): boolean {
    if (!cached) return true
    if (cached.length !== incoming.length) return true
    for (let i = 0; i < incoming.length; i++) {
      if (cached[i] !== incoming[i]) return true
    }
    return false
  }

  private processNal(nal: Uint8Array) {
    if (nal.length === 0) return
    const forbiddenZero = (nal[0] >> 7) & 0x01
    const nalType = nal[0] & 0x1f
    if (forbiddenZero === 1) return
    if (!VALID_NAL_TYPES.has(nalType)) return

    switch (nalType) {
      case 7: {
        // SPS
        const reason = validateSps(nal)
        if (reason) return
        if (!this.spsChanged(nal)) break
        this.sps = new Uint8Array(nal)
        // 参数集变化 → 需要重新配置解码器
        this.reconfigure()
        break
      }
      case 8: {
        // PPS
        if (validatePps(nal)) return
        const firstPps = !this.pps
        this.pps = new Uint8Array(nal)
        // 若解码器在 PPS 缺席时配置过（description 缺 PPS），补齐后重配置
        if (firstPps && this.configured) {
          this.reconfigure()
        }
        break
      }
      case 6: // SEI
      case 9: // AUD
        return
      case 5: {
        // IDR 关键帧
        this.fuA.reset()
        if (!this.configured) {
          if (!this.tryConfigure()) {
            this.pendingKey = new Uint8Array(nal)
            return
          }
        }
        this.decodeNal(nal, true)
        break
      }
      case 1: {
        // 非 IDR slice
        if (!this.configured) return // 参数集未就绪，P 帧无法解码
        this.decodeNal(nal, false)
        break
      }
      default:
        return
    }
  }

  private spsChanged(nal: Uint8Array): boolean {
    if (!this.sps) return true
    if (this.sps.length !== nal.length) return true
    for (let i = 0; i < nal.length; i++) {
      if (this.sps[i] !== nal[i]) return true
    }
    return false
  }

  /** 配置/重配置 VideoDecoder（H.264 用 avcC，H.265 用 hvcC 作为 description） */
  private tryConfigure(): boolean {
    if (this.videoCodec === 'H265') {
      return this.tryConfigureH265()
    }
    return this.tryConfigureH264()
  }

  /** H.264 配置：需要 SPS/PPS 构建 codec + avcC description */
  private tryConfigureH264(): boolean {
    // SPS/PPS 均就绪才配置（保证 description 完整，避免解码器拒绝参考帧）
    if (!this.sps || !this.pps) return false
    if (this.configured && this.decoder) return true

    const codec = buildCodecString(this.sps)
    const description = this.buildAvcC()

    this.closeDecoder()
    const VideoDecoderCtor = window.VideoDecoder
    this.decoder = new VideoDecoderCtor({
      output: (frame: VideoFrame) => this.onDecodedFrame(frame),
      error: (e: Error) => this.onDecoderError(e),
    })

    try {
      this.decoder.configure({
        codec,
        description,
        optimizeForLatency: true,
        hardwareAcceleration: 'prefer-hardware',
      })
      this.configured = true
      this.codecString = codec
      this.errorCount = 0
      // 重配置成功 → 重放缓存的关键帧
      if (this.pendingKey) {
        const key = this.pendingKey
        this.pendingKey = null
        this.decodeNal(key, true)
      }
      return true
    } catch (e) {
      console.warn('[WebCodecs] configure failed:', codec, e)
      this.configured = false
      return false
    }
  }

  /**
   * H.265 配置：需要 VPS/SPS/PPS 三参数集构建 hvcC description。
   *
   * codec string 使用 'hvc1.PP.LL.BB' 格式（从 SPS RBSP 提取 profile/level）。
   * 注意：sps 字段缓存的是含 2 字节 NAL 头的完整 NALU（processH265Nal 中 body），
   * buildH265CodecString 入参为 RBSP（无 NAL 头），故需 slice(2)。
   */
  private tryConfigureH265(): boolean {
    if (!this.vps || !this.sps || !this.pps) return false
    if (this.configured && this.decoder) return true

    // sps 缓存为含 2 字节 NAL 头的 body，RBSP = sps.slice(2)
    const spsRbsp = this.sps.length >= 2 ? this.sps.slice(2) : this.sps
    const codec = buildH265CodecString(spsRbsp)
    // buildHvcC 入参为含 NAL 头的完整 NALU（vps/sps/pps 均如此）
    const description = buildHvcC(this.vps, this.sps, this.pps)

    this.closeDecoder()
    const VideoDecoderCtor = window.VideoDecoder
    this.decoder = new VideoDecoderCtor({
      output: (frame: VideoFrame) => this.onDecodedFrame(frame),
      error: (e: Error) => this.onDecoderError(e),
    })

    try {
      this.decoder.configure({
        codec,
        description,
        optimizeForLatency: true,
        hardwareAcceleration: 'prefer-hardware',
      })
      this.configured = true
      this.codecString = codec
      this.errorCount = 0
      // 重配置成功 → 重放缓存的关键帧
      if (this.pendingKey) {
        const key = this.pendingKey
        this.pendingKey = null
        this.decodeH265Nal(key, true)
      }
      return true
    } catch (e) {
      console.warn('[WebCodecs] HEVC configure failed:', codec, e)
      this.configured = false
      this.onFatal?.(`HEVC configure failed: ${e instanceof Error ? e.message : String(e)}`)
      return false
    }
  }

  private reconfigure() {
    this.configured = false
    this.tryConfigure()
  }

  /** H.264 NALU → AVCC（4B 长度前缀）→ EncodedVideoChunk 解码 */
  private decodeNal(nal: Uint8Array, isKey: boolean) {
    if (!this.decoder || !this.configured) return

    // 追帧：解码积压过深时丢弃非关键帧，等待关键帧重建基准（牺牲平滑保实时）
    if (this.decoder.decodeQueueSize > MAX_DECODE_QUEUE && !isKey) {
      return
    }

    const body = stripStartCode(nal)
    const avcc = new Uint8Array(4 + body.length)
    new DataView(avcc.buffer).setUint32(0, body.length)
    avcc.set(body, 4)

    try {
      // WebCodecs 规范要求传入 EncodedVideoChunk 实例（早期 any 类型下直传字面量被浏览器宽容）
      this.decoder.decode(
        new EncodedVideoChunk({
          type: isKey ? 'key' : 'delta',
          timestamp: this.nextTsUs,
          data: avcc,
        }),
      )
      this.nextTsUs += this.frameDurationUs
      this.onFrame?.(isKey ? 'I' : 'P', nal.length)
    } catch (e) {
      this.onDecoderError(e instanceof Error ? e : new Error(String(e)))
    }
  }

  /** H.265 NALU → HVCC（4B 长度前缀）→ EncodedVideoChunk 解码 */
  private decodeH265Nal(nal: Uint8Array, isKey: boolean) {
    if (!this.decoder || !this.configured) return

    // 追帧：解码积压过深时丢弃非关键帧
    if (this.decoder.decodeQueueSize > MAX_DECODE_QUEUE && !isKey) {
      return
    }

    const body = stripH265StartCode(nal)
    const hvcc = new Uint8Array(4 + body.length)
    new DataView(hvcc.buffer).setUint32(0, body.length)
    hvcc.set(body, 4)

    try {
      this.decoder.decode(
        new EncodedVideoChunk({
          type: isKey ? 'key' : 'delta',
          timestamp: this.nextTsUs,
          data: hvcc,
        }),
      )
      this.nextTsUs += this.frameDurationUs
      this.onFrame?.(isKey ? 'I' : 'P', nal.length)
    } catch (e) {
      this.onDecoderError(e instanceof Error ? e : new Error(String(e)))
    }
  }

  private onDecodedFrame(frame: VideoFrame) {
    // 渲染队列满 → 关闭最旧帧（实时优先）
    while (this.renderQueue.length >= MAX_RENDER_QUEUE) {
      const old = this.renderQueue.shift()!
      try {
        old.frame.close()
      } catch {}
    }
    this.renderQueue.push({ frame, timestampUs: this.nextTsUs })
  }

  private onDecoderError(e: Error) {
    this.errorCount++
    if (this.errorCount >= WebCodecsPlayer.MAX_ERRORS) {
      console.warn(`[WebCodecs] ${this.errorCount} decode errors, signaling fallback`)
      this.configured = false
      this.onFatal?.(e.message || 'decode errors')
    }
  }

  /** rAF 渲染循环：绘制最新帧并丢弃过期帧（延迟不累积） */
  private renderLoop() {
    this.animId = requestAnimationFrame(() => this.renderLoop())
    if (this.renderQueue.length === 0 || !this.ctx) return

    // 只取最新帧，其余关闭（低延迟策略）
    while (this.renderQueue.length > 1) {
      const old = this.renderQueue.shift()!
      try {
        old.frame.close()
      } catch {}
    }
    const { frame } = this.renderQueue.shift()!

    try {
      const w = this.canvas.clientWidth || this.canvas.width
      const h = this.canvas.clientHeight || this.canvas.height
      if (this.canvas.width !== w || this.canvas.height !== h) {
        this.canvas.width = w
        this.canvas.height = h
      }
      this.ctx.drawImage(frame, 0, 0, w, h)
    } catch {
      // 忽略偶发绘制失败
    } finally {
      try {
        frame.close()
      } catch {}
    }
  }

  private closeDecoder() {
    if (this.decoder) {
      try {
        if (this.decoder.state !== 'closed') this.decoder.close()
      } catch {}
      this.decoder = null
    }
    this.configured = false
  }

  /** 构建 avcC（AVCDecoderConfigurationRecord），作为 VideoDecoder description */
  private buildAvcC(): Uint8Array {
    const spsBody = stripStartCode(this.sps!)
    const ppsBody = this.pps ? stripStartCode(this.pps) : new Uint8Array(0)

    const hasPps = ppsBody.length > 0
    const recordLen = 11 + spsBody.length + (hasPps ? 3 + ppsBody.length : 1)
    const avcC = new Uint8Array(recordLen)
    const view = new DataView(avcC.buffer)
    avcC[0] = 1 // configurationVersion
    avcC[1] = spsBody[1] // AVCProfileIndication
    avcC[2] = spsBody[2] // profile_compatibility
    avcC[3] = spsBody[3] // AVCLevelIndication
    avcC[4] = 0xff // lengthSizeMinusOne = 3 (4B)
    avcC[5] = 0xe1 // numOfSequenceParameterSets = 1
    view.setUint16(6, spsBody.length)
    avcC.set(spsBody, 8)
    const off = 8 + spsBody.length
    avcC[off] = hasPps ? 1 : 0 // numOfPictureParameterSets
    if (hasPps) {
      view.setUint16(off + 1, ppsBody.length)
      avcC.set(ppsBody, off + 3)
    }
    return avcC
  }

  /** 诊断信息（供 OSD 显示） */
  get stats() {
    return {
      codec: this.codecString,
      videoCodec: this.videoCodec,
      configured: this.configured,
      decodeQueue: this.decoder?.decodeQueueSize ?? 0,
      renderQueue: this.renderQueue.length,
    }
  }
}
