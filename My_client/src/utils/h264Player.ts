import { H264MsePlayer } from './h264Decoder'
import { AacDecoder } from './aacDecoder'
import { G711Decoder, G711Type } from './g711Decoder'
import { WebCodecsPlayer } from './webCodecsPlayer'
import { vlog, vwarn } from './videoDebug'

export interface FrameMeta {
  streamId: string
  frameType: string
  timestamp: number
  sequence: number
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
}

/**
 * Phase 4 修复：解码器池 — 按 stream_id 隔离解码器实例
 *
 * 每个视频流（stream_id）对应一个独立的 H264CanvasPlayer 实例。
 * getOrCreate() 保证同一 stream_id 始终返回同一播放器，
 * 不同 stream_id 的帧绝不会交错污染彼此的解码器状态。
 */
export class H264DecoderPool {
  private pool = new Map<string, H264CanvasPlayer>()

  getOrCreate(streamId: string, canvas: HTMLCanvasElement): H264CanvasPlayer {
    let player = this.pool.get(streamId)
    if (!player) {
      player = new H264CanvasPlayer(canvas, streamId)
      this.pool.set(streamId, player)
    }
    return player
  }

  get(streamId: string): H264CanvasPlayer | undefined {
    return this.pool.get(streamId)
  }

  stop(streamId: string) {
    const player = this.pool.get(streamId)
    if (player) {
      player.stop()
      this.pool.delete(streamId)
    }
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
  /** 是否已因 WebCodecs 失败回退过（防止循环回退） */
  private fellBackToMse = false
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

  constructor(canvas: HTMLCanvasElement, streamId?: string) {
    this.canvas = canvas
    this.streamId = streamId || ''
    this.ctx = canvas.getContext('2d')!
    this.cachedWidth = canvas.width || 640
    this.cachedHeight = canvas.height || 360
  }

  /**
   * Phase 4 修复：带 stream_id 校验的帧投喂
   * 拒绝处理不匹配 stream_id 的帧，防止跨流交错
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

  /** 设置视频编码类型（需在 start() 之前调用，决定 NALU/OBU 解析与解码器配置） */
  setVideoCodec(codec: VideoCodec) {
    this.videoCodec = codec
  }

  start() {
    this.active = true

    // 引擎选择：WebCodecs 低延迟主路径（硬件解码、帧级控制，典型延迟 <300ms）；
    // 不支持或已回退过 → MSE 兼容路径（fMP4 → SourceBuffer → <video>）
    if (!this.fellBackToMse && WebCodecsPlayer.isSupported()) {
      this.startWebCodecs()
    } else {
      this.startMse()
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
    this.wcPlayer.onFrame = (type: string) => this.trackFrame(type)
    this.wcPlayer.onFatal = (reason: string) => {
      console.warn(`[VIDEO] WebCodecs 解码持续失败(${reason})，回退 MSE 路径`)
      this.fallbackToMse()
    }
    this.wcPlayer.start()
    vlog(
      `Engine: WebCodecs (low-latency primary), codec=${this.videoCodec}, stream=`,
      this.streamId,
    )
  }

  /** 运行时回退：fellBackToMse 防止循环回退 */
  private fallbackToMse() {
    if (this.fellBackToMse || !this.active) return
    this.fellBackToMse = true
    if (this.wcPlayer) {
      this.wcPlayer.stop()
      this.wcPlayer = null
    }
    this.startMse()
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

    // 仅在容器尺寸真正变化时更新 canvas 尺寸（避免频繁清空画布）
    const clientW = this.canvas.clientWidth || 640
    const clientH = this.canvas.clientHeight || 360
    if (clientW !== this.cachedWidth || clientH !== this.cachedHeight) {
      this.cachedWidth = clientW
      this.cachedHeight = clientH
      this.canvas.width = clientW
      this.canvas.height = clientH
    }
    const w = this.cachedWidth
    const h = this.cachedHeight

    // 等待态：尚无任何解码输出时才画脉冲背景（wc 引擎首帧会直接覆盖）
    if (this.frameCount === 0) {
      const pulse = 0.15 + 0.05 * Math.sin(now / 500)
      this.ctx.fillStyle = `rgba(15, 25, 35, ${pulse + 0.75})`
      this.ctx.fillRect(0, 0, w, h)
    }

    // OSD 限频：wc 引擎每帧覆盖 canvas 必须每帧重绘；mse 引擎画面在 video 叠加层，2Hz 即可
    const osdInterval = this.engine === 'webcodecs' ? 0 : 500
    if (now - this.lastOsdDraw >= osdInterval) {
      this.lastOsdDraw = now
      this.drawOsd(w, h)
    }

    this.animId = requestAnimationFrame(() => this.render())
  }

  /** OSD 状态条：帧类型色条 + 底部统计行（fillText 成本远低于原 getImageData） */
  private drawOsd(w: number, h: number) {
    const typeColor: Record<string, string> = { I: '#67c23a', P: '#409eff', B: '#e6a23c' }
    const ft = this.lastMeta?.frameType || '?'
    this.ctx.fillStyle = typeColor[ft] || '#909399'
    this.ctx.fillRect(0, 0, w, 4)

    this.ctx.fillStyle = 'rgba(0,0,0,0.5)'
    this.ctx.fillRect(0, h - 24, 340, 24)
    this.ctx.fillStyle = '#fff'
    this.ctx.font = '12px monospace'
    this.ctx.textAlign = 'left'

    let detail: string
    const codecTag = this.videoCodec === 'H265' ? ' H265' : this.videoCodec === 'AV1' ? ' AV1' : ''
    if (this.engine === 'webcodecs') {
      const s = this.wcPlayer?.stats
      detail = `WC${codecTag} q:${s?.decodeQueue ?? 0} ${s?.codec || '-'}`
    } else {
      const vw = this.videoEl?.videoWidth || 0
      const vh = this.videoEl?.videoHeight || 0
      detail = `MSE${codecTag} vW:${vw}x${vh}`
    }
    this.ctx.fillText(`F:${this.frameCount} FPS:${this.fps} ${detail} src:${ft}`, 6, h - 8)
  }
}
