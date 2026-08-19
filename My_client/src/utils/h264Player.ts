import { H264MsePlayer } from './h264Decoder'
import { AacDecoder } from './aacDecoder'
import { G711Decoder, G711Type } from './g711Decoder'
import { WebCodecsPlayer } from './webCodecsPlayer'
import { vlog, vwarn } from './videoDebug'

// [xiaoyu 1:1 对齐] 删除 detectVideoCodecFromBitstream 函数：
//   xiaoyu.html 没有"外层 Codec 二次校验"逻辑，完全依赖 wcPlayer 内部的
//   detectCodecFromNal (L528-555) 逐 NAL 嗅探。carptms 之前在外层 H264CanvasPlayer
//   做的 detectVideoCodecFromBitstream 与 wcPlayer 内部嗅探冗余，且触发
//   setVideoCodec → stop+start 重建会中断解码参考链 → 花屏。
//   wcPlayer 内部 detectCodecFromNal 已 1:1 对齐 xiaoyu L528-555，足以处理
//   后端误判（沪A88888 类场景），不需要外层二次校验。

export interface FrameMeta {
  streamId: string
  frameType: string
  timestamp: number
  sequence: number
  /** 视频编码类型：h264 / h265 / av1（由后端 WebSocket 消息传递） */
  codec?: string
}

export interface AudioMeta {
  timestamp: number
  codec: string
  sampleRate: number
}

/** 视频编码类型（决定 NALU/OBU 解析与解码器配置路径） */
export type VideoCodec = 'H264' | 'H265' | 'AV1'

/**
 * 对外暴露的播放器句柄（结构化类型）。
 * Vue 的 ref() 会经 UnwrapRef 展开类型、丢失类的私有成员，
 * 在响应式容器（如 VideoSlot.player）上直接声明 H264CanvasPlayer 会报
 * 结构不兼容，故统一用此公开 API 接口作为持有类型。
 */
export interface VideoPlayerHandle {
  onFrameData(data: ArrayBuffer, expectStreamId?: string): void
  start(): void
  stop(): void
  onFrameMeta(meta: FrameMeta): void
  onAudioMeta(meta: AudioMeta): void
  onAudioData(data: ArrayBuffer, pts?: number): void
  setAudioEnabled(enabled: boolean): void
  getAudioEnabled(): boolean
  setVolume(volume: number): void
  getVolume(): number
  /** 设置视频编码类型（需在 start() 之前调用） */
  setVideoCodec(codec: VideoCodec): void
  /** [P2修复] 获取播放器实际绘制的 FPS（区别于 ingest FPS） */
  getPaintedFps(): number
  /** [P2修复] 获取已绘制帧数（用于 watchdog 判断是否真正解码出画面） */
  getPaintedFrameCount(): number
}

/**
 * Phase 4 修复：解码器池 — 按 (stream_id, canvas) 二元组隔离解码器实例。
 *
 * [黑屏修复] 绝对禁止仅按 stream_id 做全局单例：
 *   - 用户在 4 个窗口重复选同一辆车同通道（或 detectDeviceChannel 误判导致 4 个 slot 用同一 stream_id）
 *   - 若仅按 stream_id 复用，getOrCreate() 会丢弃后 3 次传入的不同 canvas 参数
 *   - 结果：4 个 slot 绑定同一个 player 实例，player 内部只持有第 0 个 slot 的 canvas → 后 3 个 canvas 永远没人绘制 → 黑屏 FPS=18
 *
 * 正确策略：同一个 canvas 元素多次注册同一 stream → 返回同一个 player；
 * 不同 canvas 即使同一 stream，也必须创建独立 player 实例（各自绘制到自己的 canvas）。
 * 外部 key = `${canvas_identity}::${streamId}`
 */
export class H264DecoderPool {
  private pool = new Map<string, H264CanvasPlayer>()
  /** canvas 实例自增身份（避免 Map 存 WeakRef，兼容老浏览器） */
  private canvasIdent = new WeakMap<HTMLCanvasElement, number>()
  private nextIdent = 1

  private keyFor(streamId: string, canvas: HTMLCanvasElement): string {
    let ident = this.canvasIdent.get(canvas)
    if (ident == null) {
      ident = this.nextIdent++
      this.canvasIdent.set(canvas, ident)
    }
    return `${ident}::${streamId}`
  }

  getOrCreate(streamId: string, canvas: HTMLCanvasElement): H264CanvasPlayer {
    const key = this.keyFor(streamId, canvas)
    let player = this.pool.get(key)
    if (!player) {
      player = new H264CanvasPlayer(canvas, streamId)
      this.pool.set(key, player)
    } else {
      // 极端情况：外部复用了同一个 key 但实际传了不同 canvas（WeakMap 标识未变/理论不会），兜底重绑
      if ((player as unknown as { canvas: HTMLCanvasElement }).canvas !== canvas) {
        player = new H264CanvasPlayer(canvas, streamId)
        this.pool.set(key, player)
      }
    }
    return player
  }

  get(streamId: string): H264CanvasPlayer | undefined {
    // 仅 stream_id 无 canvas：返回第一个匹配项（兼容旧代码只读路径；不保证唯一性）
    for (const [k, p] of this.pool) {
      if (k.endsWith('::' + streamId)) return p
    }
    return undefined
  }

  stop(streamId: string) {
    const toDelete: string[] = []
    for (const [k, p] of this.pool) {
      if (k.endsWith('::' + streamId)) {
        p.stop()
        toDelete.push(k)
      }
    }
    for (const k of toDelete) this.pool.delete(k)
  }

  stopAll() {
    for (const [, p] of this.pool) {
      p.stop()
    }
    this.pool.clear()
  }

  get size(): number {
    return this.pool.size
  }
}

export class H264CanvasPlayer {
  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D
  private streamId: string
  private frameCount = 0
  /** 零宽异常检测定时器（排查设备返回 0x0 分辨率场景） */
  private _vwCheckInterval: ReturnType<typeof setInterval> | null = null
  private _vwZeroLogged = false
  private fps = 0
  private lastFrameTime = 0
  private active = false
  private lastMeta: FrameMeta | null = null
  private animId: number | null = null
  private msePlayer: H264MsePlayer | null = null
  private wcPlayer: WebCodecsPlayer | null = null
  /** 当前解码引擎：webcodecs（低延迟主路径）或 mse（兼容回退） */
  private engine: 'webcodecs' | 'mse' = 'mse'
  private videoEl: HTMLVideoElement | null = null
  private audioDecoder: G711Decoder | null = null
  /** AAC 音频解码器（与 G711Decoder 互斥使用，按 audioMeta.codec 选择） */
  private aacDecoder: AacDecoder | null = null
  /** AAC 解码器共享的 AudioContext / GainNode（懒初始化） */
  private aacAudioContext: AudioContext | null = null
  private aacGainNode: GainNode | null = null
  private audioEnabled = false
  private audioVolume = 1.0
  /** 视频编码类型：H.264（默认）/ H.265 / AV1；start() 前由上层设置 */
  private videoCodec: VideoCodec = 'H264'
  // 缓存canvas尺寸，避免每帧设置width/height导致清空画布（花屏原因）
  private cachedWidth = 0
  private cachedHeight = 0
  // OSD 限频：每 500ms 重绘一次状态条（原每帧重绘浪费 fillText 开销）
  private lastOsdDraw = 0
  /** [黑屏终极兜底] WebCodecs 首帧超时 watchdog：start() 之后若 8s 内 frameCount=0 → fallback MSE */
  private _wcFirstFrameTimer: ReturnType<typeof setTimeout> | null = null
  private readonly WC_FIRST_FRAME_TIMEOUT_MS = 8000
  /** [花屏ROOT修复] WebCodecs 引擎：wcPlayer 内部 renderLoop 已按 frame.displayWidth/Height
   *  设置 canvas.width/height 并 drawImage，本 H264CanvasPlayer 外层 render() 再把 canvas 尺寸
   *  改成 CSS clientWidth/clientHeight 会 GPU 清空整个已画好帧 → 花屏/半透明马赛克。
   *  webcodecs 下：1) 外层 NEVER 重置 canvas.width/height；2) OSD 画在 wc 绘制好的像素尺寸上。 */
  private _wcLastPainted: number = 0
  // [xiaoyu 1:1 对齐] 删除 _codecAutoCheckRemaining / _codecAutoCorrected / _pendingFrames：
  //   xiaoyu.html 没有外层 Codec 二次校验和帧缓存回放，完全依赖 wcPlayer 内部
  //   detectCodecFromNal 嗅探 + paramsLocked 锁定。外层二次校验会触发 setVideoCodec
  //   → stop+start 重建，中断解码参考链 → 花屏。

  constructor(canvas: HTMLCanvasElement, streamId?: string) {
    this.canvas = canvas
    this.streamId = streamId || ''
    this.ctx = canvas.getContext('2d')!
    this.cachedWidth = canvas.width || 640
    this.cachedHeight = canvas.height || 360
  }

  /**
   * 带	stream_id 校验的帧投喂，拒绝处理不匹配 stream_id 的帧防止跨流交错。
   *
   * [xiaoyu 1:1 对齐] 删除外层 Codec 二次校验 + _pendingFrames 回放：
   *   xiaoyu.html 的 feedAnnexB 直接调用 wcPlayer 内部流程，不做外层 codec 检测。
   *   wcPlayer 内部 detectCodecFromNal (L528-555) 已对齐 xiaoyu 嗅探逻辑，
   *   能处理沪A88888类后端误判场景，不需要外层二次校验。
   *   外层二次校验会触发 setVideoCodec → stop+start 重建，中断解码参考链 → 花屏。
   */
  onFrameData(data: ArrayBuffer, expectStreamId?: string) {
    if (expectStreamId && this.streamId && expectStreamId !== this.streamId) {
      console.warn(
        `[DecoderPool] Stream mismatch: expected ${this.streamId}, got ${expectStreamId}, rejecting frame`,
      )
      return
    }

    if (this.wcPlayer) {
      this.wcPlayer.feed(data)
    } else if (this.msePlayer) {
      this.msePlayer.feed(data)
    }
  }

  /** 设置视频编码类型（需在 start() 之前调用，决定 NALU/OBU 解析与解码器配置路径）
   * [H.265修复] codec 变化时重置所有解码引擎状态，确保新 codec 生效。
   * ★ [xiaoyu 1:1 对齐] 删除自创 800ms CODEC_SWITCH 抖动窗口：后端现在单 NAL+稳定 codec 锁定，
   *   不需要再用时间窗口阻挡 codec 切换；任何真实 codec 变更立即生效（重建引擎）。
   */
  setVideoCodec(codec: VideoCodec) {
    if (this.videoCodec === codec) return
    this.videoCodec = codec
    // codec 变化必须重置引擎状态，否则旧引擎残留导致新 codec 不生效
    // 典型场景：H.264 → H.265 切换时 WebCodecs 引擎残留
    if (this.active) {
      // 正在运行 → 重建引擎（先清理再重建）
      this.stop()
      // 重置所有状态
      this.engine = 'mse'
      this.frameCount = 0
      // 重新启动
      this.start()
    } else {
      // 未启动 → 仅重置引擎等状态
      this.engine = 'mse'
    }
    vlog(`[VIDEO] Codec changed to ${codec}, engine state reset`)
  }

  /** [P2修复] 返回实际绘制 FPS（区别于 hub ingest FPS） */
  getPaintedFps(): number {
    return this.fps
  }

  /** [P2修复] 返回已绘制帧数 */
  getPaintedFrameCount(): number {
    return this.frameCount
  }

  start() {
    this.active = true

    // 引擎选择策略：
    // 1. WebCodecs 可用（HTTPS 安全上下文）→ WebCodecs 主路径（低延迟、硬解）
    // 2. WebCodecs 不可用（HTTP 环境）→ MSE 回退路径（Chrome MSE 支持 H.264）
    // 3. H.265/AV1 不走 MSE（Chrome MSE 不支持 HEVC/AV1），仅走 WebCodecs
    const isWebCodecsOk = WebCodecsPlayer.isSupported()
    const isHevcOrAv1 = this.videoCodec === 'H265' || this.videoCodec === 'AV1'

    if (isWebCodecsOk) {
      this.startWebCodecs()
    } else if (!isHevcOrAv1) {
      console.info('[VIDEO] WebCodecs not available (HTTP environment), falling back to MSE for H.264')
      this.startMse()
    } else {
      // ★ [P2修复 fix5] HTTP + HEVC/AV1：Chrome MSE 不支持 H.265，继续走 MSE/H264 fallback
      //   会把合法的 HEVC VPS/SPS/PPS 当 H.264 Annex B 吞入 → SourceBuffer append 抛错或永久黑屏。
      //   对齐 xiaoyu：只依赖 WebCodecs 走 HEVC，HTTP 环境下启动一个"兜底提示占位"，
      //   控制台明确给出警告但不让 MSE 接收错误码流。如果后续后端/设备重新推送 H264，
      //   onFrameData codec 自动校验会切换到 H.264 并自动重建 MSE。
      console.error(
        `[VIDEO-ENGINE-BLOCK] WebCodecs unavailable (HTTP non-secure context) + codec=${this.videoCodec} (HEVC/AV1). ` +
          `Chrome MSE does NOT support HEVC/AV1, so MSE fallback is DISABLED for ${this.videoCodec}. ` +
          `Please open this page in HTTPS or use the latest Chrome with #enable-insecure-private-network-requests, ` +
          `or ask the device/backend to stream H.264 for HTTP playback. stream=${this.streamId}`,
      )
      // 不启动 MSE，也不把 videoCodec 误改成 H264（保持后端声明值，等 onFrameData 自动校验纠正）。
      //   这样 canvas 为空白而不是 MSE 接收错误码流污染状态。
    }

    this.audioDecoder = new G711Decoder(G711Type.ALAW, 8000, 1)
    if (this.audioEnabled) {
      this.audioDecoder.setVolume(this.audioVolume)
    }

    this.animId = requestAnimationFrame(() => this.render())
  }

  /** WebCodecs 主路径：NALU → AVCC/HVCC → VideoDecoder 硬解 → canvas 直绘（无 video 元素/DOM 叠加） */
  private startWebCodecs() {
    this.engine = 'webcodecs'
    this.wcPlayer = new WebCodecsPlayer(this.canvas)
    // 传递视频编码类型，决定 NALU 解析与 description 构建（avcC/hvcC）
    this.wcPlayer.setVideoCodec(this.videoCodec)
    this.wcPlayer.onFrame = (type: string) => {
      // [黑屏兜底] 首帧到达 → 取消 watchdog 超时
      if (this._wcFirstFrameTimer) {
        clearTimeout(this._wcFirstFrameTimer)
        this._wcFirstFrameTimer = null
      }
      // [花屏ROOT修复] wcPlayer 内部画好帧后立即记录时间戳，外层 render() 据此重绘 OSD
      this._wcLastPainted = performance.now()
      this.trackFrame(type)
      // [花屏ROOT修复] wcPlayer 已 drawImage，现在立刻在同一像素尺寸 canvas 上叠加 OSD
      //  （因为 canvas.width/height 刚被 wc 设置为 frame.displayWidth/Height，必须用原值绘制，
      //   且之后不再 touch canvas.width/height，否则清空画面）
      const cw = this.canvas.width
      const ch = this.canvas.height
      if (cw > 0 && ch > 0) {
        const now = performance.now()
        this.lastOsdDraw = now
        this.drawOsd(cw, ch)
      }
    }
    // [fix] wcPlayer 内部 HEVC configure failed 已 fallback 为 H264，
    //       同步上层 videoCodec 避免 onFatal→重建→setVideoCodec(H265)→再次 configure failed
    this.wcPlayer.onCodecFallback = (actual) => {
      if (this.videoCodec !== actual) {
        console.warn(`[VIDEO] WebCodecs codec fallback: ${this.videoCodec} → ${actual}（上层同步）`)
        this.videoCodec = actual
      }
    }
    this.wcPlayer.onFatal = (reason: string) => {
      // [xiaoyu 重构] 所有 codec 均不回退 MSE，统一重建 WebCodecs
      console.warn(`[VIDEO] WebCodecs ${this.videoCodec} fatal(${reason}) - 重建 WebCodecs 解码器`)
      if (this._wcFirstFrameTimer) {
        clearTimeout(this._wcFirstFrameTimer)
        this._wcFirstFrameTimer = null
      }
      if (this.wcPlayer) {
        this.wcPlayer.stop()
        this.wcPlayer = null
      }
      // 延迟 500ms 后重建（避免立即重试的竞态）
      setTimeout(() => {
        if (!this.active || this.engine !== 'webcodecs') return
        this.startWebCodecs()
      }, 500)
    }
    this.wcPlayer.start()

    // [xiaoyu 重构] watchdog 超时 → 重建 WebCodecs（不再回退 MSE）
    this._wcFirstFrameTimer = setTimeout(() => {
      if (!this.active || this.engine !== 'webcodecs') return
      if (this.frameCount === 0) {
        const codecsMsg = `codec=${this.videoCodec}`
        const wcCfgOk = !!(this.wcPlayer && (this.wcPlayer as unknown as { configured?: boolean }).configured)
        console.warn(
          `[VIDEO] WebCodecs ${this.WC_FIRST_FRAME_TIMEOUT_MS}ms 无首帧(${codecsMsg},configured=${wcCfgOk})→重建WebCodecs`,
        )
        if (this.wcPlayer) {
          this.wcPlayer.stop()
          this.wcPlayer = null
        }
        this.startWebCodecs()
      }
    }, this.WC_FIRST_FRAME_TIMEOUT_MS)

    vlog(
      `Engine: WebCodecs (low-latency primary), codec=${this.videoCodec}, stream=`,
      this.streamId,
    )
  }

  /** 两引擎共用的帧统计回调（FPS 指数平滑 + 突刺过滤） */
  private trackFrame(type: string) {
    this.frameCount++
    if (this.lastMeta) this.lastMeta.frameType = type
    const now = performance.now()
    const delta = now - this.lastFrameTime
    if (delta > 0 && Number.isFinite(delta)) {
      const instFps = 1000 / delta
      if (Number.isFinite(instFps) && instFps < 240) {
        this.fps = Math.round(this.fps * 0.9 + instFps * 0.1)
      }
    }
    this.lastFrameTime = now
  }

  /**
   * MSE 兼容路径（保留 v4 经验）：video 元素叠加在 canvas 之上（DOM 顺序 + zIndex），
   * MSE 把 fMP4 推到 videoEl，浏览器硬解后直接渲染到 video 元素。
   */
  private startMse() {
    this.engine = 'mse'
    const v = document.createElement('video')
    this.videoEl = v
    v.muted = true
    v.playsInline = true
    v.autoplay = true
    v.controls = false
    v.disablePictureInPicture = true
    v.disableRemotePlayback = true
    v.setAttribute('webkit-playsinline', 'true')
    v.setAttribute('x5-playsinline', 'true')

    v.addEventListener(
      'loadedmetadata',
      () => {
        vlog('loadedmetadata', { vw: v.videoWidth, vh: v.videoHeight })
      },
      { once: true },
    )
    v.addEventListener('error', () => {
      console.error('[VIDEO] videoEl error', v.error?.code, v.error?.message)
    })
    v.addEventListener('waiting', () => vwarn('waiting event - may be buffering'))
    v.addEventListener('stalled', () => vwarn('stalled event'))

    // 每 5 秒检测一次 videoWidth（仅 debug 开关下输出）
    this._vwCheckInterval = setInterval(() => {
      const vw = v.videoWidth || 0
      if (vw === 0 && this.frameCount > 30 && !this._vwZeroLogged) {
        vwarn('videoWidth=0 but frames arrived — fMP4 segment may be invalid', {
          frames: this.frameCount,
        })
        this._vwZeroLogged = true
      }
    }, 5000)

    const parent = this.canvas.parentElement
    if (parent) {
      v.style.position = 'absolute'
      v.style.top = '0'
      v.style.left = '0'
      v.style.width = '100%'
      v.style.height = '100%'
      v.style.objectFit = 'contain'
      v.style.zIndex = '10'
      v.style.backgroundColor = '#000'
      v.style.pointerEvents = 'none'
      parent.appendChild(v)
    } else {
      // 兜底：canvas 无父元素时移出可视区
      v.style.position = 'fixed'
      v.style.top = '-10000px'
      v.style.left = '-10000px'
      v.style.width = '640px'
      v.style.height = '480px'
      document.body.appendChild(v)
      console.warn('[VIDEO] canvas has no parent, using off-screen fallback')
    }

    this.msePlayer = new H264MsePlayer(v)
    // 传递视频编码类型，决定 fMP4 init segment（avc1+avcC 或 hvc1+hvcC）
    this.msePlayer.setVideoCodec(this.videoCodec)
    this.msePlayer.onFrame = (type: string) => this.trackFrame(type)
    this.msePlayer.start()

    // 延迟 play()：让 MSE sourceopen 先触发，init segment 先入队
    setTimeout(() => {
      v.play().catch((e: Error) => {
        vwarn('play() REJECTED:', e.name, e.message)
      })
    }, 100)
  }

  stop() {
    this.active = false
    if (this.animId) cancelAnimationFrame(this.animId)
    // stop 时务必清掉 watchdog，否则 8s 后回调触发 fallbackToMse 会把新 slot 搞乱
    if (this._wcFirstFrameTimer) {
      clearTimeout(this._wcFirstFrameTimer)
      this._wcFirstFrameTimer = null
    }
    if (this.wcPlayer) {
      this.wcPlayer.stop()
      this.wcPlayer = null
    }
    if (this.msePlayer) {
      this.msePlayer.stop()
      this.msePlayer = null
    }
    if (this._vwCheckInterval) {
      clearInterval(this._vwCheckInterval)
      this._vwCheckInterval = null
    }
    // 从 videoEl 实际的父元素中移除
    if (this.videoEl) {
      const parent = this.videoEl.parentElement
      if (parent) parent.removeChild(this.videoEl)
      this.videoEl = null
    }
    if (this.audioDecoder) {
      this.audioDecoder.stop()
      this.audioDecoder = null
    }
    // 清理 AAC 解码器及其 AudioContext
    this.aacDecoder = null
    if (this.aacAudioContext) {
      try {
        this.aacAudioContext.close()
      } catch {}
      this.aacAudioContext = null
      this.aacGainNode = null
    }
  }

  onFrameMeta(meta: FrameMeta) {
    this.lastMeta = meta
  }

  onAudioMeta(meta: AudioMeta) {
    const codecLower = meta.codec.toLowerCase()
    if (codecLower.includes('g711')) {
      // G.711 路径：切换 G711Decoder 类型
      const type = codecLower.includes('a') ? G711Type.ALAW : G711Type.MULAW
      this.audioDecoder = new G711Decoder(type, meta.sampleRate || 8000, 1)
      this.audioDecoder.setVolume(this.audioVolume)
      // 切换到 G.711 时清理 AAC 解码器
      this.aacDecoder = null
    } else if (codecLower.includes('aac')) {
      // AAC 路径：懒初始化 AacDecoder（共享 AudioContext）
      this.initAacDecoder()
    }
  }

  /** 懒初始化 AAC 解码器（AudioContext + GainNode + AacDecoder） */
  private initAacDecoder() {
    if (this.aacDecoder) return
    try {
      const Ctor =
        window.AudioContext ||
        (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
      if (!Ctor) return
      this.aacAudioContext = new Ctor()
      this.aacGainNode = this.aacAudioContext.createGain()
      this.aacGainNode.connect(this.aacAudioContext.destination)
      this.aacGainNode.gain.value = this.audioEnabled ? this.audioVolume : 0
      this.aacDecoder = new AacDecoder(this.aacAudioContext, this.aacGainNode)
    } catch (e) {
      console.warn('[AUDIO] AAC decoder init failed:', e)
    }
  }

  onAudioData(data: ArrayBuffer, pts?: number) {
    if (!this.audioEnabled) return
    // AAC 路径：decodeAudioData 异步解码 + 立即播放
    if (this.aacDecoder) {
      // 复制一份避免 decodeAudioData 转移所有权后影响调用方
      const buf = data.slice(0)
      this.aacDecoder.decode(buf).then((audioBuffer) => {
        if (audioBuffer && this.aacDecoder) {
          this.aacDecoder.play(audioBuffer, pts ?? 0)
        }
      })
      return
    }
    // G.711 路径：传入 PTS 给 jitter buffer（若未提供则退化为立即播放）
    if (this.audioDecoder) {
      const uint8Data = new Uint8Array(data)
      this.audioDecoder.feed(uint8Data, pts)
    }
  }

  setAudioEnabled(enabled: boolean) {
    this.audioEnabled = enabled
    if (this.audioDecoder) {
      if (enabled) {
        this.audioDecoder.setVolume(this.audioVolume)
      } else {
        this.audioDecoder.setVolume(0)
      }
    }
    if (this.aacGainNode) {
      this.aacGainNode.gain.value = enabled ? this.audioVolume : 0
    }
  }

  getAudioEnabled(): boolean {
    return this.audioEnabled
  }

  setVolume(volume: number) {
    this.audioVolume = Math.max(0, Math.min(1, volume))
    if (this.audioDecoder) {
      this.audioDecoder.setVolume(this.audioVolume)
    }
  }

  getVolume(): number {
    return this.audioVolume
  }

  private lastPlayAttempt = 0 // 上次尝试play()的时间戳（节流）
  private lastAudioPtsPush = 0 // 视频 PTS 同步给音频 jitter buffer 的节流时间戳

  /**
   * 渲染循环（性能修复版）：
   * - 视频帧输出由引擎自身完成（wcPlayer 直绘 canvas / videoEl 叠加显示），
   *   不再每帧 drawImage(videoEl)+getImageData（原实现每帧触发 GPU→CPU 回读，
   *   多路播放时开销显著，且叠加层下 canvas 画面用户根本不可见）
   * - 本循环只负责：等待态脉冲背景 + OSD 状态条 + autoplay 恢复 + 音频 PTS 同步
   * - [花屏ROOT修复#1] **WebCodecs 引擎下：NEVER 重置 canvas.width/height**。
   *   wcPlayer 内部 renderLoop 已按 frame.displayWidth/Height 设置 canvas 像素尺寸并 drawImage，
   *   外层任何 `canvas.width = clientW` 都会 GPU 清空整幅画好的帧 → 花屏/黑屏。
   *   webcodecs 的 OSD 叠加在 wcPlayer.onFrame 回调中完成（在 wc drawImage 之后）。
   */
  private render() {
    if (!this.active) return
    const now = performance.now()

    // MSE 路径：autoplay 策略拦截时自动恢复播放（节流 1s）
    if (this.videoEl && this.videoEl.paused && !this.videoEl.error) {
      if (now - this.lastPlayAttempt > 1000) {
        this.lastPlayAttempt = now
        this.videoEl.play().catch(() => {})
      }
    }

    // 视频侧时钟同步给音频 jitter buffer（供 playbackRate 调速，节流 250ms）
    if (this.audioDecoder && now - this.lastAudioPtsPush > 250) {
      this.lastAudioPtsPush = now
      this.audioDecoder.updateVideoPts(now * 90)
    }

    const isWc = this.engine === 'webcodecs'
    let w: number
    let h: number

    if (isWc) {
      // [ROOT修复] WebCodecs: wcPlayer 掌控 canvas.width/height，外层只读使用
      w = this.canvas.width || this.cachedWidth || 640
      h = this.canvas.height || this.cachedHeight || 360
    } else {
      // MSE / 等待态：canvas 作为占位脉冲背景，尺寸按 CSS client 维护
      const clientW = this.canvas.clientWidth || 640
      const clientH = this.canvas.clientHeight || 360
      if (clientW !== this.cachedWidth || clientH !== this.cachedHeight) {
        this.cachedWidth = clientW
        this.cachedHeight = clientH
        this.canvas.width = clientW
        this.canvas.height = clientH
      }
      w = this.cachedWidth
      h = this.cachedHeight
    }

    // 等待态：尚无任何解码输出时才画脉冲背景
    if (this.frameCount === 0) {
      if (!isWc) {
        // MSE：脉冲背景常驻
        const pulse = 0.15 + 0.05 * Math.sin(now / 500)
        this.ctx.save()
        this.ctx.fillStyle = `rgba(15, 25, 35, ${pulse + 0.75})`
        this.ctx.fillRect(0, 0, w, h)
        this.ctx.restore()
      }
      // [xiaoyu 对齐] WC 引擎：NEVER 在外层 rAF 做任何全屏 fillRect / canvas.width 重置！
      //   wcPlayer 的 paintLatest() 完全独立管理 canvas（按解码输出按需调度）。
      //   任何来自外层的全屏 fillRect 都会在"画好帧 → 外层 rAF 清空 → 下一帧 paintLatest 再画"
      //   的交替竞态下形成严重花屏/闪烁/绿屏残留（GPU 上画布内容反复被 wipe）。
    }

    // [xiaoyu 对齐] OSD：WebCodecs 引擎的 OSD 叠加统一放在 wcPlayer.onFrame 回调（紧随 paintLatest 之后），
    //   此处外层 rAF 对 WC 引擎仅做"1s 兜底刷新"（保证 OSD 在 IDR 间隔期间仍能更新统计数字），
    //   且兜底刷新时绝不做任何尺寸相关操作。
    const osdInterval = isWc ? 1000 : 500
    const wcHasFreshFrame = isWc && (now - this._wcLastPainted < 80)
    if (!wcHasFreshFrame && now - this.lastOsdDraw >= osdInterval) {
      this.lastOsdDraw = now
      this.drawOsd(w, h)
    }

    this.animId = requestAnimationFrame(() => this.render())
  }

  /** OSD 状态条：帧类型色条 + 左上角嗅探/流 ID 标签 + 底部 3 行统计（对齐 xiaoyu.html 风格） */
  private drawOsd(w: number, h: number) {
    const typeColor: Record<string, string> = { I: '#67c23a', P: '#409eff', B: '#e6a23c' }
    const ft = this.lastMeta?.frameType || '?'
    this.ctx.fillStyle = typeColor[ft] || '#909399'
    this.ctx.fillRect(0, 0, w, 4)

    this.ctx.font = '12px monospace'
    this.ctx.textAlign = 'left'

    // 左上角：sniff codec + stream id 摘要
    const wc = this.wcPlayer
    const s = wc?.stats
    const sniff = s?.sniffSummary
      ? `${s.sniffSummary}${s?.codecLocked ? '' : '…'}`
      : this.videoCodec
    const sniffWarn = s?.waitingKey || (s?.errorCount ?? 0) > 0
    this.ctx.fillStyle = sniffWarn ? 'rgba(220,80,60,0.75)' : 'rgba(15,25,35,0.75)'
    this.ctx.fillRect(4, 6, 250, 18)
    this.ctx.fillStyle = '#fff'
    const lockTag = s?.codecLocked ? '✓' : '…'
    this.ctx.fillText(`${sniff}${s?.configured ? '' : ' cfg?'} LK:${lockTag}`, 10, 19)

    // 底部 3 行，覆盖 48px 高度
    this.ctx.fillStyle = 'rgba(0,0,0,0.55)'
    this.ctx.fillRect(0, h - 50, Math.min(w, 760), 50)
    this.ctx.fillStyle = '#fff'

    const codecTag = this.videoCodec === 'H265' ? 'H265' : this.videoCodec === 'AV1' ? 'AV1' : 'H264'
    const engine = this.engine === 'webcodecs' ? 'WC' : 'MSE'

    // 第 1 行：帧计数/FPS + 解码引擎 + codec + decodeQueue/渲染队列
    const q = (s?.decodeQueue ?? 0)
    const rq = (s?.renderQueue ?? 0)
    const line1 = `F:${this.frameCount} FPS:${this.fps} ${engine}-${codecTag} decQ:${q} rndQ:${rq} src:${ft}`
    this.ctx.fillText(line1, 6, h - 34)

    // 第 2 行：NAL type/size + IDR 计数 + 码率 + 丢帧
    const br = s?.bitrateKbps ?? 0
    const nType = s?.lastNalType ?? 0
    const nSize = s?.lastNalSize ?? 0
    const idrs = s?.idrCount ?? 0
    const drop = s?.droppedFrames ?? 0
    // H264 显示 H264-T{nalType}，H265 显示 H265-{nalType}
    const nalLabel = this.videoCodec === 'H265' ? `H265-${nType}` : this.videoCodec === 'AV1' ? `AV1` : `H264-T${nType}`
    const line2 = `${nalLabel} ${nSize}B IDR:${idrs} bitrate:${br}kbps drop:${drop}`
    this.ctx.fillStyle = drop > 0 ? '#f6c177' : '#fff'
    this.ctx.fillText(line2, 6, h - 20)

    // 第 3 行：接收/解码/绘制帧 + errorCount + 描述 codec 字符串（右侧对齐）
    const recv = s?.receivedFrames ?? 0
    const dec = s?.decodedFrames ?? 0
    const pnt = s?.paintedFrames ?? 0
    const err = s?.errorCount ?? 0
    const des = (s?.codec || '').slice(0, 18)
    const line3 = `recv:${recv} dec:${dec} paint:${pnt} err:${err} desc:${des}`
    this.ctx.fillStyle = err > 0 ? '#eb6f92' : '#7fdbca'
    this.ctx.fillText(line3, 6, h - 6)
  }
}
