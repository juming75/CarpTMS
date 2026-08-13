/**
 * H264/H265 AnnexB → MSE (Media Source Extensions) 解码播放器
 *
 * 接收来自 JT1078 的原始 H264 AnnexB 码流（00 00 00 01 NAL 分隔），
 * 自动提取 SPS/PPS 构建 fMP4 初始化段，实时封装为 fMP4 片段，
 * 通过 MSE SourceBuffer 推送到 <video> 元素实现硬件解码渲染。
 *
 * 支持特性：
 * - FU-A 分片重组（类型28）
 * - STAP-A 聚合包展开（类型24）
 * - 博实结终端裸 NALU 兼容
 * - 自动重连和错误恢复
 * - H.265/HEVC 支持（VPS/SPS/PPS + hvcC + hvc1 box）
 * - AV1 支持（OBU_SEQUENCE_HEADER + av1C + av01 box）
 *
 * 回退方案：如果 MSE 不可用（Safari 旧版），回退到 WebCodecs VideoDecoder。
 */

import { isVideoDebug, vlog, vwarn } from './videoDebug'
import {
  H265NalType,
  buildH265CodecString,
  buildHvcC,
  getH265NalType,
  isH265KeyFrame,
  parseH265NaluUnits,
  stripStartCode as stripH265StartCode,
} from './h265Parse'
import {
  Av1ObuType,
  buildAv1C,
  buildAv1CodecString,
  getAv1FrameType,
  parseAv1ObuUnits,
} from './av1Parse'

/** videoDebug 排障辅助：调试状态挂载在 window 上，仅调试开关开启时读写 */
declare global {
  interface Window {
    __firstSegHex?: string
    __initSegHex?: string
    __mseDebug?: Array<Record<string, unknown>>
    __invalidNalTypes?: Set<number>
    __feedDump?: { count: number }
  }
}

/**
 * Phase 3 修复：解码器锁（async-aware Promise 队列）
 *
 * 保护 H264MsePlayer.feed() 不在同一 player 实例上被并发调用。
 * 使用 Promise 链式队列替代同步锁，正确支持 async/await 链式调用。
 * 当多个 WebSocket 消息意外路由到同一播放器时，Lock 串行化喂帧操作，
 * 防止 FU-A 重组器/STAP-A 解析器的内部状态跨流交错。
 */
class FeedLock {
  private queue: Promise<void> = Promise.resolve()

  async acquire<T>(fn: () => Promise<T> | T): Promise<T> {
    let result: T
    let error: unknown
    let hasError = false

    // 将 fn 排入 Promise 队列，确保串行执行
    this.queue = this.queue.then(async () => {
      try {
        result = await fn()
      } catch (e) {
        error = e
        hasError = true
      }
    })

    await this.queue

    if (hasError) {
      throw error!
    }
    return result!
  }
}

/** FU-A 分片重组器 */
class FuAReassembler {
  private currentNalu: Uint8Array | null = null
  private currentNaluType: number = 0
  private inProgress = false

  processFuA(nalData: Uint8Array): Uint8Array | null {
    if (nalData.length < 3) {
      console.warn('[FU-A] Invalid FU-A: too short')
      return null
    }

    // FU-A 头结构:
    // FU indicator (1B): [forbidden_zero(1)][nal_ref_idc(2)][fu_type(5)=28]
    // FU header (1B):    [start_bit(1)][end_bit(1)][reserved(1)][original_nal_type(5)]
    // FU payload:        NALU 数据（不含原始 NALU 头）

    const fuIndicator = nalData[0]
    const fuHeader = nalData[1]
    const startBit = (fuHeader >> 7) & 0x01
    const endBit = (fuHeader >> 6) & 0x01
    const originalNalType = fuHeader & 0x1f

    if (startBit === 1) {
      // 开始新的 NALU 重组
      this.inProgress = true
      this.currentNaluType = originalNalType

      // 构造原始 NALU 头：保留 forbidden_zero 和 nal_ref_idc
      const newHeader = (fuIndicator & 0xe0) | originalNalType
      this.currentNalu = new Uint8Array([newHeader])
      // 追加 FU-A payload（跳过 FU indicator 和 FU header）
      this.currentNalu = this.concatUint8Array(this.currentNalu, nalData.slice(2))
    } else if (this.inProgress && this.currentNalu) {
      // 继续重组
      this.currentNalu = this.concatUint8Array(this.currentNalu, nalData.slice(2))
    } else {
      // continuation 片段在前一个 start 片段丢失时到达（UDP 丢包/乱序/通道切换）
      // 不再警告（高频触发会污染控制台），改为 debug 级别 + 自动重置状态以接收下一个 NALU
      vlog('[FU-A] Received continuation without start (dropped/reset state)')
      this.currentNalu = null
      this.currentNaluType = 0
      this.inProgress = false
      return null
    }

    if (endBit === 1 && this.currentNalu) {
      // 结束分片：返回完整的 NALU（无起始码，与 splitNalUnits 保持一致）
      this.inProgress = false
      const result = this.currentNalu
      this.currentNalu = null
      vlog(`[FU-A] Reassembled NALU: type=${this.currentNaluType}, len=${result.length}`)
      return result
    }

    return null
  }

  reset() {
    this.currentNalu = null
    this.currentNaluType = 0
    this.inProgress = false
  }

  private concatUint8Array(a: Uint8Array, b: Uint8Array): Uint8Array {
    const result = new Uint8Array(a.length + b.length)
    result.set(a, 0)
    result.set(b, a.length)
    return result
  }
}

/** STAP-A 聚合包解析器 */
class StapAParser {
  parse(stapData: Uint8Array): Uint8Array[] {
    const result: Uint8Array[] = []
    let offset = 0

    while (offset + 2 <= stapData.length) {
      // 读取 NALU 长度（2字节大端）
      const naluLen = (stapData[offset] << 8) | stapData[offset + 1]

      if (naluLen === 0) {
        // 长度字段为 0：尝试跳过 1 字节继续解析（容忍部分截断的 STAP-A）
        vlog('[STAP-A] Zero NALU length at offset ' + offset + ', skipping 1 byte')
        offset += 1
        continue
      }

      if (offset + 2 + naluLen > stapData.length) {
        // 长度字段越界（截断/畸形包）：不再警告+break，
        // 改为 debug + 跳过 1 字节尝试继续解析剩余 NALU，避免因单个损坏长度导致整包丢失
        vlog(
          `[STAP-A] NALU length ${naluLen} exceeds buffer (offset=${offset}, remain=${
            stapData.length - offset - 2
          }), skipping 1 byte to recover`,
        )
        offset += 1
        continue
      }

      offset += 2
      const naluData = stapData.slice(offset, offset + naluLen)
      offset += naluLen

      if (naluData.length > 0) {
        const nalType = naluData[0] & 0x1f
        if ((1 <= nalType && nalType <= 12) || (14 <= nalType && nalType <= 31)) {
          // 返回无起始码的NALU（与 splitNalUnits 保持一致）
          result.push(naluData)
        }
      }
    }

    vlog(`[STAP-A] Parsed ${result.length} NALUs`)
    return result
  }
}

export class H264MsePlayer {
  private videoEl: HTMLVideoElement
  private mediaSource: MediaSource | null = null
  private sourceBuffer: SourceBuffer | null = null
  private queue: ArrayBuffer[] = []
  private updating = false
  private sps: Uint8Array | null = null
  private pps: Uint8Array | null = null
  /** H.265 专用：VPS（H.264 无此参数集） */
  private vps: Uint8Array | null = null
  /** AV1 专用：OBU_SEQUENCE_HEADER（含 OBU header，用于构建 av1C box） */
  private av1SeqHeader: Uint8Array | null = null
  /** 当前视频编码：H.264（默认）/ H.265 / AV1；决定 fMP4 init segment 与 NALU/OBU 解析方式 */
  private videoCodec: 'H264' | 'H265' | 'AV1' = 'H264'
  private initSegmentBuilt = false
  private pendingIdr: Uint8Array | null = null // 🔥 缓存首个关键帧，用于sourceopen延迟到达后重放
  private bufferedPFrames: Uint8Array[] = [] // 缓存SPS/PPS未就绪时到达的P帧，init segment就绪后重放
  private static readonly MAX_BUFFERED_P_FRAMES = 60 // 最多缓存60帧（约2秒@30fps）
  private codecString = 'avc1.42001E'
  private started = false
  private _sourceOpenFired = false // 追踪 sourceopen 事件是否已触发
  private _mseCheckCount = 0 // ensureMseReady 检查计数（限频日志）
  private _firstSegHexSaved = false // 是否已保存首个 segment hex

  /** fMP4 segment sequence counter */
  private mfhdSequence = 1
  /** fMP4 decode time in timescale units (90kHz) */
  private nextDecodeTime = 0

  /** 帧回调（供外部跟踪统计） */
  onFrame?: (type: string, size: number) => void

  /** FU-A 分片重组器 */
  private fuAReassembler = new FuAReassembler()
  /** STAP-A 解析器 */
  private stapAParser = new StapAParser()

  /** 错误计数（用于触发重建） */
  private errorCount = 0
  /** 最大错误次数（超过后重建 MSE 管道） */
  private maxErrors = 5

  /** Phase 4 修复：喂帧串行化锁 */
  private feedLock = new FeedLock()

  constructor(videoEl: HTMLVideoElement) {
    this.videoEl = videoEl
  }

  /** 设置视频编码类型（需在 feed() 之前调用） */
  setVideoCodec(codec: 'H264' | 'H265' | 'AV1') {
    if (this.videoCodec === codec) return
    this.videoCodec = codec
    // 切换编码时重置参数集，避免旧参数集污染新流
    this.sps = null
    this.pps = null
    this.vps = null
    this.av1SeqHeader = null
    this.initSegmentBuilt = false
  }

  /** 参数集是否就绪（H.264 需 SPS/PPS，H.265 需 VPS/SPS/PPS，AV1 需 OBU_SEQUENCE_HEADER） */
  private isParamsReady(): boolean {
    if (this.videoCodec === 'AV1') return !!this.av1SeqHeader
    if (this.videoCodec === 'H265') return !!this.vps && !!this.sps && !!this.pps
    return !!this.sps && !!this.pps
  }

  /** 启动 MSE 管道 */
  start() {
    if (this.started) return
    this.started = true

    this.mediaSource = new MediaSource()
    this.videoEl.src = URL.createObjectURL(this.mediaSource)

    // sourceopen 事件在 MediaSource 状态变为 'open' 时触发
    // 🔥 关键修复：如果 GOP 数据在 sourceopen 之前到达，SPS/PPS 已被存储但 init segment 未构建，
    //    导致第一个关键帧被 appendFrame() 静默丢弃。现在在 sourceopen 时主动重试 init 构建并重放缓存帧。
    this.mediaSource.addEventListener('sourceopen', () => {
      this._sourceOpenFired = true
      vlog('[MSE] MediaSource opened', {
        codec: this.videoCodec,
        hasVps: !!this.vps,
        hasSps: !!this.sps,
        hasPps: !!this.pps,
        hasPendingIdr: !!this.pendingIdr,
        initBuilt: this.initSegmentBuilt,
      })
      const paramsReady = this.isParamsReady()
      if (paramsReady && this.mediaSource && this.mediaSource.readyState === 'open') {
        this.createSourceBuffer()
        // 如果 init segment 还没构建（数据先于 sourceopen 到达），立即构建
        if (!this.initSegmentBuilt && this.sourceBuffer) {
          this.tryBuildInitSegment()
        }
        // 重放因 sourceopen 延迟而被丢弃的关键帧
        if (this.pendingIdr && this.initSegmentBuilt && this.sourceBuffer) {
          vlog('[MSE] Replaying pending IDR frame')
          const idr = this.pendingIdr
          this.pendingIdr = null
          this.appendFrame(idr, true)
          this.onFrame?.('I', idr.length)
        }
      }
    })

    // [DEBUG] video 元素错误事件
    this.videoEl.addEventListener('error', () => {
      console.error('[MSE] video error:', {
        code: this.videoEl.error?.code,
        message: this.videoEl.error?.message,
        networkState: this.videoEl.networkState,
        readyState: this.videoEl.readyState,
      })
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({
          ev: 'videoError',
          code: this.videoEl.error?.code,
          msg: this.videoEl.error?.message,
          t: Date.now(),
        })
      }
    })

    // video readyState 变化（解码成功的关键信号，仅 debug 开关下输出）
    this.videoEl.addEventListener('loadedmetadata', () => {
      vlog(
        '[MSE] loadedmetadata: videoWidth=' +
          this.videoEl.videoWidth +
          'x' +
          this.videoEl.videoHeight,
      )
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({
          ev: 'loadedmetadata',
          w: this.videoEl.videoWidth,
          h: this.videoEl.videoHeight,
          t: Date.now(),
        })
      }
    })

    // MediaSource 状态变化（仅 debug 开关下输出）
    this.mediaSource.addEventListener('sourceended', () => {
      vwarn('[MSE] MediaSource sourceended')
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({ ev: 'sourceended', t: Date.now() })
      }
    })
    this.mediaSource.addEventListener('sourceclose', () => {
      vwarn('[MSE] MediaSource sourceclose')
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({ ev: 'sourceclose', t: Date.now() })
      }
    })

    // 🔥 保底：如果 sourceopen 事件丢失，3 秒后强制检查并初始化
    setTimeout(() => {
      const paramsReady = this.isParamsReady()
      if (!this._sourceOpenFired && this.mediaSource && paramsReady) {
        console.warn('[MSE] 3s timeout: sourceopen never fired! Checking readyState...', {
          state: this.mediaSource.readyState,
        })
        if (this.mediaSource.readyState === 'open') {
          console.warn('[MSE] MediaSource is open but event was missed, forcing init')
          this.createSourceBuffer()
          this.tryBuildInitSegment()
          if (this.pendingIdr && this.initSegmentBuilt && this.sourceBuffer) {
            const idr = this.pendingIdr
            this.pendingIdr = null
            this.appendFrame(idr, true)
            this.onFrame?.('I', idr.length)
          }
        }
      }
    }, 3000)
  }

  /**
   * 🔥 保底初始化：在 feed() 中每次检查 MSE 管道是否就绪
   * 解决 sourceopen 事件丢失或不触发的问题
   * 3 路摄像头同时打开时，Chrome 可能漏掉某些 sourceopen 事件
   */
  private ensureMseReady(): void {
    // 已初始化完成，跳过
    if (this.sourceBuffer || this.initSegmentBuilt) return
    // 前置条件不满足（参数集未就绪）
    if (!this.mediaSource || !this.isParamsReady()) return

    const state = this.mediaSource.readyState
    if (state !== 'open') {
      // sourceopen 仍未触发，定期打印状态（限频：每100次检查打一次）
      this._mseCheckCount++
      if (this._mseCheckCount % 100 === 1) {
        console.warn(
          `[MSE] Waiting for sourceopen (readyState=${state}, check #${this._mseCheckCount})`,
        )
      }
      return
    }

    // readyState === 'open' 但 sourceopen 事件被吞了！
    console.warn(
      '[MSE] Auto-init: readyState=open but sourceopen was missed, forcing pipeline setup',
    )
    this.createSourceBuffer()
    this.tryBuildInitSegment()
    if (this.pendingIdr && this.initSegmentBuilt && this.sourceBuffer) {
      const idr = this.pendingIdr
      this.pendingIdr = null
      this.appendFrame(idr, true)
      this.onFrame?.('I', idr.length)
    }
  }

  /** 创建 SourceBuffer（延迟到参数集到达后调用） */
  private createSourceBuffer() {
    if (!this.mediaSource || !this.isParamsReady()) return
    if (this.sourceBuffer) return // 已创建

    this.codecString = this.buildCodecString()
    vlog('[MSE] Creating SourceBuffer with codec:', this.codecString)

    // [v14 Fallback] If the device's codec string is not supported, try common fallbacks
    let mime = `video/mp4; codecs="${this.codecString}"`
    let supported = MediaSource.isTypeSupported(mime)
    if (!supported) {
      console.warn(`[MSE] Codec ${this.codecString} not supported, trying fallbacks...`)
      const fallbacks =
        this.videoCodec === 'H265'
          ? ['hvc1.1.6.L93.B0', 'hev1.1.6.L93.B0', 'hvc1.1.6.L120.B0', 'hev1.1.6.L120.B0']
          : this.videoCodec === 'AV1'
            ? ['av01.0.05M.08', 'av01.0.08M.08', 'av01.0.04M.08', 'av01.0.15M.10']
            : ['avc1.4D4029', 'avc1.640028', 'avc1.42001E', 'avc3.640028']
      for (const fb of fallbacks) {
        const fbMime = `video/mp4; codecs="${fb}"`
        if (MediaSource.isTypeSupported(fbMime)) {
          console.warn(`[MSE] Using fallback codec: ${fb} (was ${this.codecString})`)
          this.codecString = fb
          mime = fbMime
          supported = true
          break
        }
      }
      if (!supported) {
        console.error(`[MSE] No codec supported! Device codec=${this.codecString}`)
      }
    }

    // [DEBUG] 持久化诊断信息（不受 console 100 条窗口限制）
    const dbg = (window.__mseDebug = window.__mseDebug || [])
    const hex = (a: Uint8Array | null, n: number) =>
      a
        ? Array.from(a.slice(0, n))
            .map((b) => b.toString(16).padStart(2, '0'))
            .join('')
        : ''
    dbg.push({
      ev: 'createSB',
      codec: this.codecString,
      mime,
      supported,
      spsHex: hex(this.sps, 24),
      spsLen: this.sps?.length || 0,
      ppsHex: hex(this.pps, 12),
      ppsLen: this.pps?.length || 0,
      av1SeqHex: hex(this.av1SeqHeader, 24),
      av1SeqLen: this.av1SeqHeader?.length || 0,
      t: Date.now(),
    })

    try {
      this.sourceBuffer = this.mediaSource.addSourceBuffer(mime)
      this.sourceBuffer.mode = 'sequence'
      this.sourceBuffer.addEventListener('updateend', () => this.onUpdateEnd())
      this.sourceBuffer.addEventListener('error', (e) => {
        console.error('[MSE] SourceBuffer error:', e)
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({ ev: 'sbError', t: Date.now() })
      })
      dbg.push({ ev: 'sbCreated', t: Date.now() })
    } catch (err) {
      console.error('[MSE] addSourceBuffer failed:', err)
      dbg.push({ ev: 'sbFail', msg: String(err), t: Date.now() })
    }
  }

  /** 停止管道 */
  stop() {
    this.started = false
    if (this.mediaSource && this.mediaSource.readyState === 'open') {
      try {
        this.mediaSource.endOfStream()
      } catch {}
    }
    URL.revokeObjectURL(this.videoEl.src)
    this.mediaSource = null
    this.sourceBuffer = null
    this.sps = null
    this.pps = null
    this.vps = null
    this.av1SeqHeader = null
    this.pendingIdr = null
    this.bufferedPFrames = []
    this.initSegmentBuilt = false
    this.queue = []
    this.updating = false
    this.mfhdSequence = 1
    this.nextDecodeTime = 0
    this.errorCount = 0
    // 重置 FU-A 重组器状态
    this.fuAReassembler.reset()
  }

  /** 喂入原始视频数据（H.264 或 H.265，由 videoCodec 决定解析路径） */
  async feed(rawData: ArrayBuffer) {
    await this.feedLock.acquire(() => {
      // 🔥 每次喂帧时检查 MSE 管道是否就绪（保底 sourceopen 事件丢失）
      this.ensureMseReady()
      const data = new Uint8Array(rawData)
      // 诊断：dump 前 5 帧的前 64 字节（仅 videoDebug 开关开启时）
      if (isVideoDebug()) {
        const win = window
        win.__feedDump = win.__feedDump || { count: 0 }
        if (win.__feedDump.count < 5) {
          const hex = Array.from(data.slice(0, Math.min(64, data.length)))
            .map((b) => b.toString(16).padStart(2, '0'))
            .join(' ')
          const hasAnnexB =
            data[0] === 0 && data[1] === 0 && (data[2] === 1 || (data[2] === 0 && data[3] === 1))
          const firstByte = data[0]?.toString(16).padStart(2, '0')
          const guessedType =
            data[0] !== undefined
              ? this.videoCodec === 'H265'
                ? (data[0] >> 1) & 0x3f
                : this.videoCodec === 'AV1'
                  ? (data[0] >> 3) & 0x0f
                  : data[0] & 0x1f
              : -1
          vlog(
            `[FEED-DUMP #${win.__feedDump.count}] codec=${this.videoCodec} len=${data.length} ` +
              `first64=[${hex}] hasAnnexB=${hasAnnexB} ` +
              `firstByte=0x${firstByte} (NAL type guess=${guessedType})`,
          )
          win.__feedDump.count++
        }
      }

      // AV1：走 OBU 解析路径（无起始码，OBU header 1 字节，type = (b0>>3)&0x0F）
      if (this.videoCodec === 'AV1') {
        this.processAv1Data(data)
        return
      }

      // H.265：走 H.265 解析路径（NAL 头 2 字节，type = (b0>>1)&0x3F）
      if (this.videoCodec === 'H265') {
        const nalus = parseH265NaluUnits(data)
        for (const nalu of nalus) {
          this.processH265Nal(nalu.raw)
        }
        return
      }

      // H.264：保持原逻辑（含 FU-A/STAP-A 展开）
      const nals = this.splitNalUnits(data)
      for (const nal of nals) {
        const processedNals = this.processRtpContainer(nal)
        for (const processedNal of processedNals) {
          this.processNal(processedNal)
        }
      }
    })
  }

  /**
   * H.265 NALU 处理（与 H.264 processNal 对应）。
   *
   * H.265 NAL 头 2 字节，NAL type 在 byte[0] 的 bit6-1。
   * 参数集：VPS=32 / SPS=33 / PPS=34；关键帧：IDR_W_RADL=19 / IDR_N_LP=20。
   * 复用 H.264 的 appendFrame / tryBuildInitSegment / buildFmp4Segment 链路，
   * 仅 init segment 内部按 codec 构建 hvc1+hvcC 或 avc1+avcC。
   */
  private processH265Nal(nal: Uint8Array) {
    if (nal.length < 2) return
    const body = stripH265StartCode(nal)
    if (body.length < 2) return
    const nalType = getH265NalType(body)

    switch (nalType) {
      case H265NalType.VPS_NUT: {
        this.vps = new Uint8Array(body)
        vlog(`[NAL H265] ACCEPT VPS (${body.length}B)`)
        this.tryBuildInitSegment()
        return
      }
      case H265NalType.SPS_NUT: {
        this.sps = new Uint8Array(body)
        vlog(`[NAL H265] ACCEPT SPS (${body.length}B)`)
        this.tryBuildInitSegment()
        return
      }
      case H265NalType.PPS_NUT: {
        this.pps = new Uint8Array(body)
        vlog(`[NAL H265] ACCEPT PPS (${body.length}B)`)
        this.tryBuildInitSegment()
        return
      }
      case H265NalType.PREFIX_SEI:
      case H265NalType.SUFFIX_SEI:
        return
    }

    // 视频帧（IDR=19/20, CRA=21, 非关键帧=0..9）
    const isKeyFrame = isH265KeyFrame(nalType)
    if (!isKeyFrame && nalType > 31) return // 非帧类型 NALU 直接跳过

    // 关键帧到达时重置 FU-A 重组器
    if (isKeyFrame) {
      this.fuAReassembler.reset()
    }

    vlog(`[NAL H265] Video frame: type=${nalType}, isKey=${isKeyFrame}, len=${nal.length}`)

    if (isKeyFrame && this.vps && this.sps && this.pps && !this.initSegmentBuilt) {
      this.tryBuildInitSegment()
    }

    // 参数集未就绪：缓存帧等待
    if (!this.vps || !this.sps || !this.pps) {
      if (this.bufferedPFrames.length < H264MsePlayer.MAX_BUFFERED_P_FRAMES) {
        this.bufferedPFrames.push(new Uint8Array(nal))
      }
      return
    }

    // 入队解码
    if (this.appendFrame(nal, isKeyFrame)) {
      this.onFrame?.(isKeyFrame ? 'I' : 'P', nal.length)
    }
  }

  /**
   * AV1 OBU 处理（与 H.264 processNal / H.265 processH265Nal 对应）。
   *
   * AV1 使用 OBU 而非 NALU，参数集为 OBU_SEQUENCE_HEADER(1)。
   * 一次 feed() 通常是一个 access unit（TD + 可选 SEQ_HEADER + FRAME），
   * 故将整段 OBU 数据作为一个 fMP4 sample 封装（与 AVC/HVC 逐 NALU 不同）。
   *
   * 关键帧判定：从 OBU_FRAME/OBU_FRAME_HEADER payload 解析 frame_type，
   * KEY_FRAME(0)/INTRA_ONLY_FRAME(2) 视为关键帧。
   */
  private processAv1Data(data: Uint8Array) {
    const units = parseAv1ObuUnits(data)
    let hasFrame = false
    let isKeyFrame = false
    for (const unit of units) {
      if (unit.type === Av1ObuType.SequenceHeader) {
        if (this.av1SeqChanged(unit.data)) {
          this.av1SeqHeader = new Uint8Array(unit.data)
          vlog(`[NAL AV1] ACCEPT SequenceHeader (${unit.data.length}B)`)
          this.tryBuildInitSegment()
        }
      } else if (unit.type === Av1ObuType.Frame || unit.type === Av1ObuType.FrameHeader) {
        hasFrame = true
        const ft = getAv1FrameType(unit.data)
        if (ft === 0 || ft === 2) isKeyFrame = true
      }
    }

    if (!hasFrame) return // 仅含序列头/分隔符

    if (isKeyFrame) this.fuAReassembler.reset()
    vlog(`[NAL AV1] Video frame: isKey=${isKeyFrame}, len=${data.length}`)

    if (isKeyFrame && this.av1SeqHeader && !this.initSegmentBuilt) {
      this.tryBuildInitSegment()
    }

    // 参数集未就绪：缓存帧等待
    if (!this.av1SeqHeader) {
      if (this.bufferedPFrames.length < H264MsePlayer.MAX_BUFFERED_P_FRAMES) {
        this.bufferedPFrames.push(new Uint8Array(data))
      }
      return
    }

    // 入队解码（整段 access unit 作为一个 sample）
    if (this.appendFrame(data, isKeyFrame)) {
      this.onFrame?.(isKeyFrame ? 'I' : 'P', data.length)
    }
  }

  /** 比较 AV1 序列头是否变化（用于判断是否需要重建 init segment） */
  private av1SeqChanged(incoming: Uint8Array): boolean {
    if (!this.av1SeqHeader) return true
    if (this.av1SeqHeader.length !== incoming.length) return true
    for (let i = 0; i < incoming.length; i++) {
      if (this.av1SeqHeader[i] !== incoming[i]) return true
    }
    return false
  }

  /** 处理 RTP 容器类型（FU-A/FU-B/STAP-A） */
  private processRtpContainer(nal: Uint8Array): Uint8Array[] {
    if (nal.length === 0) return []

    const nalType = nal[0] & 0x1f

    switch (nalType) {
      case 28: // FU-A
      case 29: // FU-B
        // splitNalUnits 返回的是无起始码的裸NALU，直接传入重组器
        const reassembled = this.fuAReassembler.processFuA(nal)
        if (reassembled) {
          return [reassembled]
        }
        return []

      case 24: // STAP-A (Single-Time Aggregation Packet)
        // 严禁参考 FU-A 结构！STAP-A 没有 FU indicator 和 FU header
        // STAP-A 真实结构 (RFC 3984 §5.7.1):
        //   [NALU 头(1B)] [NALU1 长度(2B)] [NALU1 数据] [NALU2 长度(2B)] [NALU2 数据] ...
        // v10 修复：之前 slice(3) 把 NALU1 长度当 FU 头吃掉了，导致 SPS/PPS 整个被截断
        //   后果：avcC 中的 SPS 仅剩 18 字节（实际 20-30+），PPS 剩 5 字节（实际 4-8）
        //   浏览器 avcC 校验失败 → 拒绝解码 → 所有 P 帧被丢弃
        if (nal.length >= 3) {
          const stapBody = nal.slice(1) // 只跳过 NALU 头(1B)
          return this.stapAParser.parse(stapBody)
        }
        return []

      default:
        return [nal]
    }
  }

  /** 拆分 AnnexB 格式的 NAL 单元 (00 00 00 01 或 00 00 01 分隔) */
  private splitNalUnits(data: Uint8Array): Uint8Array[] {
    const nals: Uint8Array[] = []
    let start = 0
    // 标记是否已找到过起始码（用于跳过第一个起始码之前的数据）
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
            // 上一个 NALU: 从 start 到 i（起始码开始位置），不包含起始码
            nals.push(data.slice(start, i))
          }
          start = i + scLen
          foundFirst = true
          i += scLen - 1
        }
      }
    }
    // 最后一个 NAL
    if (start < data.length) {
      nals.push(data.slice(start))
    }

    // [v13 防御层 🔴 大幅收紧] 裸 NALU 拼接检测
    //
    // v12 的致命问题：切分条件过于宽松 → RBSP内部字节 0x67/0x68 概率极高 (1/256)，
    // 每个 P 帧 (1~5KB) 里都能切出 10+ 个"伪 SPS/PPS"，把合法 SPS 覆盖成非法 codec。
    //
    // v13 新策略：**除非满足所有条件，否则绝对不乱切！**
    //  前置 A: 总长 < 512 字节（IDR/P帧几乎都>1KB，>512B 直接判定为切片，不切！）
    //  前置 B: 首 NAL type 必须是 7(SPS) — 只有 SPS→PPS→IDR 这种"参数集裸拼接"才需要切
    //  边界1 SPS=0x67: 下3字节 profile+compat+level 必须合法（profile∈WHITELIST, level∈[0,62]）
    //  边界2 PPS=0x68: 后续长度必须 <32 字节（下个边界到当前距离）
    //  边界3 IDR: 切出的长度必须 >=128 字节（IDR 切片不可能很小）
    // ================================================================
    if (nals.length === 1 && nals[0].length > 4) {
      const singleNalu = nals[0]
      const headerByte = singleNalu[0]
      const nalType = headerByte & 0x1f
      const forbiddenZero = (headerByte >> 7) & 0x01
      const rbsp = singleNalu.slice(1)
      const LEGAL = new Set([
        44, 66, 77, 83, 86, 88, 100, 103, 110, 118, 122, 126, 128, 134, 138, 139, 244,
      ])

      // 🔴 前置 A + B: 严格！必须首NAL=SPS 且总长 < 512
      if (forbiddenZero === 0 && nalType === 7 && singleNalu.length < 512 && rbsp.length > 8) {
        // 先确认"原 SPS"本身是合法的 — 不合法说明整条数据就不是裸SPS拼接，直接跳过
        const origProfileOk = LEGAL.has(rbsp[0]) // rbsp[0]=profile_idc (紧跟nal header)
        const origLevelOk = rbsp.length >= 3 && rbsp[2] >= 0 && rbsp[2] <= 62
        if (origProfileOk && origLevelOk) {
          const boundaries: number[] = [0]
          for (let i = 4; i < rbsp.length; i++) {
            const b = rbsp[i]
            const fz = (b >> 7) & 0x01
            const nt = b & 0x1f
            if (fz !== 0) continue
            // SPS 边界：必须 profile+level 合法！
            if (b === 0x67 && nt === 7) {
              const remain = rbsp.length - i
              if (remain < 4) continue
              const p = rbsp[i + 1],
                lv = rbsp[i + 3]
              if (LEGAL.has(p) && lv >= 0 && lv <= 62) {
                boundaries.push(i)
                continue
              }
            }
            // PPS 边界：后续至少有 rbsp[i+1] 字节，且总长度到下一个边界或结尾 < 64
            if (b === 0x68 && nt === 8) {
              // 预估长度：到下一个边界 / 结尾 < 64
              let nextB = rbsp.length
              for (let j = i + 3; j < Math.min(rbsp.length, i + 40); j++) {
                const bb = rbsp[j]
                const f = (bb >> 7) & 1
                const n = bb & 0x1f
                if (
                  f === 0 &&
                  ((bb === 0x67 && n === 7 && LEGAL.has(rbsp[j + 1] || 0)) ||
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
            // IDR 边界：nal_ref_idc>=2 (0x45/0x65) 且预估长度 >= 128
            if (nt === 5 && (b & 0x60) >= 0x40) {
              const segLen = rbsp.length - i
              if (segLen >= 128) {
                boundaries.push(i)
                continue
              }
            }
          }

          if (boundaries.length > 1) {
            console.warn(
              `[splitNalUnits] v13: 检测到 ${boundaries.length} 个合法裸NAL边界 (总长=${singleNalu.length}B)`,
            )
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

  /** 处理单个 NAL 单元 */
  private processNal(nal: Uint8Array) {
    if (nal.length === 0) return

    // 验证 NALU 头的有效性
    const forbiddenZero = (nal[0] >> 7) & 0x01
    const nalType = nal[0] & 0x1f

    // 检查非法 NALU 头
    if (forbiddenZero === 1) {
      // 抑制日志：博实结终端偶发 forbidden_zero=1 (通常是帧边界附近)
      return
    }

    // 🔥 关键防御：H.264 standard 车载终端只用以下 9 种 NAL type：
    //   1=non-IDR slice, 5=IDR slice, 6=SEI, 7=SPS, 8=PPS, 9=AUD,
    //   24=STAP-A, 28=FU-A, 29=FU-B
    //
    // NAL type 17-20, 41+ 是 AnnexB 起始码错切产生的"伪 NAL"
    // (RBSP 数据内部的字节被错误地识别为 NAL header)
    //
    // 严格过滤：只接受合法类型
    const VALID_NAL_TYPES = new Set([1, 5, 6, 7, 8, 9, 24, 28, 29])
    if (!VALID_NAL_TYPES.has(nalType)) {
      // 仅记录首次异常 type，避免日志轰炸
      const seen = (window.__invalidNalTypes = window.__invalidNalTypes || new Set())
      if (!seen.has(nalType)) {
        seen.add(nalType)
        console.warn(
          `[NAL] Rejecting invalid NAL type=${nalType}, len=${nal.length}, ` +
            `first bytes: ${Array.from(nal.slice(0, Math.min(8, nal.length)))
              .map((b) => b.toString(16).padStart(2, '0'))
              .join(' ')}`,
        )
      }
      return
    }

    // ================================================================
    // 🔥🔥 v13 关键根因修复：SPS/PPS 严格合法性校验 🔥🔥
    //
    // 之前 v10/v12 的问题：splitNalUnits 的 RBSP 裸边界扫描概率性
    // 把 slice payload 内部的字节 0x67/0x68 误判为 SPS/PPS NAL 头，
    // 生成大量"伪 SPS/PPS"（长度>100字节、profile=FE/E9/B6 等非法值），
    // 反复覆盖合法缓存 → buildCodecString() 输出 "avc1.FE91D2"
    // 非法 codec → addSourceBuffer 静默失败 → 全程黑屏。
    //
    // 现在 4 道闸门：
    //  1) 长度范围（SPS: 6-128B, PPS: 4-32B）
    //  2) H.264 ISO 14496-10 profile_idc 白名单
    //  3) level_idc 合理范围（0=L0.0 ~ 62=L6.2）
    //  4) 已缓存合法 SPS/PPS 时，新值长度突变>1.5x 就拒绝覆盖
    // ================================================================
    const LEGAL_PROFILES = new Set([
      44, 66, 77, 83, 86, 88, 100, 103, 110, 118, 122, 126, 128, 134, 138, 139, 244,
    ])

    if (nalType === 7) {
      // SPS
      const body = this.stripStartCode(nal)
      // 闸门1: 长度范围（body 至少 4 字节: profile+compat+level+seq_id；SPS一般不会>64字节）
      if (body.length < 4 || body.length > 128) {
        console.warn(
          `[NAL v13] REJECT pseudo-SPS: len=${body.length}B (legal 4-128B). first bytes: ${Array.from(
            body.slice(0, Math.min(12, body.length)),
          )
            .map((b) => b.toString(16).padStart(2, '0'))
            .join(' ')}`,
        )
        return
      }
      const profile = body[1] // body[0]=NAL头, body[1]=profile_idc, body[2]=compat, body[3]=level_idc
      const compat = body[2]
      const level = body[3]
      // 闸门2: profile_idc 白名单（FE/E9/B6/5D 等非法值直接丢弃）
      if (!LEGAL_PROFILES.has(profile) && !(profile >= 44 && profile <= 255)) {
        console.warn(
          `[NAL v13] REJECT pseudo-SPS: profile=0x${profile.toString(16)}=${profile} NOT in whitelist. len=${body.length}B`,
        )
        return
      }
      // 闸门3: level_idc 合理范围（0=L0.0 ~ 62=L6.2，允许level=0的设备）
      if (level < 0 || level > 62) {
        console.warn(
          `[NAL v13] REJECT pseudo-SPS: level=0x${level.toString(16)}=${level} out of range [0,62]`,
        )
        return
      }
      // 闸门4: 已有合法 SPS 时，长度差超过 1.5x 拒绝覆盖（防伪 SPS 误替换）
      if (this.sps) {
        const curLen = this.stripStartCode(this.sps).length
        const maxLen = Math.max(curLen, body.length)
        const minLen = Math.min(curLen, body.length)
        if (minLen > 0 && maxLen / minLen > 1.5) {
          console.warn(
            `[NAL v13] REJECT pseudo-SPS: len jump ${curLen}→${body.length} (>1.5x). Keeping valid cached one.`,
          )
          return
        }
      }

      const spsHex = Array.from(nal.slice(0, Math.min(32, nal.length)))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join(' ')
      vlog(
        `[NAL] ACCEPT SPS (${nal.length}B) profile=0x${profile.toString(16)}=${profile} level=0x${level.toString(16)}=${level} compat=0x${compat.toString(16)} hex: ${spsHex}`,
      )
      this.sps = nal
      this.tryBuildInitSegment()
      return
    }

    if (nalType === 8) {
      // PPS
      const body = this.stripStartCode(nal)
      // 闸门1: 长度范围（PPS一般2-32字节）
      if (body.length < 2 || body.length > 64) {
        console.warn(`[NAL v13] REJECT pseudo-PPS: len=${body.length}B (legal 2-64B)`)
        return
      }
      // 闸门2: 已有合法 PPS 时，长度差 > 1.5x 拒绝覆盖
      if (this.pps) {
        const curLen = this.stripStartCode(this.pps).length
        const maxLen = Math.max(curLen, body.length)
        const minLen = Math.min(curLen, body.length)
        if (minLen > 0 && maxLen / minLen > 1.5) {
          console.warn(
            `[NAL v13] REJECT pseudo-PPS: len jump ${curLen}→${body.length} (>1.5x). Keeping valid cached one.`,
          )
          return
        }
      }
      const ppsHex = Array.from(nal.slice(0, Math.min(16, nal.length)))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join(' ')
      vlog(`[NAL] ACCEPT PPS (${nal.length}B) hex: ${ppsHex}`)
      this.pps = nal
      this.tryBuildInitSegment()
      return
    }
    if (nalType === 6) {
      vlog(`[NAL] SEI (${nal.length} bytes), skipping`)
      return // SEI, skip
    }
    if (nalType === 9) {
      return // Access Unit Delimiter, skip (silent)
    }

    // 跳过其他非视频帧类型
    if (nalType >= 10 && nalType <= 12) {
      return // EndOfSequence, EndOfStream, Filler - skip
    }
    if (nalType >= 13 && nalType <= 15) {
      return // SPS-Ext, Prefix, SubsetSPS - skip
    }

    // 视频帧 (1=非IDR, 5=IDR)
    const isKeyFrame = nalType === 5

    // 关键帧到达时重置FU-A重组器，防止流切换时跨流分片污染
    if (isKeyFrame) {
      this.fuAReassembler.reset()
    }

    vlog(`[NAL] Video frame: type=${nalType}, isKey=${isKeyFrame}, len=${nal.length}`)

    if (isKeyFrame && this.sps && this.pps && !this.initSegmentBuilt) {
      this.tryBuildInitSegment()
    }

    // 如果没有 SPS/PPS，缓存P帧等待参数集（关键帧由pendingIdr处理）
    if (!this.sps || !this.pps) {
      if (!isKeyFrame && this.bufferedPFrames.length < H264MsePlayer.MAX_BUFFERED_P_FRAMES) {
        this.bufferedPFrames.push(new Uint8Array(nal))
        if (this.bufferedPFrames.length === H264MsePlayer.MAX_BUFFERED_P_FRAMES) {
          console.warn(`[NAL] P帧缓冲区已满(${this.bufferedPFrames.length}帧)，后续P帧将丢弃`)
        }
      } else if (isKeyFrame) {
        // 关键帧无SPS/PPS时也缓存，等待参数集到达
        if (this.bufferedPFrames.length < H264MsePlayer.MAX_BUFFERED_P_FRAMES) {
          this.bufferedPFrames.push(new Uint8Array(nal))
        }
      }
      return
    }

    // 🔥 修复：只有帧真正入队时才触发 onFrame（避免 init 未就绪时的"幻觉 FPS"）
    if (this.appendFrame(nal, isKeyFrame)) {
      this.onFrame?.(isKeyFrame ? 'I' : 'P', nal.length)
    }
  }

  /** 尝试构建 fMP4 初始化段 */
  private tryBuildInitSegment() {
    if (this.initSegmentBuilt) return
    // 参数集未就绪（H.264 需 SPS/PPS，H.265 需 VPS/SPS/PPS，AV1 需序列头）
    if (!this.isParamsReady()) return
    if (!this.mediaSource || this.mediaSource.readyState !== 'open') return

    // [诊断日志] 完整管线状态（仅 videoDebug 开关下输出）
    vlog('[MSE] Pipeline diagnostic:', {
      codec: this.videoCodec,
      vps: !!this.vps,
      sps: !!this.sps,
      pps: !!this.pps,
      av1SeqHeader: !!this.av1SeqHeader,
      vpsLen: this.vps?.length || 0,
      spsLen: this.sps?.length || 0,
      ppsLen: this.pps?.length || 0,
      av1SeqLen: this.av1SeqHeader?.length || 0,
      initSegmentBuilt: this.initSegmentBuilt,
      sourceBuffer: !!this.sourceBuffer,
      codecString: this.codecString,
      mediaSourceState: this.mediaSource?.readyState,
      pendingIdr: !!this.pendingIdr,
      queueLen: this.queue.length,
    })

    // 延迟创建 SourceBuffer：sourceopen 事件触发时 SPS/PPS 未就绪，
    // 此时 SPS/PPS 已到达，可以在 sourceopen 后创建 SourceBuffer
    if (!this.sourceBuffer) {
      this.createSourceBuffer()
      // 即使 createSourceBuffer 失败也返回，等待下次 SPS/PPS 到达重试
      if (!this.sourceBuffer) {
        console.warn('[MSE v14] createSourceBuffer did not create sourceBuffer, waiting for retry')
        return
      }
    }

    const initSegment = this.buildFmp4Init()
    if (initSegment) {
      this.initSegmentBuilt = true
      // 导出 init segment hex 给用户验证（仅 debug 开关下）
      const initBytes = new Uint8Array(initSegment)
      const initHex = Array.from(initBytes.slice(0, 128))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join(' ')
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        window.__initSegHex = initHex
        d.push({
          ev: 'initSeg',
          size: initSegment.byteLength,
          codec: this.codecString,
          supported: MediaSource.isTypeSupported(`video/mp4; codecs="${this.codecString}"`),
          first128Hex: initHex,
          t: Date.now(),
        })
      }
      vlog('[MSE] Init segment built:', {
        size: initSegment.byteLength,
        codec: this.codecString,
        supported: MediaSource.isTypeSupported(`video/mp4; codecs="${this.codecString}"`),
        first64Hex: initHex.substring(0, 200),
      })
      this.enqueue(initSegment)
      // 重放SPS/PPS未就绪时缓存的P帧
      if (this.bufferedPFrames.length > 0) {
        const replayCount = this.bufferedPFrames.length
        vlog(`[MSE] Replaying ${replayCount} buffered P frames after init segment`)
        for (const nal of this.bufferedPFrames) {
          let isKey = false
          if (this.videoCodec === 'AV1') {
            // AV1：缓存的是整个 access unit，解析 OBU 判断关键帧
            const units = parseAv1ObuUnits(nal)
            for (const u of units) {
              if (u.type === Av1ObuType.Frame || u.type === Av1ObuType.FrameHeader) {
                const ft = getAv1FrameType(u.data)
                if (ft === 0 || ft === 2) {
                  isKey = true
                  break
                }
              }
            }
          } else {
            // H.264 NAL type 在 byte[0]&0x1f（裸 NALU）或 byte[4]&0x1f（含 4B 起始码）
            // H.265 NAL type 在 (byte[0]>>1)&0x3f（裸 NALU）或 (byte[4]>>1)&0x3f（含 4B 起始码）
            const off = nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1 ? 4 : 0
            if (off < nal.length) {
              if (this.videoCodec === 'H265') {
                const t = (nal[off] >> 1) & 0x3f
                isKey = isH265KeyFrame(t)
              } else {
                isKey = (nal[off] & 0x1f) === 5
              }
            }
          }
          if (this.appendFrame(nal, isKey)) {
            this.onFrame?.(isKey ? 'I' : 'P', nal.length)
          }
        }
        this.bufferedPFrames = []
      }
    } else {
      if (isVideoDebug()) {
        const d = (window.__mseDebug = window.__mseDebug || [])
        d.push({ ev: 'initSegFail', t: Date.now() })
      }
    }
  }

  /** 追加一帧到 MSE。返回 true 表示帧已入队/已传递，false 表示被丢弃/缓存 */
  private appendFrame(nal: Uint8Array, isKeyFrame: boolean): boolean {
    // 🔥 关键修复：init segment 未就绪时，缓存关键帧等待重放
    // 而不是静默丢弃（原来的 return 导致 GOP 首帧丢失）
    if (!this.initSegmentBuilt) {
      if (isKeyFrame && !this.pendingIdr) {
        this.pendingIdr = new Uint8Array(nal) // 拷贝，避免外部修改
        vlog('[MSE] Buffered pending IDR, waiting for init segment')
      }
      return false
    }
    if (!this.sourceBuffer) return false

    const segment = this.buildFmp4Segment(nal, isKeyFrame)
    if (segment) {
      this.enqueue(segment.buffer as ArrayBuffer)
      return true
    }
    return false
  }

  /** 入队（处理 SourceBuffer 更新状态） */
  private enqueue(data: ArrayBuffer) {
    this.queue.push(data)
    this.flushQueue()
  }

  private flushQueue() {
    if (!this.sourceBuffer || this.updating || this.queue.length === 0) return

    this.updating = true
    const data = this.queue.shift()!
    try {
      this.sourceBuffer.appendBuffer(data)
    } catch (err) {
      console.error('[MSE] appendBuffer error:', err)
      const d = (window.__mseDebug = window.__mseDebug || [])
      if (d.filter((x) => x.ev === 'appendErr').length < 5) {
        d.push({ ev: 'appendErr', msg: String(err), size: data.byteLength, t: Date.now() })
      }

      // 错误计数和恢复机制
      this.errorCount++
      if (this.errorCount >= this.maxErrors) {
        console.warn(`[MSE] Too many errors (${this.errorCount}), rebuilding pipeline...`)
        this.rebuildPipeline()
        return
      }

      this.updating = false
      this.flushQueue()
    }
  }

  /** 重建 MSE 管道（当错误过多时调用） */
  private rebuildPipeline() {
    console.warn('[MSE] Rebuilding pipeline...')

    // 保存参数集（H.264/H.265 的 SPS/PPS/VPS，AV1 的序列头）
    const savedSps = this.sps
    const savedPps = this.pps
    const savedVps = this.vps
    const savedAv1Seq = this.av1SeqHeader

    // 停止当前管道
    this.stop()

    // 恢复参数集
    this.sps = savedSps
    this.pps = savedPps
    this.vps = savedVps
    this.av1SeqHeader = savedAv1Seq

    // 重新启动
    this.start()

    // 重置错误计数
    this.errorCount = 0

    console.warn('[MSE] Pipeline rebuilt')
  }

  private onUpdateEnd() {
    this.updating = false
    this.flushQueue()
  }

  /** 剥离 NALU 起始码（兼容 AnnexB 与博实结裸 NALU） */
  private stripStartCode(nal: Uint8Array): Uint8Array {
    if (nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1) {
      return nal.slice(4)
    }
    if (nal.length >= 3 && nal[0] === 0 && nal[1] === 0 && nal[2] === 1) {
      return nal.slice(3)
    }
    // 博实结终端裸 NALU（无起始码），原样返回
    return nal
  }

  /** 从 SPS 提取 codec 字符串（H.264 → avc1.*，H.265 → hvc1.*，AV1 → av01.*） */
  private buildCodecString(): string {
    if (this.videoCodec === 'AV1') {
      // AV1：默认 Main Profile, Level 2.1, 8-bit（序列头解析从简，由 MSE fallback 兜底）
      return buildAv1CodecString()
    }
    if (this.videoCodec === 'H265') {
      // H.265 SPS 缓存为含 2 字节 NAL 头的 body，RBSP = sps.slice(2)
      if (!this.sps || this.sps.length < 4) return 'hvc1.1.6.L93.B0'
      const spsRbsp = this.sps.length >= 2 ? this.sps.slice(2) : this.sps
      return buildH265CodecString(spsRbsp)
    }

    if (!this.sps || this.sps.length < 4) return 'avc1.42001E'

    // SPS 结构: nal_header(1B=0x67) + profile_idc(1B) + constraint_flags(1B) + level_idc(1B)
    // 注意：博实结终端发送裸 NALU（无起始码），不能盲 slice(4)
    const spsBody = this.stripStartCode(this.sps)
    if (spsBody.length < 4) return 'avc1.42001E'

    const profileIdc = spsBody[1] // AVCProfileIndication
    const profileCompat = spsBody[2] // profile_compatibility
    const levelIdc = spsBody[3] // AVCLevelIndication

    const hex = (n: number) => n.toString(16).toUpperCase().padStart(2, '0')
    return `avc1.${hex(profileIdc)}${hex(profileCompat)}${hex(levelIdc)}`
  }

  /** 构建 fMP4 初始化段 (ftyp + moov)，H.264 用 avc1+avcC，H.265 用 hvc1+hvcC，AV1 用 av01+av1C */
  private buildFmp4Init(): ArrayBuffer | null {
    if (!this.isParamsReady()) return null

    // 构建 stsd 中的 sample entry（avc1+avcC / hvc1+hvcC / av01+av1C）
    const sampleEntry = this.buildSampleEntryBox()

    // ftyp box：兼容 brand 按编码选择（hvc1 / av01 / avc1）
    const ftyp = new Uint8Array(24)
    const fview = new DataView(ftyp.buffer)
    fview.setUint32(0, 24) // size
    ftyp.set([0x66, 0x74, 0x79, 0x70], 4) // 'ftyp'
    ftyp.set([0x69, 0x73, 0x6f, 0x6d], 8) // major brand 'isom'
    fview.setUint32(12, 0x200) // minor version
    ftyp.set([0x69, 0x73, 0x6f, 0x6d], 16) // compatible
    if (this.videoCodec === 'H265') {
      ftyp.set([0x68, 0x76, 0x63, 0x31], 20) // compatible 'hvc1'
    } else if (this.videoCodec === 'AV1') {
      ftyp.set([0x61, 0x76, 0x30, 0x31], 20) // compatible 'av01'
    } else {
      ftyp.set([0x61, 0x76, 0x63, 0x31], 20) // compatible 'avc1'
    }

    // ---- mvhd (v0): timescale=1000, rate=1.0, volume=1.0, identity matrix ----
    const mvhdBody = new Uint8Array(96)
    {
      const v = new DataView(mvhdBody.buffer)
      // creation(0..3)=0, modification(4..7)=0
      v.setUint32(8, 1000) // timescale — 必须非 0
      // duration(12)=0 (live)
      v.setUint32(16, 0x00010000) // rate = 1.0
      v.setUint16(20, 0x0100) // volume = 1.0
      // reserved 2+8
      // identity matrix @32..67
      v.setUint32(32, 0x00010000)
      v.setUint32(44, 0x00010000)
      v.setUint32(64, 0x40000000)
      // pre_defined 24 bytes @68..91
      v.setUint32(92, 2) // next_track_ID
    }
    const mvhd = this.buildFullBox('mvhd', 0, 0, mvhdBody)

    // ---- tkhd (v0, flags=7): track_ID=1, identity matrix ----
    const tkhdBody = new Uint8Array(80)
    {
      const v = new DataView(tkhdBody.buffer)
      v.setUint32(8, 1) // track_ID = 1
      // duration(16)=0
      // layer/alt_group/volume = 0 (video track volume=0)
      v.setUint32(36, 0x00010000) // matrix[0]
      v.setUint32(48, 0x00010000) // matrix[4]
      v.setUint32(68, 0x40000000) // matrix[8]
      // width/height (16.16) @72/76 留 0，解码器以 avcC/hvcC 中 SPS 为准
    }
    const tkhd = this.buildFullBox('tkhd', 0, 0x000007, tkhdBody)

    // ---- mdhd (v0): timescale=90000, language=und ----
    const mdhdBody = new Uint8Array(20)
    {
      const v = new DataView(mdhdBody.buffer)
      v.setUint32(8, 90000) // timescale — 必须非 0
      // duration(12)=0
      v.setUint16(16, 0x55c4) // language 'und'
    }
    const mdhd = this.buildFullBox('mdhd', 0, 0, mdhdBody)

    // ---- hdlr: pre_defined=0, handler='vide', reserved 12, name ----
    const hdlrBody = new Uint8Array(4 + 4 + 12 + 13)
    {
      hdlrBody.set([0x76, 0x69, 0x64, 0x65], 4) // 'vide'
      hdlrBody.set(new TextEncoder().encode('VideoHandler'), 20)
      // 结尾 \0 已为 0
    }
    const hdlr = this.buildFullBox('hdlr', 0, 0, hdlrBody)

    // ---- vmhd (flags=1) ----
    const vmhd = this.buildFullBox('vmhd', 0, 0x000001, new Uint8Array(8))

    // ---- dinf > dref(entry_count=1, 'url ' self-contained) ----
    const urlBox = new Uint8Array(12)
    {
      const v = new DataView(urlBox.buffer)
      v.setUint32(0, 12)
      urlBox.set([0x75, 0x72, 0x6c, 0x20], 4) // 'url '
      urlBox[11] = 1 // flags=1 self-contained
    }
    const drefBody = new Uint8Array(4 + urlBox.length)
    new DataView(drefBody.buffer).setUint32(0, 1) // entry_count=1
    drefBody.set(urlBox, 4)
    const dinf = this.boxify('dinf', this.buildFullBox('dref', 0, 0, drefBody))

    // ---- stbl: stsd(sample entry) + 空表 ----
    const stsdBody = new Uint8Array(4 + sampleEntry.length)
    new DataView(stsdBody.buffer).setUint32(0, 1) // entry_count=1
    stsdBody.set(sampleEntry, 4)
    const stsd = this.buildFullBox('stsd', 0, 0, stsdBody)
    const stts = this.buildFullBox('stts', 0, 0, new Uint8Array(4)) // entry_count=0
    const stsc = this.buildFullBox('stsc', 0, 0, new Uint8Array(4))
    const stsz = this.buildFullBox('stsz', 0, 0, new Uint8Array(8)) // sample_size=0, count=0
    const stco = this.buildFullBox('stco', 0, 0, new Uint8Array(4))
    const stbl = this.boxify('stbl', stsd, stts, stsc, stsz, stco)

    const minf = this.boxify('minf', vmhd, dinf, stbl)
    const mdia = this.boxify('mdia', mdhd, hdlr, minf)
    const trak = this.boxify('trak', tkhd, mdia)

    // ---- mvex > trex (fMP4 必需) ----
    // 🔥 v6 增强：trex 提供 default_sample_duration/size，让浏览器有合理 fallback
    // 即使 trun 缺少 per-sample 字段，浏览器也能从 trex 读取默认值
    const trexBody = new Uint8Array(24) // 4+4+4+4+4+4 = 24 字节
    {
      const v = new DataView(trexBody.buffer)
      v.setUint32(0, 1) // track_ID
      v.setUint32(4, 1) // default_sample_description_index
      v.setUint32(8, 3000) // default_sample_duration (3000/90000 = 33.3ms = 30fps)
      v.setUint32(12, 0) // default_sample_size = 0 (let browser use mdat length field)
      v.setUint32(16, 0) // default_sample_flags = 0
    }
    const mvex = this.boxify('mvex', this.buildFullBox('trex', 0, 0, trexBody))

    const moov = this.boxify('moov', mvhd, trak, mvex)

    // Concatenate ftyp + moov
    const init = new Uint8Array(ftyp.length + moov.length)
    init.set(ftyp, 0)
    init.set(moov, ftyp.length)
    return init.buffer
  }

  /** 构建 fMP4 媒体段 (moof + mdat) */
  private buildFmp4Segment(nal: Uint8Array, isKeyFrame: boolean): Uint8Array | null {
    if (!this.isParamsReady()) return null

    // 🔥 v7 关键修复：mdat 只能放 1 个 NALU（IDR 或 P 帧）
    //   SPS/PPS 已在 init segment (avcC) 中，**不要** 在 mdat 中重复！
    //   原因：trun sample_count=1，浏览器按 avcC.lengthSize 读 mdat 头 4 字节作为 sample 长度
    //   然后移动 (sample_size) 字节结束 sample 1
    //   如果 mdat 含 SPS+PPS+IDR（3 个 NALU），但 sample_count=1，浏览器只能解码 SPS 长度
    //   剩 PPS+IDR 变成"残留数据"，整个 sample 被丢弃
    //
    // AV1 与 AVC/HVC 不同：sample 数据为 OBU 原始数据（无 4 字节长度前缀），
    // 因为 AV1 的 OBU 自带 size 字段（low overhead bitstream format）。
    let frameData: Uint8Array
    if (this.videoCodec === 'AV1') {
      frameData = new Uint8Array(nal.length)
      frameData.set(nal, 0)
    } else {
      const nalBody = this.stripStartCode(nal)
      frameData = new Uint8Array(4 + nalBody.length)
      new DataView(frameData.buffer).setUint32(0, nalBody.length)
      frameData.set(nalBody, 4)
    }
    const sampleSize = frameData.length

    // sample_flags (ISO/IEC 14496-12 Section 8.6.4.3 SampleFlags):
    //   bits[0..1]:   reserved = 0
    //   bits[2..3]:   sample_depends_on: I帧=1(0b01,不依赖), P帧=2(0b10,依赖前帧)
    //   bits[4..5]:   sample_is_depended_on = 0
    //   bits[6..7]:   sample_has_redundancy = 0
    //   bit[8]:       padding = 0
    //   bit[9]:       is_non_sync_sample: I帧=0(同步), P帧=1(非同步)
    //   bits[10..11]: degradation_priority = 0
    //   bits[12..31]: reserved = 0
    //
    // I帧: depends_on=1, non_sync=0 → 0x01000000
    // P帧: depends_on=2, non_sync=1 → 0x00010000
    const sampleFlags = isKeyFrame ? 0x01000000 : 0x00010000
    const sampleDuration = 3000 // 90000/30fps = 33.33ms in 90kHz timescale

    // ---- moof 尺寸预计算（trun 的 data_offset 依赖 moof 总长）----
    const mfhdLen = 16 // 12 + 4 (sequence_number)
    const tfhdLen = 12 + 4 // fullbox + track_ID
    const tfdtLen = 12 + 8 // fullbox + v1 baseMediaDecodeTime(8)
    // 🔥 v7 修复 trun flags：0x00000F = data_offset(0x001) + first_sample_flags(0x002) + sample_duration(0x004) + sample_size(0x008)
    //   旧值 0x000305 错误：缺少 0x002(first_sample_flags_present)，多了 0x100/0x200/0x400(保留位)
    //   后果：MSE parser 把 first_sample_flags 当 sample_duration，把 sample_duration 当 first_sample_flags，
    //         sample_size 默认为 0（来自 trex）→ mdat 数据被全部跳过 → 花屏
    const trunBodyLen = 4 + 4 + 4 + 4 + 4 // 20 字节
    const trunLen = 12 + trunBodyLen
    const moofLen = 8 + mfhdLen + 8 + tfhdLen + tfdtLen + trunLen
    const dataOffset = moofLen + 8 // mdat box header (size + 'mdat')

    // mfhd: 递增序列号
    const mfhdBody = new Uint8Array(4)
    new DataView(mfhdBody.buffer).setUint32(0, this.mfhdSequence++)
    const mfhd = this.buildFullBox('mfhd', 0, 0, mfhdBody)

    // tfhd: flags=default-base-is-moof(0x020000), track_ID=1
    const tfhdBody = new Uint8Array(4)
    new DataView(tfhdBody.buffer).setUint32(0, 1)
    const tfhd = this.buildFullBox('tfhd', 0, 0x020000, tfhdBody)

    // tfdt v1: baseMediaDecodeTime (90kHz)
    const tfdtBody = new Uint8Array(8)
    {
      const v = new DataView(tfdtBody.buffer)
      const t = this.nextDecodeTime
      v.setUint32(0, Math.floor(t / 0x100000000))
      v.setUint32(4, t >>> 0)
    }
    const tfdt = this.buildFullBox('tfdt', 1, 0, tfdtBody)

    // 🔥 v9 trun: flags=0x00000F (data_offset + first_sample_flags + sample_duration + sample_size)
    //   body 顺序严格按 ISO/IEC 14496-12 Section 8.3.2.2：
    //     sample_count → data_offset → first_sample_flags → [per-sample: duration, size]
    const trunBody = new Uint8Array(trunBodyLen)
    {
      const v = new DataView(trunBody.buffer)
      v.setUint32(0, 1) // sample_count
      v.setUint32(4, dataOffset) // data_offset (从 moof 起点到 mdat payload 起点的偏移)
      v.setUint32(8, sampleFlags) // first_sample_flags (必须在 per-sample data 之前)
      v.setUint32(12, sampleDuration) // sample_duration (per-sample 1)
      v.setUint32(16, sampleSize) // sample_size (per-sample 1, 含 4 字节长度前缀)
    }
    const trun = this.buildFullBox('trun', 0, 0x00000f, trunBody)
    this.nextDecodeTime += sampleDuration

    const traf = this.boxify('traf', tfhd, tfdt, trun)
    const moof = this.boxify('moof', mfhd, traf)

    // mdat box: 8 字节 header + payload
    const mdatSize = 8 + frameData.length
    const mdat = new Uint8Array(mdatSize)
    const mview = new DataView(mdat.buffer)
    mview.setUint32(0, mdatSize)
    mdat.set([0x6d, 0x64, 0x61, 0x74], 4)
    mdat.set(frameData, 8)

    // 🔥 v7 增强：加 styp box 在 segment 最前面（fMP4 推荐做法）
    // styp 让浏览器明确识别这是一个 fMP4 媒体段
    // size(4) + 'styp'(4) + major_brand(4) + minor_version(4) + compatible_brands[N * 4]
    const styp = new Uint8Array(24)
    const sview = new DataView(styp.buffer)
    sview.setUint32(0, 24) // size
    styp.set([0x73, 0x74, 0x79, 0x70], 4) // 'styp'
    styp.set([0x69, 0x73, 0x6f, 0x6d], 8) // major_brand 'isom'
    sview.setUint32(12, 0x200) // minor_version
    styp.set([0x69, 0x73, 0x6f, 0x6d], 16) // compatible 'isom'
    styp.set([0x6d, 0x73, 0x64, 0x68], 20) // compatible 'msdh' (mss for smooth streaming)

    const segment = new Uint8Array(styp.length + moof.length + mdat.length)
    segment.set(styp, 0)
    segment.set(moof, styp.length)
    segment.set(mdat, styp.length + moof.length)

    // 持久化诊断：把首个 segment hex 写入 window 供检查（仅 debug 开关下）
    if (!this._firstSegHexSaved) {
      this._firstSegHexSaved = true
      if (isVideoDebug()) {
        const hex = (a: Uint8Array, n: number) =>
          Array.from(a.slice(0, n))
            .map((b) => b.toString(16).padStart(2, '0'))
            .join(' ')
        window.__firstSegHex = hex(segment, 96)
        vlog('[MSE] First segment hex (first 96 bytes):', window.__firstSegHex)
      }
    }
    return segment
  }

  /** 按 videoCodec 构建 stsd sample entry（avc1+avcC / hvc1+hvcC / av01+av1C） */
  private buildSampleEntryBox(): Uint8Array {
    if (this.videoCodec === 'H265') {
      const hvcC = this.buildHvcCBox()
      return this.buildHvc1Box(hvcC)
    }
    if (this.videoCodec === 'AV1') {
      const av1C = this.buildAv1CBox()
      return this.buildAv01Box(av1C)
    }
    const avcC = this.buildAvcC()
    return this.buildAvc1Box(avcC)
  }

  /** 构建 av1C box（含 8 字节 box 头），AV1CodecConfigurationRecord */
  private buildAv1CBox(): Uint8Array {
    const record = buildAv1C(this.av1SeqHeader!)
    // 包成 av1C box：size(4) + 'av1C'(4) + record
    const box = new Uint8Array(8 + record.length)
    const view = new DataView(box.buffer)
    view.setUint32(0, 8 + record.length)
    box.set([0x61, 0x76, 0x31, 0x43], 4) // 'av1C'
    box.set(record, 8)
    return box
  }

  /**
   * 构建 av01 box（AV1 VisualSampleEntry，与 avc1/hvc1 布局一致）。
   *
   * ISO/IEC 14496-15 规定 AV1 sample entry 用 'av01'，
   * 内部结构与 avc1/hvc1 相同（VisualSampleEntry 70 字节 + colr + av1C）。
   */
  private buildAv01Box(av1C: Uint8Array): Uint8Array {
    const colr = this.buildColrBox()
    const body = new Uint8Array(70 + colr.length + av1C.length)
    const view = new DataView(body.buffer)
    // data_reference_index (必须非 0)
    view.setUint16(6, 1)
    // width/height (16.16 fixed-point) — 解码器以 av1C 中序列头为准，这里给默认值
    view.setUint32(12, 640 * 65536)
    view.setUint32(16, 480 * 65536)
    // horizresolution/vertresolution (72 dpi = 0x00480000)
    view.setUint32(20, 0x00480000)
    view.setUint32(24, 0x00480000)
    // frame_count = 1
    view.setUint16(32, 1)
    // depth = 24 bits
    view.setUint16(66, 0x0018)
    // pre_defined = -1
    view.setInt16(68, -1)
    // colr box 在 av1C 之前
    body.set(colr, 70)
    // av1C box 必须是 av01 的最后一个子 box
    body.set(av1C, 70 + colr.length)
    return this.boxify('av01', body)
  }

  /** 构建 hvcC box（含 8 字节 box 头），HEVCDecoderConfigurationRecord */
  private buildHvcCBox(): Uint8Array {
    // vps/sps/pps 已缓存为含 2 字节 NAL 头的 body（processH265Nal 中赋值）
    const vps = this.vps!
    const sps = this.sps!
    const pps = this.pps!
    const record = buildHvcC(vps, sps, pps)
    // 包成 hvcC box：size(4) + 'hvcC'(4) + record
    const box = new Uint8Array(8 + record.length)
    const view = new DataView(box.buffer)
    view.setUint32(0, 8 + record.length)
    box.set([0x68, 0x76, 0x63, 0x43], 4) // 'hvcC'
    box.set(record, 8)
    return box
  }

  /**
   * 构建 hvc1 box（HEVC VisualSampleEntry，与 avc1 布局一致）。
   *
   * ISO/IEC 14496-15 规定 HEVC sample entry 用 'hvc1' 或 'hev1'，
   * 内部结构与 avc1 相同（VisualSampleEntry 70 字节 + colr + hvcC）。
   * 这里选 'hvc1'（参数集内嵌在 hvcC 中，不在 mdat 中重复）。
   */
  private buildHvc1Box(hvcC: Uint8Array): Uint8Array {
    const colr = this.buildColrBox()
    const body = new Uint8Array(70 + colr.length + hvcC.length)
    const view = new DataView(body.buffer)
    // data_reference_index (必须非 0)
    view.setUint16(6, 1)
    // width/height (16.16 fixed-point) — 解码器以 hvcC 中 SPS 为准，这里给默认值
    view.setUint32(12, 640 * 65536)
    view.setUint32(16, 480 * 65536)
    // horizresolution/vertresolution (72 dpi = 0x00480000)
    view.setUint32(20, 0x00480000)
    view.setUint32(24, 0x00480000)
    // frame_count = 1
    view.setUint16(32, 1)
    // depth = 24 bits
    view.setUint16(66, 0x0018)
    // pre_defined = -1
    view.setInt16(68, -1)
    // colr box 在 hvcC 之前
    body.set(colr, 70)
    // hvcC box 必须是 hvc1 的最后一个子 box
    body.set(hvcC, 70 + colr.length)
    return this.boxify('hvc1', body)
  }

  /** 构建 avcC box（含 8 字节 box 头） */
  private buildAvcC(): Uint8Array {
    const spsBody = this.stripStartCode(this.sps!)
    const ppsBody = this.stripStartCode(this.pps!)

    // AVCDecoderConfigurationRecord: version(1) + profile(1) + compat(1) + level(1) +
    //   lengthSize(1) + numSPS(1) + spsLen(2) + sps + numPPS(1) + ppsLen(2) + pps
    const recordLen = 11 + spsBody.length + ppsBody.length
    const avcC = new Uint8Array(8 + recordLen)
    const view = new DataView(avcC.buffer)
    view.setUint32(0, 8 + recordLen) // box size
    avcC.set([0x61, 0x76, 0x63, 0x43], 4) // 'avcC'
    avcC[8] = 1 // configuration version
    // spsBody[0] 是 NAL 头 (0x67)，profile/compat/level 在其后
    avcC[9] = spsBody[1] // AVCProfileIndication
    avcC[10] = spsBody[2] // profile_compatibility
    avcC[11] = spsBody[3] // AVCLevelIndication
    avcC[12] = 0xff // lengthSizeMinusOne = 3 (4 bytes)
    avcC[13] = 0xe1 // numOfSequenceParameterSets (1 SPS, high bits = 111)
    view.setUint16(14, spsBody.length) // sps length
    avcC.set(spsBody, 16)
    const ppsOff = 16 + spsBody.length
    avcC[ppsOff] = 1 // numOfPictureParameterSets = 1
    view.setUint16(ppsOff + 1, ppsBody.length) // pps length
    avcC.set(ppsBody, ppsOff + 3)
    return avcC
  }

  /** 构建 colr box（BT.601 Full Range 颜色空间） */
  private buildColrBox(): Uint8Array {
    // colr box: size(4) + 'colr'(4) + 'nclx'(4) + primaries(2) + transfer(2) + matrix(2) + full_range_flag(1)
    // BT.601: primaries=6, transfer=6, matrix=6, full_range=1
    // Total: 4 + 4 + 4 + 2 + 2 + 2 + 1 = 19 bytes
    const colrBox = new Uint8Array(19)
    const v = new DataView(colrBox.buffer)
    v.setUint32(0, 19) // box size
    colrBox.set([0x63, 0x6f, 0x6c, 0x72], 4) // 'colr'
    colrBox.set([0x6e, 0x63, 0x6c, 0x78], 8) // 'nclx'
    v.setUint16(12, 6) // colour_primaries = 6 (BT.601)
    v.setUint16(14, 6) // transfer_characteristics = 6 (BT.601)
    v.setUint16(16, 6) // matrix_coefficients = 6 (BT.601)
    colrBox[18] = 0x80 // full_range_flag = 1 (高位)
    return colrBox
  }

  /** 构建 avc1 box（含 colr 颜色空间 box）
   *
   * VisualSampleEntry (ISO/IEC 14496-12) 正确布局:
   *   Offset  Size  Field
   *   0       6     reserved (zeros)
   *   6       2     data_reference_index
   *   8       2     pre_defined (zeros)
   *   10      2     reserved (zeros)
   *   12      4     width (16.16 fixed-point)
   *   16      4     height (16.16 fixed-point)
   *   20      4     horizresolution (16.16 fixed-point)
   *   24      4     vertresolution (16.16 fixed-point)
   *   28      4     reserved (zeros)
   *   32      2     frame_count
   *   34      32    compressorname
   *   66      2     depth
   *   68      2     pre_defined (-1)
   *   70      ...   extensions (colr box + avcC box)
   */
  private buildAvc1Box(avcC: Uint8Array): Uint8Array {
    const colr = this.buildColrBox()
    const body = new Uint8Array(70 + colr.length + avcC.length)
    const view = new DataView(body.buffer)
    // data_reference_index (必须非 0)
    view.setUint16(6, 1)
    // width/height (16.16 fixed-point, ISO/IEC 14496-12)
    view.setUint32(12, 640 * 65536)
    view.setUint32(16, 480 * 65536)
    // horizresolution/vertresolution (72 dpi = 0x00480000)
    view.setUint32(20, 0x00480000)
    view.setUint32(24, 0x00480000)
    // frame_count = 1
    view.setUint16(32, 1)
    // compressorname (34-65): 全零即可
    // depth = 24 bits
    view.setUint16(66, 0x0018)
    // pre_defined = -1
    view.setInt16(68, -1)
    // colr box (BT.601 Full Range) 必须在 avcC 之前
    body.set(colr, 70)
    // avcC box 必须是 avc1 的最后一个子 box (ISO 14496-15 规范)
    body.set(avcC, 70 + colr.length)
    return this.boxify('avc1', body)
  }

  /** 构建 full box 容器 */
  private buildFullBox(
    type: string,
    version: number,
    flags: number,
    data: ArrayBuffer | Uint8Array,
  ): Uint8Array {
    const body = data instanceof Uint8Array ? data : new Uint8Array(data)
    const size = 12 + body.length
    const box = new Uint8Array(size)
    const view = new DataView(box.buffer)
    view.setUint32(0, size)
    box.set(new TextEncoder().encode(type), 4)
    view.setUint8(8, version)
    box[9] = (flags >> 16) & 0xff
    box[10] = (flags >> 8) & 0xff
    box[11] = flags & 0xff
    box.set(body, 12)
    return box
  }

  /** 包装多个 box 为一个容器 box */
  private boxify(type: string, ...children: Uint8Array[]): Uint8Array {
    const total = children.reduce((sum, c) => sum + c.length, 0)
    const result = new Uint8Array(8 + total)
    const view = new DataView(result.buffer)
    view.setUint32(0, 8 + total)
    result.set(new TextEncoder().encode(type), 4)
    let offset = 8
    for (const child of children) {
      result.set(child, offset)
      offset += child.length
    }
    return result
  }
}
