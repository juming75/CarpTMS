/**
 * WebCodecs 低延迟 H.264 播放器（WebSocket 裸流主路径，对标业界一流监控 web 端）
 *
 * 与 MSE 路径的对比：
 * - MSE：NALU → 现场封装 fMP4 → SourceBuffer → <video>，链路长、延迟大（缓冲 1-3s），
 *   且 sourceopen/codec 协商环节多，是历史"解码一直存在问题"的主要来源。
 * - WebCodecs：NALU → AVCC → VideoDecoder（浏览器硬件解码）→ VideoFrame → canvas，
 *   无容器封装开销，帧级控制（丢帧追帧、延迟上限），典型延迟 <300ms。
 *
 * 兼容性策略：WebCodecsPlayer.isSupported() 为 false（Safari <16.4 等）时，
 * 调用方回退 H264MsePlayer。
 *
 * 仅支持 H.264（JT1078 车载终端主流编码）。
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
    this.pendingKey = null
    this.fuA.reset()
    this.nextTsUs = 0
    this.errorCount = 0
  }

  /** 喂入 WebSocket 原始数据（AnnexB 或裸 NALU） */
  feed(rawData: ArrayBuffer) {
    const data = new Uint8Array(rawData)
    const nals = splitNalUnits(data)
    for (const nal of nals) {
      for (const expanded of expandRtpContainer(nal, this.fuA, this.stapA)) {
        this.processNal(expanded)
      }
    }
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

  /** 配置/重配置 VideoDecoder（需要 SPS 构建 codec + avcC description） */
  private tryConfigure(): boolean {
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

  private reconfigure() {
    this.configured = false
    this.tryConfigure()
  }

  /** NALU → AVCC（4B 长度前缀）→ EncodedVideoChunk 解码 */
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
      configured: this.configured,
      decodeQueue: this.decoder?.decodeQueueSize ?? 0,
      renderQueue: this.renderQueue.length,
    }
  }
}
