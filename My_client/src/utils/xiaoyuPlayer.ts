/**
 * XiaoyuPlayer —— 视频播放器核心
 *
 * 源自 D:\studying\Codecargo\xiaoyu\index.html (1:1 移植 NAL 嗅探/WebCodecs/MSE 降级逻辑)，
 * 叠加 carptms 私有改动：
 *   - RTP 透传 PTS（90kHz）驱动 MSE tfdt/sampleDuration（替代硬编码 30fps 推进）
 *   - MSE autoplay AbortError 修复：playPendingPromise + onPlayFailed 回调
 *   - HTTP 非 Secure Context 下 MSE 优先 WebCodecs 不可用自动降级
 *   - H.264/H.265 NAL 嗅探互斥回退（避免 H.264 P 帧误判为 H.265 VPS）
 *
 * 视频解码相关修改：可下沉到 mp4Muxer.ts（box 拼装、命名常量、golden test）
 * 播放器运行时修改：保留在本文件
 */

// ============================================================================
// 常量与类型（与 xiaoyu 1:1）
// ============================================================================

const MIN_IDR_BYTES = 800
const MIN_P_BYTES = 48

import {
  buildFmp4InitSegment,
  muxMediaSegment,
  stripStartCode,
} from './mp4Muxer'

// ============================================================================
// XiaoyuPlayer class
// ============================================================================

export class XiaoyuPlayer {
  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D
  private streamId: string
  private log: (msg: string, level?: 'info' | 'warn' | 'error') => void

  // === [xiaoyu 199~284 全局状态封装] ===
  private decoder: VideoDecoder | null = null
  private sps: Uint8Array | null = null
  private pps: Uint8Array | null = null
  private vps: Uint8Array | null = null
  private configured = false
  private needKey = true
  private framesIn = 0
  private framesOut = 0
  private decodeTs = 0
  private droppedFrames = 0
  private pendingPaint: VideoFrame | null = null
  private paintScheduled = false
  private fuA: { buf: Uint8Array | null; active: boolean; hevc: boolean } = {
    buf: null,
    active: false,
    hevc: false,
  }
  private streamCodec: 'auto' | 'h264' | 'h265' = 'auto'

  // === MSE 降级状态 ===
  private useMse = false
  private mseMediaSource: MediaSource | null = null
  private mseSourceBuffer: SourceBuffer | null = null
  private mseInitSegment: Uint8Array | null = null
  private mseNeedInit = true
  private mseStarted = false
  private mseBaseTimestamp = 0
  private mseParamsLocked = false
  private mfhdSeq = 1
  private mseDecodeTime = 0
  // ★★★ [旧图根因修复] MSE 时间戳改为 wall clock 驱动 ★★★
  //   原 bug：mseDecodeTime += 3000 硬编码 30fps，终端实际 25fps →
  //     浏览器按 30fps 消费帧，比实际快 20% → 缓冲快速耗尽 →
  //     video element 显示最后一帧（带 OSD 内嵌的摄像头历史时间戳）→
  //     后续 P 帧继续 append 但 video 无新帧消费 → 画面静止显示历史图
  //   修复：用 performance.now() 驱动 tfdt + 真实 elapsed 算 sampleDuration
  //     → 浏览器按真实时间消费帧 → video element 跟 wall clock 走 → 实时画面
  // ★★★ [RTP透传] 真实 PTS 驱动 ★★★
  //   后端通过 WS binary 帧 0xBB tag 携带 90kHz PTS（来自 JT1078 帧头 ms * 90），
  //   xiaoyuPlayer 用此 PTS 计算 tfdt + sampleDuration，浏览器按真实终端时序消费。
  //   优势：OSD 内嵌时间戳与浏览器播放时钟完全一致 → 不再出现"显示旧图"问题。
  //   Fallback：未传 pts 时退化到 wall clock（兼容旧版/调试环境）。
  private mseStartWallMs = 0
  private mseVideoEl: HTMLVideoElement | null = null

  // === 计数器（与 xiaoyu 同步） ===
  private binaryCount = 0
  private metaCount = 0

  // === PTS 锚点（RTP 透传） ===
  private mseFirstPts: number = -1
  private mseLastPts: number = -1

  // === 音频（占位，carptms 用 G711，xiaoyu 不演示音频） ===
  private audioBuffer: { data: ArrayBuffer; pts: number } | null = null

  // === Fatal 回调（用于 MSE 失败时通知上层切 HTTP-FLV） ===
  public onMseFatal?: (reason: string, code?: number) => void
  private mseFatalRaised = false

  // === [play() 竞争修复] 防止重复 play() 触发 AbortError ===
  //   当上一次 play() 还未 resolve 时再次调用 play()，浏览器会用 AbortError 中断前一次
  private playPendingPromise: Promise<void> | null = null

  // === [autoplay 修复] play() 失败回调（外层显示"点击播放"按钮） ===
  public onPlayFailed?: (err: string) => void

  // === 启动标志 ===
  private started = false

  constructor(
    canvas: HTMLCanvasElement,
    streamId: string,
    log: (msg: string, level?: 'info' | 'warn' | 'error') => void = () => {},
  ) {
    this.canvas = canvas
    this.ctx = canvas.getContext('2d')!
    this.streamId = streamId
    this.log = log
  }

  // ==========================================================================
  // 公开接口（与 H264CanvasPlayer 接口对齐）
  // ==========================================================================

  start() {
    if (this.started) return
    this.started = true
    this.log(`[xiaoyu] Player start for ${this.streamId}`, 'info')
  }

  /** [黑屏修复] 是否处于 MSE 模式（供 h264Player 查询以跳过 canvas 绘制） */
  isMseMode(): boolean {
    return this.useMse
  }

  stop() {
    this.started = false
    // ★ [黑屏修复] 恢复 canvas 显示（MSE 模式初始化时被隐藏）
    if (this.canvas) {
      this.canvas.style.display = ''
    }
    // ★ [黑屏修复] 移除 MSE video 元素
    if (this.mseVideoEl && this.mseVideoEl.parentElement) {
      this.mseVideoEl.parentElement.removeChild(this.mseVideoEl)
    }
    this.mseVideoEl = null
    this.msePendingFrames = []
    if (this.decoder) {
      try {
        if (this.decoder.state !== 'closed') this.decoder.close()
      } catch {}
      this.decoder = null
    }
    if (this.useMse && this.mseSourceBuffer) {
      try { this.mseSourceBuffer.abort() } catch {}
      this.mseSourceBuffer = null
    }
    // ★ [黑屏修复] 仅在 MSE 正确初始化后才调用 endOfStream，
    //   否则浏览器会报 DEMUXER_ERROR_COULD_NOT_OPEN（demuxer 未完成初始化）
    if (this.mseMediaSource && this.mseStarted && this.mseMediaSource.readyState === 'open') {
      try { this.mseMediaSource.endOfStream() } catch {}
    }
    this.useMse = false
    this.mseMediaSource = null
    this.mseInitSegment = null
    this.mseNeedInit = true
    this.mseStarted = false
    this.mseParamsLocked = false
    this.mfhdSeq = 1
    this.mseDecodeTime = 0
    // ★ [RTP透传] 重置 PTS 锚点（重连后从首帧重新建立参考基线）
    this.mseFirstPts = -1
    this.mseLastPts = -1
    this.sps = null
    this.pps = null
    this.vps = null
    this.configured = false
    this.streamCodec = 'auto'
    this.needKey = true
    this.fuA = { buf: null, active: false, hevc: false }
    this.decodeTs = 0
    this.droppedFrames = 0
    if (this.pendingPaint) {
      try { this.pendingPaint.close() } catch {}
      this.pendingPaint = null
    }
    this.paintScheduled = false
    this.mseFatalRaised = false
  }

  /** [HTTP autoplay 修复] 用户点击播放：供外部（如 VideoCenter 容器点击）调用
   *  当浏览器阻止 autoplay 时，用户交互触发的 play() 可绕过 autoplay 策略限制 */
  play(): boolean {
    if (!this.useMse || !this.mseVideoEl) return false
    const v = this.mseVideoEl
    if (v.paused) {
      // ★ [play() 竞争修复] 如果上一次 play() 还没 resolve，await 它完成
      //   否则浏览器会用 AbortError 中断前一次 → 引发 "需用户交互" 误报
      if (this.playPendingPromise) {
        this.playPendingPromise = this.playPendingPromise
          .catch(() => {})
          .then(() => {
            if (this.mseVideoEl && this.mseVideoEl.paused) {
              this.playPendingPromise = this.mseVideoEl.play() ?? null
              this._wirePlayFailure()
            }
          })
        return true
      }
      this.playPendingPromise = v.play() ?? null
      this._wirePlayFailure()
      this.log('[xiaoyu] 用户点击触发播放', 'info')
      return true
    }
    return false
  }

  /** [play() 失败回调] 在 play() 异步 resolve/catch 时触发 onPlayFailed */
  private _wirePlayFailure() {
    if (!this.playPendingPromise) return
    this.playPendingPromise
      .then(() => {
        this.playPendingPromise = null
      })
      .catch((err) => {
        this.playPendingPromise = null
        const name = err?.name || String(err)
        this.log(`[xiaoyu] play() failed: ${name}`, 'warn')
        if (err?.name === 'AbortError' || err?.name === 'NotAllowedError') {
          // 通知外层立即显示"点击播放"按钮（不等轮询）
          try { this.onPlayFailed?.(name) } catch {}
        }
      })
  }

  /** 是否处于 MSE 播放状态（供外部判断是否显示播放按钮） */
  isMsePaused(): boolean {
    if (!this.useMse || !this.mseVideoEl) return false
    return this.mseVideoEl.paused
  }

  /** 与 carptms 接口对齐：设置视频编码类型（仅在 start 前有意义，start 后会被 NAL 嗅探覆盖） */
  setVideoCodec(_codec: 'H264' | 'H265' | 'AV1') {
    // xiaoyu 不在 start 前用外部 codec：完全靠 NAL 嗅探
    // 这里只记录，不影响逻辑
  }

  /** 视频帧入口（来自 WebSocket binary，pts 为可选 90kHz PTS） */
  onFrameData(data: ArrayBuffer, _expectStreamId?: string, pts?: number) {
    if (!this.started) return
    const u8 = new Uint8Array(data)
    this.binaryCount++
    if (u8.length && u8[0] === 0xaa) return
    try {
      this.feedAnnexB(u8, pts)
    } catch (e) {
      this.log(`[xiaoyu] frame feed error: ${e}`, 'error')
    }
    if (this.binaryCount === 30 && this.framesOut === 0) {
      this.log(`[xiaoyu] receiving binary but not decoding yet (sps=${!!this.sps} pps=${!!this.pps})`, 'info')
    }
  }

  /** 音频帧（占位） */
  onAudioData(data: ArrayBuffer, pts?: number) {
    if (!this.started) return
    this.audioBuffer = { data, pts: pts ?? 0 }
  }

  onFrameMeta(_meta: unknown) {
    // xiaoyu 不解析 frame meta；NAL 嗅探为权威
  }

  onAudioMeta(_meta: unknown) {
    // xiaoyu 不演示音频
  }

  // ==========================================================================
  // 以下是 xiaoyu/index.html 第 285~1304 行完整照搬（仅去掉 DOM 依赖，改 class 方法）
  // ==========================================================================

  private concatU8(a: Uint8Array, b: Uint8Array): Uint8Array {
    const o = new Uint8Array(a.length + b.length)
    o.set(a, 0)
    o.set(b, a.length)
    return o
  }

  private nalType(nal: Uint8Array): number {
    return nal && nal.length ? nal[0] & 0x1f : 0
  }

  private isPlausibleSps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 8 && nal.length <= 128 && (nal[0] & 0x1f) === 7
  }

  private isPlausiblePps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 2 && nal.length <= 64 && (nal[0] & 0x1f) === 8
  }

  private splitAnnexB(buf: Uint8Array): Uint8Array[] {
    const u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf)
    const nals: Uint8Array[] = []
    let i = 0
    while (i + 3 < u8.length) {
      let sc = -1
      let scLen = 0
      for (let j = i; j + 3 < u8.length; j++) {
        if (u8[j] === 0 && u8[j + 1] === 0) {
          if (u8[j + 2] === 1) { sc = j; scLen = 3; break }
          if (j + 3 < u8.length && u8[j + 2] === 0 && u8[j + 3] === 1) { sc = j; scLen = 4; break }
        }
      }
      if (sc < 0) break
      let next = -1
      for (let j = sc + scLen; j + 3 < u8.length; j++) {
        if (u8[j] === 0 && u8[j + 1] === 0) {
          if (u8[j + 2] === 1) { next = j; break }
          if (j + 3 < u8.length && u8[j + 2] === 0 && u8[j + 3] === 1) { next = j; break }
        }
      }
      const end = next < 0 ? u8.length : next
      const nal = u8.subarray(sc + scLen, end)
      if (nal.length) nals.push(nal)
      i = end
    }
    if (!nals.length && u8.length > 1 && ((u8[0] >> 7) & 1) === 0) {
      nals.push(u8)
    }
    return nals
  }

  private expandRtp(nal: Uint8Array): Uint8Array[] {
    if (!nal.length) return []
    const hevcType = (nal[0] >> 1) & 0x3f
    if (hevcType === 49) {
      if (nal.length < 3) return []
      const fuHdr = nal[2]
      const startBit = (fuHdr >> 7) & 1
      const endBit = (fuHdr >> 6) & 1
      const fuType = fuHdr & 0x3f
      if (startBit) {
        this.fuA.active = true
        this.fuA.hevc = true
        const b0 = (nal[0] & 0x81) | (fuType << 1)
        this.fuA.buf = new Uint8Array([b0, nal[1]])
        this.fuA.buf = this.concatU8(this.fuA.buf, nal.subarray(3))
      } else if (this.fuA.active && this.fuA.hevc && this.fuA.buf) {
        this.fuA.buf = this.concatU8(this.fuA.buf, nal.subarray(3))
      } else {
        this.fuA = { buf: null, active: false, hevc: false }
        return []
      }
      if (endBit && this.fuA.buf) {
        const done = this.fuA.buf
        this.fuA = { buf: null, active: false, hevc: false }
        return [done]
      }
      return []
    }
    const t = nal[0] & 0x1f
    if (t === 28 || t === 29) {
      if (nal.length < 3) return []
      const fuInd = nal[0]
      const fuHdr = nal[1]
      const startBit = (fuHdr >> 7) & 1
      const endBit = (fuHdr >> 6) & 1
      const origType = fuHdr & 0x1f
      if (startBit) {
        this.fuA.active = true
        this.fuA.hevc = false
        this.fuA.buf = new Uint8Array([(fuInd & 0xe0) | origType])
        this.fuA.buf = this.concatU8(this.fuA.buf, nal.subarray(2))
      } else if (this.fuA.active && !this.fuA.hevc && this.fuA.buf) {
        this.fuA.buf = this.concatU8(this.fuA.buf, nal.subarray(2))
      } else {
        this.fuA = { buf: null, active: false, hevc: false }
        return []
      }
      if (endBit && this.fuA.buf) {
        const done = this.fuA.buf
        this.fuA = { buf: null, active: false, hevc: false }
        return [done]
      }
      return []
    }
    if (t === 24) {
      const out: Uint8Array[] = []
      let o = 1
      while (o + 2 <= nal.length) {
        const len = (nal[o] << 8) | nal[o + 1]
        o += 2
        if (len <= 0 || o + len > nal.length) break
        out.push(nal.subarray(o, o + len))
        o += len
      }
      return out
    }
    return [nal]
  }

  private toLengthPrefixed(nal: Uint8Array): Uint8Array {
    const out = new Uint8Array(4 + nal.length)
    out[0] = (nal.length >>> 24) & 0xff
    out[1] = (nal.length >>> 16) & 0xff
    out[2] = (nal.length >>> 8) & 0xff
    out[3] = nal.length & 0xff
    out.set(nal, 4)
    return out
  }

  private buildAvcC(spsNal: Uint8Array, ppsNal: Uint8Array): Uint8Array {
    const out = new Uint8Array(11 + spsNal.length + ppsNal.length)
    let o = 0
    out[o++] = 1
    out[o++] = spsNal[1]
    out[o++] = spsNal[2]
    out[o++] = spsNal[3]
    out[o++] = 0xff
    out[o++] = 0xe1
    out[o++] = (spsNal.length >> 8) & 0xff
    out[o++] = spsNal.length & 0xff
    out.set(spsNal, o); o += spsNal.length
    out[o++] = 1
    out[o++] = (ppsNal.length >> 8) & 0xff
    out[o++] = ppsNal.length & 0xff
    out.set(ppsNal, o)
    return out
  }

  private codecFromSps(spsNal: Uint8Array): string {
    const hex = [...spsNal.subarray(1, 4)]
      .map((b) => b.toString(16).padStart(2, '0'))
      .join('')
    return 'avc1.' + hex
  }

  // ==========================================================================
  // WebCodecs 路径
  // ==========================================================================

  private ensureDecoder() {
    if (typeof VideoDecoder === 'undefined') {
      if (!this.useMse) {
        this.log(
          '[xiaoyu] WebCodecs VideoDecoder 不可用 (非 Secure Context). 自动切 MSE fMP4 降级播放...',
          'warn',
        )
        this.initMse()
      }
      return
    }
    if (this.decoder && this.decoder.state !== 'closed') return
    this.decoder = new VideoDecoder({
      output: (frame: VideoFrame) => {
        this.framesOut++
        if (this.pendingPaint) {
          try { this.pendingPaint.close() } catch {}
        }
        this.pendingPaint = frame
        if (!this.paintScheduled) {
          this.paintScheduled = true
          requestAnimationFrame(() => this.paintLatest())
        }
      },
      error: (e: Error) => {
        this.log(`[xiaoyu] VideoDecoder error: ${e.message}`, 'error')
        this.needKey = true
      },
    })
    this.configured = false
  }

  private paintLatest() {
    this.paintScheduled = false
    const frame = this.pendingPaint
    this.pendingPaint = null
    if (!frame) return
    try {
      const w = frame.displayWidth || frame.codedWidth
      const h = frame.displayHeight || frame.codedHeight
      if (this.canvas.width !== w) this.canvas.width = w
      if (this.canvas.height !== h) this.canvas.height = h
      this.ctx.drawImage(frame, 0, 0, w, h)
      if (this.framesOut === 1) {
        this.log(`[xiaoyu] First decoded frame painted on canvas ${w}x${h}`, 'info')
      }
    } finally {
      try { frame.close() } catch {}
    }
  }

  private h265NalType(nal: Uint8Array): number {
    if (!nal || nal.length < 2) return -1
    return (nal[0] >> 1) & 0x3f
  }

  private detectCodecFromNal(nal: Uint8Array) {
    if (!nal || !nal.length) return
    const h264t = nal[0] & 0x1f
    // ★★★ [CH2 静止根因修复] H.264 NAL type 1-9 优先识别 + 误判回退 ★★★
    //   原 bug：H.264 P 帧头字节 0x41 → h264t=1（不命中 SPS/PPS 分支）→
    //     仍 streamCodec='auto' → 嗅探 H.265 → h265t=(0x41>>1)&0x3f=0x20=32（VPS）→
    //     命中 8≤len≤256 → 误判为 H.265 VPS。
    //   后果：streamCodec 永久锁 h265 → P 帧走 processH265Nal 被全部 return 丢弃 →
    //     MSE 路径只处理 H.264 NAL → CH2 画面只剩首帧 IDR，后续 P 帧全部丢失 → 静止
    //   修复：低 5 bits 1-9 一律识别 H.264（覆盖所有 slice/SPS/PPS/IDR/SEI/AUD/filler）
    if (h264t >= 1 && h264t <= 9) {
      if (this.streamCodec === 'h265') {
        // 误判回退：H.265 锁定状态下收到 H.264 NAL → 立即回退
        this.log(
          `[xiaoyu] ⚠ H.264 NAL (type=${h264t}, ${nal.length}B) after h265 misdetect → FALLBACK to h264`,
          'warn',
        )
        this.streamCodec = 'h264'
        this.vps = null
        this.sps = null
        this.pps = null
        this.configured = false
        this.needKey = true
        // ★ MSE 路径：解锁参数，强制重新构建 init segment（下一关键帧触发）
        this.mseParamsLocked = false
        this.mseNeedInit = true
        this.mseStarted = false
      } else if (this.streamCodec !== 'h264') {
        this.streamCodec = 'h264'
        this.vps = null
        this.log(`[xiaoyu] Detected H.264 from NAL type ${h264t} (${nal.length}B)`, 'info')
      }
      // 即使 isPlausibleSps/Pps 因长度异常返回 false，P/SEI/AUD/filler 帧也应锁定 h264
      return
    }
    if (this.streamCodec !== 'auto') return
    // ★ 强化 H.265 嗅探：要求 NAL[1] 低 3 bits = 1（HEVC NAL header 的 nuh_temporal_id_plus1）
    //   H.264 P 帧 NAL[1] 是 slice_segment_header 第一字节（高概率 ≥ 0x40 起始），
    //   (nal[1] & 0x07) 通常不是 1 → 可有效排除 H.264 误判
    const h265t = this.h265NalType(nal)
    if ((h265t === 32 || h265t === 33 || h265t === 34) && nal.length >= 8 && nal.length <= 256 && (nal[1] & 0x07) === 1) {
      this.streamCodec = 'h265'
      this.log(`[xiaoyu] Detected H.265 from NAL type ${h265t} (${nal.length}B)`, 'info')
    }
  }

  private buildHvcC(vpsN: Uint8Array, spsN: Uint8Array, ppsN: Uint8Array): Uint8Array {
    const arrays: Uint8Array[] = []
    const pushArr = (type: number, nal: Uint8Array) => {
      const a = new Uint8Array(5 + nal.length)
      a[0] = 0xa0 | (type & 0x3f)
      a[1] = 0
      a[2] = 1
      a[3] = (nal.length >> 8) & 0xff
      a[4] = nal.length & 0xff
      a.set(nal, 5)
      arrays.push(a)
    }
    pushArr(32, vpsN)
    pushArr(33, spsN)
    pushArr(34, ppsN)
    let arrLen = 0
    for (const a of arrays) arrLen += a.length
    const out = new Uint8Array(23 + arrLen)
    let o = 0
    out[o++] = 1
    out[o++] = 1
    out[o++] = 0x60
    out[o++] = 0
    out[o++] = 0
    out[o++] = 0
    for (let i = 0; i < 6; i++) out[o++] = 0
    out[o++] = 93
    out[o++] = 0xf0
    out[o++] = 0
    out[o++] = 0xfc
    out[o++] = 0xfd
    out[o++] = 0xf8
    out[o++] = 0xf8
    out[o++] = 0
    out[o++] = arrays.length
    for (const a of arrays) {
      out.set(a, o)
      o += a.length
    }
    return out.subarray(0, o)
  }

  private configureIfReady(): boolean {
    if (this.configured) return false
    if (this.useMse) return false
    this.ensureDecoder()
    if (this.useMse || !this.decoder) return false
    try {
      if (this.streamCodec === 'h265') {
        if (!this.vps || !this.sps || !this.pps) return false
        const desc = this.buildHvcC(this.vps, this.sps, this.pps)
        const codec = 'hvc1.1.6.L93.B0'
        this.decoder.configure({ codec, description: desc, optimizeForLatency: true })
        this.configured = true
        this.needKey = true
        this.log(`[xiaoyu] VideoDecoder configured ${codec}, hvcC=${desc.length}B (H.265 locked)`, 'info')
        return true
      }
      if (!this.sps || !this.pps) return false
      const desc = this.buildAvcC(this.sps, this.pps)
      const codec = this.codecFromSps(this.sps)
      this.decoder.configure({ codec, description: desc, optimizeForLatency: true })
      this.configured = true
      this.needKey = true
      this.log(`[xiaoyu] VideoDecoder configured ${codec}, avcC=${desc.length}B (H.264 locked)`, 'info')
      return true
    } catch (e) {
      this.log(`[xiaoyu] configure failed: ${e} (codec=${this.streamCodec})`, 'error')
      return false
    }
  }

  private decodeAvccNals(nals: Uint8Array[], isKey: boolean) {
    if (!this.configured || !this.decoder || this.decoder.state !== 'configured') return
    if (this.needKey && !isKey) return
    if (!nals.length) return
    const largest = nals.reduce((m, n) => Math.max(m, n.length), 0)
    if (isKey && largest < MIN_IDR_BYTES) return
    if (!isKey && largest < MIN_P_BYTES) return

    if (this.decoder.decodeQueueSize > 2 && !isKey) {
      this.droppedFrames++
      return
    }
    if (this.decoder.decodeQueueSize > 8) {
      this.droppedFrames++
      this.needKey = true
      return
    }

    this.needKey = false
    let total = 0
    for (const n of nals) total += 4 + n.length
    const chunk = new Uint8Array(total)
    let o = 0
    for (const n of nals) {
      const lp = this.toLengthPrefixed(n)
      chunk.set(lp, o)
      o += lp.length
    }
    try {
      this.decodeTs += 40000
      this.decoder.decode(
        new EncodedVideoChunk({
          type: isKey ? 'key' : 'delta',
          timestamp: this.decodeTs,
          data: chunk,
        }),
      )
    } catch (e) {
      this.log(`[xiaoyu] decode() failed: ${e}`, 'error')
      this.needKey = true
    }
  }

  private processExpandedNal(nal: Uint8Array) {
    if (this.useMse) return
    this.detectCodecFromNal(nal)
    if (this.streamCodec === 'h265') {
      this.processH265Nal(nal)
      return
    }
    const t = this.nalType(nal)
    if (t === 7) {
      if (this.mseParamsLocked) return
      if (!this.isPlausibleSps(nal)) return
      this.sps = new Uint8Array(nal)
      this.log(`[xiaoyu] Got H264 SPS ${nal.length}B`, 'info')
      this.configureIfReady()
      return
    }
    if (t === 8) {
      if (this.mseParamsLocked) return
      if (!this.isPlausiblePps(nal)) return
      this.pps = new Uint8Array(nal)
      this.log(`[xiaoyu] Got H264 PPS ${nal.length}B`, 'info')
      this.configureIfReady()
      return
    }
    if (t === 6 || t === 9) return
    const isKey = t === 5
    if (t !== 5 && t !== 1) return
    if (isKey && nal.length < MIN_IDR_BYTES) return
    if (!isKey && nal.length < MIN_P_BYTES) return
    this.configureIfReady()
    if (!this.configured) return
    if (this.needKey && !isKey) return
    if (isKey && this.sps && this.pps) {
      if (this.framesOut === 0) this.log(`[xiaoyu] Decoding H264 IDR ${nal.length}B`, 'info')
      this.decodeAvccNals([this.sps, this.pps, nal], true)
    } else {
      this.decodeAvccNals([nal], isKey)
    }
  }

  private processH265Nal(nal: Uint8Array) {
    if (nal.length < 2) return
    const t = this.h265NalType(nal)
    if (t === 32) {
      if (this.mseParamsLocked) return
      if (nal.length > 256) {
        this.streamCodec = 'h264'
        this.vps = null
        this.processExpandedNal(nal)
        return
      }
      this.vps = new Uint8Array(nal)
      this.log(`[xiaoyu] Got H265 VPS ${nal.length}B`, 'info')
      this.configureIfReady()
      return
    }
    if (t === 33) {
      if (this.mseParamsLocked) return
      this.sps = new Uint8Array(nal)
      this.log(`[xiaoyu] Got H265 SPS ${nal.length}B`, 'info')
      this.configureIfReady()
      return
    }
    if (t === 34) {
      if (this.mseParamsLocked) return
      this.pps = new Uint8Array(nal)
      this.log(`[xiaoyu] Got H265 PPS ${nal.length}B`, 'info')
      this.configureIfReady()
      return
    }
    if (t === 39 || t === 40) return
    const isKey = t === 19 || t === 20
    const isSlice = isKey || t === 0 || t === 1 || t === 21
    if (!isSlice) return
    if (isKey && nal.length < MIN_IDR_BYTES) return
    this.configureIfReady()
    if (!this.configured) return
    if (this.needKey && !isKey) return
    if (isKey && this.vps && this.sps && this.pps) {
      if (this.framesOut === 0) this.log(`[xiaoyu] Decoding H265 IDR type=${t} len=${nal.length}`, 'info')
      this.decodeAvccNals([this.vps, this.sps, this.pps, nal], true)
    } else {
      this.decodeAvccNals([nal], isKey)
    }
  }

  private feedAnnexB(buf: Uint8Array, pts?: number) {
    this.framesIn++
    let u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf)
    while (
      u8.length >= 8 &&
      u8[0] === 0 && u8[1] === 0 && u8[2] === 0 && u8[3] === 1 &&
      u8[4] === 0 && u8[5] === 0 && u8[6] === 0 && u8[7] === 1
    ) {
      u8 = u8.subarray(4)
    }

    let units = this.splitAnnexB(u8)
    if (!units.length && u8.length > 1) {
      units = [u8]
    }
    if (!units.length) return

    const expanded: Uint8Array[] = []
    for (const unit of units) {
      const rtpOut = this.expandRtp(unit)
      if (rtpOut.length) {
        for (const nal of rtpOut) expanded.push(nal)
      } else if (this.streamCodec === 'h265' || (unit.length && ((unit[0] >> 1) & 0x3f) >= 32)) {
        expanded.push(unit)
      } else if (unit.length) {
        expanded.push(unit)
      }
    }
    expanded.sort((a, b) => {
      const rank = (nal: Uint8Array) => {
        const t = nal[0] & 0x1f
        if (t === 7 || t === 8 || t === 6 || t === 9) return 0
        const h = (nal[0] >> 1) & 0x3f
        if ((h === 32 || h === 33 || h === 34) && nal.length <= 128) return 0
        if (t === 5 || h === 19 || h === 20) return 1
        return 2
      }
      return rank(a) - rank(b)
    })
    for (const nal of expanded) this.processExpandedNal(nal)

    if (this.useMse) {
      for (const nal of expanded) {
        const t = this.nalType(nal)
        if (t === 7) {
          if (this.mseParamsLocked) continue
          if (!this.isPlausibleSps(nal)) continue
          this.sps = new Uint8Array(nal)
          this.log(`[xiaoyu] Got H264 SPS ${nal.length}B (MSE)`, 'info')
          continue
        }
        if (t === 8) {
          if (this.mseParamsLocked) continue
          if (!this.isPlausiblePps(nal)) continue
          this.pps = new Uint8Array(nal)
          if (this.sps && this.pps) this.mseParamsLocked = true
          this.log(
            `[xiaoyu] Got H264 PPS ${nal.length}B (MSE)${this.mseParamsLocked ? ' → params locked' : ''}`,
            'info',
          )
          continue
        }
        if (t === 6 || t === 9) continue
        const isKey = t === 5
        if (t !== 5 && t !== 1) continue
        if (isKey && nal.length < MIN_IDR_BYTES) continue
        if (!isKey && nal.length < MIN_P_BYTES) continue
        this.mseAppendFrame(nal, isKey, pts)
      }
    }
  }

  // ==========================================================================
  // MSE 降级路径（非 Secure Context 时启用）
  // ==========================================================================

  private initMse() {
    if (!window.MediaSource) {
      this.log('[xiaoyu] MediaSource 也不支持, 当前浏览器无法播放', 'error')
      return
    }
    this.useMse = true
    // MSE wall clock 起点：tfdt 在无 PTS 时以此为 0
    this.mseStartWallMs = performance.now()
    this.mseDecodeTime = 0

    // MSE 模式用 <video> 渲染（对齐 xiaoyu 原行为），隐藏 canvas
    if (this.canvas) {
      this.canvas.style.display = 'none'
      this.log('[xiaoyu] MSE 模式：已隐藏 canvas, 改用 <video> 元素渲染', 'info')
    }

    if (!this.mseVideoEl) {
      this.mseVideoEl = document.createElement('video')
      this.mseVideoEl.muted = true
      this.mseVideoEl.playsInline = true
      this.mseVideoEl.autoplay = true
      this.mseVideoEl.preload = 'auto'
      this.mseVideoEl.setAttribute('autoplay', '')
      this.mseVideoEl.setAttribute('muted', '')
      this.mseVideoEl.setAttribute('playsinline', '')
      this.mseVideoEl.style.position = 'absolute'
      this.mseVideoEl.style.top = '0'
      this.mseVideoEl.style.left = '0'
      this.mseVideoEl.style.width = '100%'
      this.mseVideoEl.style.height = '100%'
      this.mseVideoEl.style.objectFit = 'contain'
      this.mseVideoEl.style.backgroundColor = '#000'
      this.mseVideoEl.style.zIndex = '10'  // ★ 确保在 canvas 和其他元素之上
      this.mseVideoEl.style.pointerEvents = 'none'  // 不拦截鼠标事件
      this.mseVideoEl.style.display = 'block'
      const parent = this.canvas.parentElement
      if (parent) {
        // 移除之前可能存在的旧 video 元素
        const existing = parent.querySelector('video[data-mse-player]')
        if (existing) existing.remove()
        this.mseVideoEl.setAttribute('data-mse-player', 'true')
        parent.appendChild(this.mseVideoEl)
        this.log('[xiaoyu] MSE video 元素已挂载到 DOM', 'info')
      } else {
        this.log('[xiaoyu] MSE 警告: canvas.parentElement 不存在, video 未挂载', 'warn')
      }
    }

    this.mseMediaSource = new MediaSource()
    try {
      this.mseVideoEl.src = URL.createObjectURL(this.mseMediaSource)
      this.log('[xiaoyu] MSE MediaSource 已绑定到 video.src', 'info')
    } catch (e) {
      this.log(`[xiaoyu] MSE createObjectURL 失败: ${e}`, 'error')
    }
    this.mseMediaSource.addEventListener('sourceopen', () => {
      this.log('[xiaoyu] MSE MediaSource opened, 等待 SPS/PPS + 关键帧构建初始化段', 'info')
      if (this.mseNeedInit && this.sps && this.pps) {
        this.buildMseInitSegment()
      }
    })
    this.mseVideoEl.addEventListener('error', () => {
      const err = this.mseVideoEl?.error
      const code = err?.code
      const msg = err?.message || ''
      this.log(`[xiaoyu] MSE video error code: ${code} ${msg}`, 'error')
      // ★ [MSE 稳定性修复] 仅在已成功解码过帧后才触发 FLV 回退
      //   初始化阶段的瞬态错误（如 SourceBuffer 尚未就绪）不应导致切 FLV，
      //   因为 FLV 回退在云服务器上也会失败（AMF 格式不兼容）
      // ★ [根因修] 当 useMse=true（已降级到 MSE）时，禁止再上抛 onMseFatal
      //   原因：上抛后外层会切到 FlvPlayer.vue（独立 flv.js 实例），
      //   而 FlvPlayer 又在 MSE 模式下会触发 video.play() abort，
      //   在 4 屏并发 + onChange 时形成 detach abort 死循环。
      if ((code === 3 || code === 4) && !this.mseFatalRaised && !this.useMse && this.onMseFatal && this.framesOut > 0) {
        this.mseFatalRaised = true
        try { this.onMseFatal(`MSE video error code=${code} ${msg}`.trim(), code) } catch {}
      }
    })
    this.mseVideoEl.addEventListener('loadedmetadata', () => {
      this.log(
        `[xiaoyu] MSE loadedmetadata: ${this.mseVideoEl?.videoWidth}×${this.mseVideoEl?.videoHeight}`,
        'info',
      )
      // ★ [黑屏修复] loadedmetadata 触发 play()
      //   muted video 在 HTTP 下应允许 autoplay
      this._tryPlayMseVideo('loadedmetadata')
    })
    this.mseVideoEl.addEventListener('loadeddata', () => {
      this.log('[xiaoyu] MSE loadeddata: 首帧数据已到达', 'info')
    })
    this.mseVideoEl.addEventListener('playing', () => {
      this.log('[xiaoyu] MSE playing: 视频正在播放', 'info')
    })
    this.mseVideoEl.addEventListener('waiting', () => {
      this.log('[xiaoyu] MSE waiting: 缓冲中...', 'info')
    })
  }

  /** [黑屏修复] 尝试播放 MSE video 元素，处理 autoplay 限制 */
  private _tryPlayMseVideo(reason: string) {
    if (!this.mseVideoEl) return
    // ★ [play() 竞争修复] 防止重复 play() → 第二次 play() 会让第一次 AbortError
    if (this.playPendingPromise) {
      this.log(`[xiaoyu] MSE play() from ${reason} 跳过 (上一次 play() 未完成)`, 'debug')
      return
    }
    const p = this.mseVideoEl.play()
    if (p && typeof p.catch === 'function') {
      this.playPendingPromise = p
      p.then(() => {
        this.playPendingPromise = null
      }).catch((err) => {
        this.playPendingPromise = null
        const name = err?.name || String(err)
        this.log(`[xiaoyu] MSE play() from ${reason} failed: ${name}`, 'warn')
        if (err?.name === 'AbortError' || err?.name === 'NotAllowedError') {
          // ★ [autoplay 修复] 立即通知外层显示"点击播放"按钮（不依赖轮询）
          try { this.onPlayFailed?.(name) } catch {}
          // 被浏览器策略阻止时，尝试 pause() 后再 play()
          this.log('[xiaoyu] MSE 尝试 pause 后重新 play()', 'info')
          try { this.mseVideoEl!.pause() } catch {}
          setTimeout(() => {
            if (this.mseVideoEl && this.mseStarted) {
              // 同样走 playPendingPromise 防竞争
              if (this.playPendingPromise) return
              this.playPendingPromise = this.mseVideoEl.play() ?? null
              this.playPendingPromise
                .then(() => { this.playPendingPromise = null })
                .catch((err2) => {
                  this.playPendingPromise = null
                  this.log(`[xiaoyu] MSE 二次 play() 也失败: ${err2?.name || err2}, 需用户交互`, 'warn')
                  try { this.onPlayFailed?.(err2?.name || 'UnknownError') } catch {}
                })
            }
          }, 100)
        }
      })
    }
  }

  private buildMseInitSegment() {
    if (!this.sps || !this.pps || !this.mseMediaSource) return
    if (!window.MediaSource) return
    try {
      const hex = (n: number) => n.toString(16).toUpperCase().padStart(2, '0')
      let codec = 'avc1.' + hex(this.sps[1]) + hex(this.sps[2]) + hex(this.sps[3])
      const canPlay = MediaSource.isTypeSupported('video/mp4; codecs="' + codec + '"')
      if (!canPlay) {
        const fallbacks = ['avc1.4D4029', 'avc1.640028', 'avc1.42001E', 'avc3.640028']
        let ok = false
        for (const fb of fallbacks) {
          if (MediaSource.isTypeSupported('video/mp4; codecs="' + fb + '"')) { codec = fb; ok = true; break }
        }
        if (!ok) {
          this.log(`[xiaoyu] MSE 无法播放此 H.264 codec=${codec}`, 'error')
          return
        }
      }
      this.log(`[xiaoyu] MSE 使用 codec: ${codec} (profile=${this.sps[1]})`, 'info')
      this.mseSourceBuffer = this.mseMediaSource.addSourceBuffer('video/mp4; codecs="' + codec + '"')
      this.mseSourceBuffer.mode = 'sequence'
      // updateend 监听每 SB 只注册一次（重连会重建 SB），避免累积
      this.mseSourceBuffer.addEventListener('updateend', () => this._drainMsePending())
      this.mseInitSegment = buildFmp4InitSegment({ sps: this.sps, pps: this.pps })
      this.mseNeedInit = false
      this.mseStarted = false
      this.mseBaseTimestamp = 0
      this.log(
        `[xiaoyu] MSE 初始化段构建成功 (${this.mseInitSegment.byteLength}B), 等待关键帧首帧送达`,
        'info',
      )
    } catch (e: any) {
      this.log(`[xiaoyu] MSE buildInit 失败: ${e.message}`, 'error')
    }
  }

  /** [MSE修复队列] 当 SourceBuffer.updating 时暂存的帧 */
  private msePendingFrames: { nal: Uint8Array; isKey: boolean; pts?: number }[] = []

  private mseAppendFrame(nal: Uint8Array, isKey: boolean, pts?: number) {
    if (!this.useMse || !this.mseMediaSource) return
    if (this.mseMediaSource.readyState !== 'open') return
    if (this.mseNeedInit) { if (this.sps && this.pps) this.buildMseInitSegment(); else return }
    if (!this.mseSourceBuffer || !this.mseInitSegment) return
    // 无 init 段时丢弃非关键帧（解码器无法处理无 SPS/PPS 的 P 帧）
    if (!this.mseStarted && !isKey) return
    try {
      const nalBody = stripStartCode(nal)
      const nowMs = performance.now()
      if (pts != null && pts > 0) {
        if (this.mseFirstPts < 0) this.mseFirstPts = pts
        this.mseLastPts = pts
      }
      const { segment, tfdt } = muxMediaSegment({
        seq: this.mfhdSeq++,
        nalBody,
        pts: pts ?? null,
        wallMs: nowMs,
        startWallMs: this.mseStartWallMs,
        firstPts: this.mseFirstPts,
        lastPts: this.mseLastPts,
        isKey,
      })
      this.mseDecodeTime = tfdt

      // 关键帧 + 未初始化：合并 init + 首帧，避免分次 appendBuffer 被 updating=true 静默丢弃
      if (isKey && !this.mseStarted) {
        const init = new Uint8Array(this.mseInitSegment)
        const combined = new Uint8Array(init.length + segment.length)
        combined.set(init, 0)
        combined.set(segment, init.length)
        this.mseSourceBuffer.appendBuffer(combined)
        this.mseStarted = true
        this.framesOut++
        this.log(
          `[xiaoyu] MSE init+首帧合并喂入 (init=${init.length}B + frame=${segment.length}B)`
          + (pts != null ? ` pts=${pts} tfdt=${tfdt}` : ' wallclock'),
          'info',
        )
        if (this.mseVideoEl) {
          this.log('[xiaoyu] MSE 首帧喂入完成，尝试触发播放', 'info')
          this._tryPlayMseVideo('first_frame')
        }
        return
      }

      // 后续帧：updating 中则排队
      if (this.mseSourceBuffer.updating) {
        this.msePendingFrames.push({ nal, isKey, pts })
        if (this.msePendingFrames.length <= 3) {
          this.log(`[xiaoyu] MSE frame queued (${this.msePendingFrames.length} pending, updating=true)`, 'info')
        }
        return
      }

      this.mseSourceBuffer.appendBuffer(segment)
      this.framesOut++
    } catch (e: any) {
      this.log(`[xiaoyu] MSE append error: ${e.message}`, 'error')
    }
  }

  /** 排空等待队列中的帧（SourceBuffer.updating 结束后触发） */
  private _drainMsePending() {
    if (!this.mseSourceBuffer || this.mseSourceBuffer.updating) return
    while (this.msePendingFrames.length > 0 && !this.mseSourceBuffer.updating) {
      const pending = this.msePendingFrames.shift()!
      try {
        const nalBody = stripStartCode(pending.nal)
        const nowMs = performance.now()
        if (pending.pts != null && pending.pts > 0) {
          if (this.mseFirstPts < 0) this.mseFirstPts = pending.pts
          this.mseLastPts = pending.pts
        }
        const { segment, tfdt } = muxMediaSegment({
          seq: this.mfhdSeq++,
          nalBody,
          pts: pending.pts ?? null,
          wallMs: nowMs,
          startWallMs: this.mseStartWallMs,
          firstPts: this.mseFirstPts,
          lastPts: this.mseLastPts,
          isKey: pending.isKey,
        })
        this.mseDecodeTime = tfdt
        this.mseSourceBuffer.appendBuffer(segment)
        this.framesOut++
      } catch (e: any) {
        this.log(`[xiaoyu] MSE pending frame append error: ${e.message}`, 'error')
      }
    }
    if (this.msePendingFrames.length > 0) {
      this.log(`[xiaoyu] MSE drained queue, ${this.msePendingFrames.length} frames remaining`, 'info')
    }
  }
}
