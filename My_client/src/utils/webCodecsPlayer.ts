/**
 * WebCodecs 视频播放器 — 1:1 对标 xiaoyu/index.html L170-834
 *
 * 设计原则（用户明确要求）：
 *   - 凡是比 xiaoyu 差的解码器，一律删除重建对标 xiaoyu
 *   - 凡是比 xiaoyu 差的处理流程/逻辑，一律删除重建对标 xiaoyu
 *   - 严格按照 xiaoyu 的代码走；能力有限时完全对标 xiaoyu 内容甚至名字替换
 *
 * 本文件 100% 1:1 翻译 xiaoyu index.html L170-834 的脚本逻辑到 TypeScript class。
 * 已删除的"改进"（导致花屏的根因）：
 *   - AV1 路径（xiaoyu 不支持）
 *   - codecLocked / detectCodecFromNal 的"沪A88888"复杂嗅探（xiaoyu 用简单 detectCodecFromNal）
 *   - _internalH264FallbackDone / errorCount / MAX_ERRORS / _nalTypeName / pendingPaintIsKey
 *   - SPS/PPS 变化检测（xiaoyu L692,700 `if (paramsLocked) return`）
 *   - AVCC-DIAG / WS-FEED / PIXEL-CHK 诊断日志
 *   - PLAUSIBLE_SPS_MIN/MAX、PLAUSIBLE_PPS_MIN/MAX、HEVC_PARAM_STRICT_MAX 复杂门限
 *
 * 保留的外部接口（h264Player.ts 调用）：
 *   - new WebCodecsPlayer(canvas)
 *   - setVideoCodec / feed / start / stop / close
 *   - onFrame / onCodecFallback / onFatal / onDecoderError 回调
 *   - renderQueue getter / bitrateKbps / receivedFrames / decodedFrames / droppedFrames / stats
 */

/** [xiaoyu 1:1 对齐 L530] 滤除垃圾帧：IDR/I slice 最小字节数 */
const MIN_IDR_BYTES = 800
/** [xiaoyu 1:1 对齐 L531] 滤除垃圾帧：普通 P slice 最小字节数 */
const MIN_P_BYTES = 48

/** FU-A/FU-B/HEVC-FU 重组状态（1:1 对齐 xiaoyu fuA 全局对象 L205） */
interface FuState {
  buf: Uint8Array | null
  active: boolean
  hevc: boolean
}

export class WebCodecsPlayer {
  /** 检查 WebCodecs VideoDecoder 是否可用
   *  [关键修复] 真实检测WebCodecs是否可用
   *  在HTTP环境下，Chrome会禁用WebCodecs API
   *  需要通过此方法检测并决定是否使用WebCodecs
   */
  static isSupported(): boolean {
    return typeof VideoDecoder !== 'undefined'
  }

  /** 实例属性：WebCodecs是否真的可用（由ensureDecoder设置） */
  public webCodecsAvailable = true

  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D | null

  // [xiaoyu 1:1 L192-204 全局变量] 解码器状态
  private decoder: VideoDecoder | null = null
  private sps: Uint8Array | null = null
  private pps: Uint8Array | null = null
  private vps: Uint8Array | null = null
  private configured = false
  private paramsLocked = false
  private waitingKey = true // xiaoyu needKey
  private streamCodec: 'auto' | 'h264' | 'h265' = 'auto' // xiaoyu streamCodec
  private fuA: FuState = { buf: null, active: false, hevc: false }

  // [xiaoyu 1:1 L197-203 计数器]
  private framesIn = 0
  private framesOut = 0
  private nextTsUs = 0 // xiaoyu decodeTs
  private droppedFrames = 0
  private binaryCount = 0
  private metaCount = 0

  // [xiaoyu 1:1 L201,299 渲染]
  private pendingPaint: VideoFrame | null = null
  private paintScheduled = false

  // [carptms 兼容 OSD 统计]
  private _recvBytes = 0
  private _recvBytesTs = performance.now()
  private _recvBytesWindow = 0
  public bitrateKbps = 0
  public paintedFrames = 0

  // [carptms 兼容外部回调]
  onFrame?: (type: string, size: number) => void
  onCodecFallback?: (actual: 'H264' | 'H265' | 'AV1') => void
  onFatal?: (reason: string) => void
  onDecoderError?: (e: Error) => void

  /** [carptms 兼容] 旧 renderQueue getter，返回 0/1 元素数组表示 pendingPaint 状态 */
  get renderQueue(): number[] {
    return this.pendingPaint ? [0] : []
  }

  /** [carptms 兼容 OSD] receivedFrames = 喂入帧数（xiaoyu framesIn） */
  get receivedFrames(): number { return this.framesIn }
  /** [carptms 兼容 OSD] decodedFrames = 解码成功帧数（xiaoyu framesOut） */
  get decodedFrames(): number { return this.framesOut }
  /** [carptms 兼容 OSD] droppedFrames 直接暴露 */
  // droppedFrames 已是 public 字段

  /** [carptms 兼容] VideoCodec 类型仅用于 setVideoCodec 接口签名 */
  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas
    this.ctx = canvas.getContext('2d')
  }

  /**
   * [carptms 兼容接口] 设置初始 codec 提示。
   *   xiaoyu 没有 setVideoCodec（streamCodec='auto' 由 detectCodecFromNal 嗅探决定）。
   *   这里仅做 hint：如果是 H264/H265 就预先设 streamCodec，但仍允许 detectCodecFromNal 用强证据覆盖。
   *   'AV1' 在 xiaoyu 不支持，忽略（保持 auto）。
   */
  setVideoCodec(codec: 'H264' | 'H265' | 'AV1') {
    if (this.streamCodec !== 'auto') return // 已锁定，不覆盖
    if (codec === 'H264') this.streamCodec = 'h264'
    else if (codec === 'H265') this.streamCodec = 'h265'
    // 'AV1' 忽略（xiaoyu 不支持）
  }

  /** [carptms 兼容接口] start() — xiaoyu 无显式启动，decoder 在 ensureDecoder 时创建。no-op */
  start() {}

  /** [carptms 兼容接口] stop() — 1:1 对齐 xiaoyu stopWs L276-300 */
  stop() {
    if (this.decoder) {
      try { if (this.decoder.state !== 'closed') this.decoder.close() } catch {}
      this.decoder = null
    }
    this.sps = null
    this.pps = null
    this.vps = null
    this.configured = false
    this.paramsLocked = false
    this.streamCodec = 'auto'
    this.waitingKey = true
    this.fuA = { buf: null, active: false, hevc: false }
    this.nextTsUs = 0
    this.droppedFrames = 0
    if (this.pendingPaint) {
      try { this.pendingPaint.close() } catch {}
      this.pendingPaint = null
    }
    this.paintScheduled = false
  }

  /** [carptms 兼容接口] close() = stop() */
  close() { this.stop() }

  // ============================================================================
  // [xiaoyu 1:1 L302-308] 参数集合理性检查
  // ============================================================================

  private isPlausibleSps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 8 && nal.length <= 128 && (nal[0] & 0x1f) === 7
  }

  private isPlausiblePps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 2 && nal.length <= 64 && (nal[0] & 0x1f) === 8
  }

  // ============================================================================
  // [xiaoyu 1:1 L331-336] Uint8Array 拼接
  // ============================================================================

  private concatU8(a: Uint8Array, b: Uint8Array): Uint8Array {
    const o = new Uint8Array(a.length + b.length)
    o.set(a, 0)
    o.set(b, a.length)
    return o
  }

  // ============================================================================
  // [xiaoyu 1:1 L338-340] NAL 类型
  // ============================================================================

  private nalType(nal: Uint8Array): number {
    return nal.length ? nal[0] & 0x1f : 0
  }

  private h265NalType(nal: Uint8Array): number {
    if (!nal || nal.length < 2) return -1
    return (nal[0] >> 1) & 0x3f
  }

  // ============================================================================
  // [xiaoyu 1:1 L342-373] splitAnnexB
  // ============================================================================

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
    // Bare single NAL (no start code)
    if (!nals.length && u8.length > 1 && ((u8[0] >> 7) & 1) === 0) {
      nals.push(u8)
    }
    return nals
  }

  // ============================================================================
  // [xiaoyu 1:1 L376-444] expandRtp — FU-A(28)/FU-B(29)/STAP-A(24)/HEVC-FU(49)
  // ============================================================================

  private expandRtp(nal: Uint8Array): Uint8Array[] {
    if (!nal.length) return []
    // HEVC FU (type 49)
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

  // ============================================================================
  // [xiaoyu 1:1 L446-454] toLengthPrefixe 4B 大端长度前缀
  // ============================================================================

  private toLengthPrefixed(nal: Uint8Array): Uint8Array {
    const out = new Uint8Array(4 + nal.length)
    out[0] = (nal.length >>> 24) & 0xff
    out[1] = (nal.length >>> 16) & 0xff
    out[2] = (nal.length >>> 8) & 0xff
    out[3] = nal.length & 0xff
    out.set(nal, 4)
    return out
  }

  // ============================================================================
  // [xiaoyu 1:1 L456-473] buildAvcC
  // ============================================================================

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

  // ============================================================================
  // [xiaoyu 1:1 L475-478] codecFromSps
  // ============================================================================

  private codecFromSps(spsNal: Uint8Array): string {
    const hex = [...spsNal.subarray(1, 4)].map((b) => b.toString(16).padStart(2, '0')).join('')
    return 'avc1.' + hex
  }

  // ============================================================================
  // [xiaoyu 1:1 L480-503] ensureDecoder
  // ============================================================================

  private ensureDecoder(): boolean {
    if (this.decoder && this.decoder.state !== 'closed') return true
    if (typeof VideoDecoder === 'undefined') {
      console.warn('[WebCodecs] VideoDecoder not supported — cannot create decoder')
      this.webCodecsAvailable = false
      return false
    }
    try {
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
          console.error('[WebCodecs] VideoDecoder error:', e)
          this.waitingKey = true
          this.onDecoderError?.(e)
        },
      })
      this.configured = false
      this.webCodecsAvailable = true
      return true
    } catch (e) {
      console.error('[WebCodecs] Failed to create VideoDecoder:', e)
      this.webCodecsAvailable = false
      return false
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L505-526] paintLatest
  // ============================================================================

  private paintLatest() {
    this.paintScheduled = false
    const frame = this.pendingPaint
    this.pendingPaint = null
    if (!frame || !this.ctx) return
    try {
      const w = frame.displayWidth || frame.codedWidth
      const h = frame.displayHeight || frame.codedHeight
      if (this.canvas.width !== w) this.canvas.width = w
      if (this.canvas.height !== h) this.canvas.height = h
      this.ctx.drawImage(frame, 0, 0, w, h)
      this.paintedFrames++
      this.onFrame?.('I', w * h) // carptms OSD 兼容（type 不区分 I/P，xiaoyu 也不区分）
    } catch {
      // 忽略偶发绘制失败
    } finally {
      try { frame.close() } catch {}
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L538-565] detectCodecFromNal
  // ============================================================================

  private detectCodecFromNal(nal: Uint8Array) {
    if (!nal || !nal.length) return
    const h264t = nal[0] & 0x1f
    // Strong H.264 signal
    if (h264t === 7 && this.isPlausibleSps(nal)) {
      if (this.streamCodec !== 'h264') {
        this.streamCodec = 'h264'
        this.vps = null
        console.log('[xiaoyu] Detected H.264 from SPS NAL (' + nal.length + 'B)')
      }
      return
    }
    if (h264t === 8 && this.isPlausiblePps(nal)) {
      if (this.streamCodec !== 'h264') {
        this.streamCodec = 'h264'
        this.vps = null
        console.log('[xiaoyu] Detected H.264 from PPS NAL (' + nal.length + 'B)')
      }
      return
    }
    if (this.streamCodec !== 'auto') return
    const h265t = this.h265NalType(nal)
    // Real HEVC VPS/SPS are small; multi-KB "type 32" is misread H.264
    if ((h265t === 32 || h265t === 33 || h265t === 34) && nal.length >= 8 && nal.length <= 256) {
      this.streamCodec = 'h265'
      console.log('[xiaoyu] Detected H.265 from NAL type ' + h265t)
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L568-608] buildHvcC (HEVCDecoderConfigurationRecord)
  // ============================================================================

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
    out[o++] = 1 // configurationVersion
    out[o++] = 1 // general_profile_space/tier/idc simplified
    out[o++] = 0x60
    out[o++] = 0
    out[o++] = 0
    out[o++] = 0
    for (let i = 0; i < 6; i++) out[o++] = 0 // constraint flags
    out[o++] = 93 // general_level_idc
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

  // ============================================================================
  // [xiaoyu 1:1 L610-639] configureIfReady
  // ============================================================================

  private configureIfReady(): boolean {
    if (this.configured) return false
    // ensureDecoder() returns false if VideoDecoder not available
    if (!this.ensureDecoder()) {
      return false
    }
    try {
      if (this.streamCodec === 'h265') {
        if (!this.vps || !this.sps || !this.pps) return false
        const desc = this.buildHvcC(this.vps, this.sps, this.pps)
        const codec = 'hvc1.1.6.L93.B0'
        this.decoder!.configure({ codec, description: desc, optimizeForLatency: true })
        this.configured = true
        this.paramsLocked = true
        this.waitingKey = true
        console.log(`[xiaoyu] VideoDecoder configured ${codec}, hvcC=${desc.length}B (H.265 locked)`)
        return true
      }
      // H.264
      if (!this.sps || !this.pps) return false
      const desc = this.buildAvcC(this.sps, this.pps)
      const codec = this.codecFromSps(this.sps)
      this.decoder!.configure({ codec, description: desc, optimizeForLatency: true })
      this.configured = true
      this.paramsLocked = true
      this.waitingKey = true
      console.log(`[xiaoyu] VideoDecoder configured ${codec}, avcC=${desc.length}B (H.264 locked)`)
      return true
    } catch (e) {
      console.error('[xiaoyu] configure failed:', e, '(codec=' + this.streamCodec + ')')
      this.onFatal?.(`configure failed: ${e instanceof Error ? e.message : String(e)}`)
      return false
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L641-681] decodeAvccNals
  // ============================================================================

  private decodeAvccNals(nals: Uint8Array[], isKey: boolean) {
    if (!this.configured || !this.decoder || this.decoder.state !== 'configured') return
    if (this.waitingKey && !isKey) return
    if (!nals.length) return
    const largest = nals.reduce((m, n) => Math.max(m, n.length), 0)
    if (isKey && largest < MIN_IDR_BYTES) return
    if (!isKey && largest < MIN_P_BYTES) return

    // Low-latency: if decoder is behind, drop delta frames
    if (this.decoder.decodeQueueSize > 2 && !isKey) {
      this.droppedFrames++
      return
    }
    if (this.decoder.decodeQueueSize > 8) {
      this.droppedFrames++
      this.waitingKey = true
      return
    }

    this.waitingKey = false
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
      this.nextTsUs += 40000 // ~25fps in microseconds
      this.decoder.decode(new EncodedVideoChunk({
        type: isKey ? 'key' : 'delta',
        timestamp: this.nextTsUs,
        data: chunk,
      }))
    } catch (e) {
      console.error('[xiaoyu] decode() failed:', e)
      this.waitingKey = true
      this.onDecoderError?.(e instanceof Error ? e : new Error(String(e)))
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L683-721] processExpandedNal — H.264 主路径
  // ============================================================================

  private processExpandedNal(nal: Uint8Array) {
    this.detectCodecFromNal(nal)
    if (this.streamCodec === 'h265') {
      this.processH265Nal(nal)
      return
    }
    // Default / H.264 path
    const t = this.nalType(nal)
    if (t === 7) {
      if (this.paramsLocked) return
      if (!this.isPlausibleSps(nal)) return
      this.sps = new Uint8Array(nal)
      console.log('[xiaoyu] Got H264 SPS ' + nal.length + 'B')
      this.configureIfReady()
      return
    }
    if (t === 8) {
      if (this.paramsLocked) return
      if (!this.isPlausiblePps(nal)) return
      this.pps = new Uint8Array(nal)
      console.log('[xiaoyu] Got H264 PPS ' + nal.length + 'B')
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
    if (this.waitingKey && !isKey) return
    if (isKey && this.sps && this.pps) {
      if (this.framesOut === 0) console.log('[xiaoyu] Decoding H264 IDR ' + nal.length + 'B')
      this.decodeAvccNals([this.sps, this.pps, nal], true)
    } else {
      this.decodeAvccNals([nal], isKey)
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L723-768] processH265Nal — H.265 路径
  // ============================================================================

  private processH265Nal(nal: Uint8Array) {
    if (nal.length < 2) return
    const t = this.h265NalType(nal)
    if (t === 32) {
      if (this.paramsLocked) return
      if (nal.length > 256) {
        // Mis-tagged H.264 slice; force H.264 path
        this.streamCodec = 'h264'
        this.vps = null
        this.processExpandedNal(nal)
        return
      }
      this.vps = new Uint8Array(nal)
      console.log('[xiaoyu] Got H265 VPS ' + nal.length + 'B')
      this.configureIfReady()
      return
    }
    if (t === 33) {
      if (this.paramsLocked) return
      // ★ [P2-2] 与 VPS(32) 同阈值：SPS ≤256B 才是真实参数集
      if (nal.length > 256) {
        this.streamCodec = 'h264'
        this.vps = null
        this.processExpandedNal(nal)
        return
      }
      this.sps = new Uint8Array(nal)
      console.log('[xiaoyu] Got H265 SPS ' + nal.length + 'B')
      this.configureIfReady()
      return
    }
    if (t === 34) {
      if (this.paramsLocked) return
      // ★ [P2-2] 与 VPS(32) 同阈值：PPS ≤256B 才是真实参数集
      if (nal.length > 256) {
        this.streamCodec = 'h264'
        this.vps = null
        this.processExpandedNal(nal)
        return
      }
      this.pps = new Uint8Array(nal)
      console.log('[xiaoyu] Got H265 PPS ' + nal.length + 'B')
      this.configureIfReady()
      return
    }
    if (t === 39 || t === 40) return // SEI
    const isKey = t === 19 || t === 20
    const isSlice = isKey || t === 0 || t === 1 || t === 21
    if (!isSlice) return
    if (isKey && nal.length < MIN_IDR_BYTES) return
    this.configureIfReady()
    if (!this.configured) return
    if (this.waitingKey && !isKey) return
    if (isKey && this.vps && this.sps && this.pps) {
      if (this.framesOut === 0) console.log('[xiaoyu] Decoding H265 IDR type=' + t + ' len=' + nal.length)
      this.decodeAvccNals([this.vps, this.sps, this.pps, nal], true)
    } else {
      this.decodeAvccNals([nal], isKey)
    }
  }

  // ============================================================================
  // [xiaoyu 1:1 L770-834] feedAnnexB — WS binary 喂入入口
  // ============================================================================

  /**
   * [carptms 兼容接口] feed(rawData: ArrayBuffer) — 等价 xiaoyu feedAnnexB(buf)。
   *   WS binary 直接喂入；由 webSocketStream.ts 的 onmessage 调用。
   */
  feed(rawData: ArrayBuffer) {
    this.framesIn++
    // [carptms OSD] 码率窗口统计
    const now = performance.now()
    this._recvBytesWindow += rawData.byteLength
    this._recvBytes += rawData.byteLength
    if (now - this._recvBytesTs >= 1000) {
      this.bitrateKbps = Math.round((this._recvBytesWindow * 8) / (now - this._recvBytesTs))
      this._recvBytesWindow = 0
      this._recvBytesTs = now
    }

    let u8: Uint8Array = new Uint8Array(rawData)
    // [xiaoyu 1:1 L773-779] 剥离双重 start code
    while (
      u8.length >= 8 &&
      u8[0] === 0 && u8[1] === 0 && u8[2] === 0 && u8[3] === 1 &&
      u8[4] === 0 && u8[5] === 0 && u8[6] === 0 && u8[7] === 1
    ) {
      u8 = u8.subarray(4)
    }

    // [xiaoyu 1:1 L781-792] splitAnnexB
    let units = this.splitAnnexB(u8)
    if (!units.length && u8.length > 1) {
      units = [u8]
    }
    if (!units.length) {
      if (this.binaryCount <= 3) {
        const head = [...u8.subarray(0, Math.min(16, u8.length))].map((b) => b.toString(16).padStart(2, '0')).join(' ')
        console.error('[xiaoyu] Empty binary ' + u8.length + 'B head=' + head)
      }
      return
    }

    // [xiaoyu 1:1 L793-804] expand RTP 容器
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

    // [xiaoyu 1:1 L805-816] NAL 排序：参数集=0 → 关键帧=1 → P/B=2
    expanded.sort((a, b) => {
      const rank = (nal: Uint8Array): number => {
        const t = nal[0] & 0x1f
        if (t === 7 || t === 8 || t === 6 || t === 9) return 0
        const h = (nal[0] >> 1) & 0x3f
        if ((h === 32 || h === 33 || h === 34) && nal.length <= 128) return 0
        if (t === 5 || h === 19 || h === 20) return 1
        return 2
      }
      return rank(a) - rank(b)
    })

    if (this.binaryCount <= 2) {
      const desc = expanded
        .map((nal) => {
          const avc = nal[0] & 0x1f
          if (avc >= 1 && avc <= 23 && (nal.length > 256 || avc === 1 || avc === 5 || avc === 7 || avc === 8)) {
            return 'h264:' + avc + '(' + nal.length + 'B)'
          }
          if (this.streamCodec === 'h265' || ((nal[0] >> 1) & 0x3f) >= 32) {
            return 'h265:' + this.h265NalType(nal) + '(' + nal.length + 'B)'
          }
          return 'h264:' + avc + '(' + nal.length + 'B)'
        })
        .join(', ')
      console.log('[xiaoyu] NAL types in binary #' + this.binaryCount + ': ' + (desc || '(FU pending)'))
    }

    this.binaryCount++
    for (const nal of expanded) this.processExpandedNal(nal)
  }

  // ============================================================================
  // [carptms OSD 兼容] stats getter — 提供给 VideoCenter OSD 显示
  //   字段对齐 xiaoyu index.html 中的指标
  // ============================================================================

  get stats() {
    return {
      codec: this.streamCodec,
      configured: this.configured,
      decodeQueue: this.decoder?.decodeQueueSize ?? 0,
      renderQueue: this.renderQueue.length,
      waitingKey: this.waitingKey,
      paramsLocked: this.paramsLocked,
      receivedFrames: this.framesIn,
      decodedFrames: this.framesOut,
      paintedFrames: this.paintedFrames,
      droppedFrames: this.droppedFrames,
      binaryCount: this.binaryCount,
      metaCount: this.metaCount,
      bitrateKbps: this.bitrateKbps,
      // OSD 兼容字段
      codecLocked: this.paramsLocked,
      sniffSummary: '',
      errorCount: 0,
      lastNalType: 0,
      lastNalSize: 0,
      idrCount: 0,
    }
  }
}
