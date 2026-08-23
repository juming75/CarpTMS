/**
 * h264Player.ts —— 完全重写为薄包装层
 *
 * 历史背景：
 *   原 H264CanvasPlayer 内部分 wcPlayer(WebCodecs) + msePlayer(H264MsePlayer) 两套引擎，
 *   加上 OSD、watchdog、render loop、audio 等 800+ 行复杂逻辑，46 天来反复"优化"，
 *   引入了 trun flags=0x000305 / styp brand=msds / 各种自创校验。
 *
 * 重写后（与 xiaoyu 1:1 对齐）：
 *   - 视频解码 100% 委托给 XiaoyuPlayer（含 NAL 嗅探、WebCodecs、Canvas 直绘、MSE 降级）
 *   - 保留 carptms 的 G711/AAC 音频（carptms 自有逻辑，不在 xiaoyu 范围内）
 *   - 保留 OSD（状态条）渲染（与 carptms 视觉一致）
 *   - 保留 watchdog（framesOut 长时间 0 时触发 onMseFatal，通知上层切 HTTP-FLV）
 *   - 保留 FPS 统计 + render loop（与 carptms 接口兼容）
 *
 * 任何视频解码相关修改 → 改 xiaoyuPlayer.ts（保持与 xiaoyu 标杆 1:1）。
 * 任何音频/OSD/watchdog 修改 → 改本文件。
 */

import { AacDecoder } from './aacDecoder'
import { G711Decoder, G711Type } from './g711Decoder'
import { XiaoyuPlayer } from './xiaoyuPlayer'
import { vlog, vwarn } from './videoDebug'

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
  onFrameData(data: ArrayBuffer, expectStreamId?: string, pts?: number): void
  start(): void
  stop(): void
  onFrameMeta(meta: FrameMeta): void
  onAudioMeta(meta: AudioMeta): void
  onAudioData(data: ArrayBuffer, pts?: number): void
  setAudioEnabled(enabled: boolean): void
  getAudioEnabled(): boolean
  setVolume(volume: number): void
  getVolume(): number
  /** 设置视频编码类型（仅记录，由 xiaoyuPlayer 内部 NAL 嗅探决定实际路径） */
  setVideoCodec(codec: VideoCodec): void
  /** [P2修复] 获取播放器实际绘制的 FPS（区别于 ingest FPS） */
  getPaintedFps(): number
  /** [P2修复] 获取已绘制帧数（用于 watchdog 判断是否真正解码出画面） */
  getPaintedFrameCount(): number
  /** [次问A 上挂] MSE 致命错误回调：Firefox code=4 / Chrome code=3 / append 级联 5 次异常 */
  onMseFatal?: (reason: string, code?: number) => void
  /** [HTTP autoplay 修复] 用户交互触发播放（绕过浏览器 autoplay 策略） */
  play?(): boolean
  /** 判断 MSE 视频是否处于暂停状态（用于显示点击播放提示） */
  isMsePaused?(): boolean
  /** [play() 失败通知] play() 失败（如 AbortError）时触发，外层立即显示"点击播放"按钮 */
  onPlayFailed?: (err: string) => void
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

  stop(streamId: string) {
    for (const [k, p] of this.pool.entries()) {
      if (k.endsWith(`::${streamId}`)) {
        p.stop()
        this.pool.delete(k)
      }
    }
  }

  stopAll() {
    for (const p of this.pool.values()) p.stop()
    this.pool.clear()
  }

  size(): number {
    return this.pool.size
  }
}

/**
 * H264CanvasPlayer —— 薄包装层
 *
 * 视频解码：100% 委托给 XiaoyuPlayer（与 xiaoyu/index.html 1:1）
 * 音频：G711（ALAW/MULAW）+ AAC（carptms 自有）
 * OSD：状态条 + 统计
 * Watchdog：framesOut 长时间 0 时触发 onMseFatal
 */
export class H264CanvasPlayer {
  // ★ [P2-1 xiaoyu 对齐] OSD 调试信息全局开关
  //   - 生产默认关闭（避免画面遮挡 + 减少 fillText/fillRect 开销）
  //   - 开发默认开启
  //   - 运行时按 D 键（大写/小写皆可）切换，状态输出到 console，所有播放器实例共享
  static osdEnabled: boolean = !!(import.meta as any).env?.DEV
  private static _osdKeyRegistered = false

  /** 全局注册 OSD 键盘开关（idempotent，constructor 调用） */
  private static _ensureOsdHotkey(): void {
    if (H264CanvasPlayer._osdKeyRegistered) return
    H264CanvasPlayer._osdKeyRegistered = true
    if (typeof window === 'undefined') return
    window.addEventListener('keydown', (e: KeyboardEvent) => {
      // 忽略输入框/可编辑节点内的按键，避免和正常输入冲突
      const tgt = e.target as HTMLElement | null
      if (tgt) {
        const tag = tgt.tagName
        if (tag === 'INPUT' || tag === 'TEXTAREA' || tgt.isContentEditable) return
      }
      if (e.key === 'd' || e.key === 'D') {
        H264CanvasPlayer.osdEnabled = !H264CanvasPlayer.osdEnabled
        console.log(
          '%c[OSD] ' + (H264CanvasPlayer.osdEnabled ? 'SHOW (press D to hide)' : 'HIDE (press D to show)'),
          'background:#2d3748;color:#fff;padding:2px 6px;border-radius:3px',
        )
      }
    })
  }

  private canvas: HTMLCanvasElement
  private ctx: CanvasRenderingContext2D
  private streamId: string
  private active = false

  // === 视频解码：完全委托给 XiaoyuPlayer ===
  private xyPlayer: XiaoyuPlayer | null = null
  private videoCodec: VideoCodec = 'H264'
  private lastMeta: FrameMeta | null = null

  // === FPS 统计 ===
  private paintedFrameCount = 0
  private paintedFps = 0
  private lastFpsCount = 0
  private lastFpsTime = 0
  /** [花屏ROOT修复] XiaoyuPlayer 画好帧时记录时间戳，用于 OSD 时机控制 */
  private _lastPaintedTs = 0

  // === 渲染循环 ===
  private animId: number | null = null

  // === 音频（G711 / AAC）===
  private audioDecoder: G711Decoder | null = null
  private aacDecoder: AacDecoder | null = null
  private aacAudioContext: AudioContext | null = null
  private aacGainNode: GainNode | null = null
  private audioEnabled = false
  private audioVolume = 1.0

  // === OSD 限频 ===
  private lastOsdDraw = 0

  // === Watchdog：framesOut 长时间 0 时触发 onMseFatal ===
  private _firstFrameTimer: ReturnType<typeof setTimeout> | null = null
  private _firstFrameDiagTimer: ReturnType<typeof setTimeout> | null = null
  private readonly FIRST_FRAME_TIMEOUT_MS = 8000
  private readonly FIRST_FRAME_DIAG_MS = 3000
  private _firstFrameCheckInterval: ReturnType<typeof setInterval> | null = null
  private _fatalRaised = false

  // === Render 辅助 ===
  private lastPlayAttempt = 0
  private lastAudioPtsPush = 0

  /** [次问A] MSE 级致命错误回调（来自 XiaoyuPlayer） */
  onMseFatal?: (reason: string, code?: number) => void
  /** [play() 失败通知] XiaoyuPlayer.play() 失败（如 AbortError）时触发，转发给外层 */
  onPlayFailed?: (err: string) => void

  constructor(canvas: HTMLCanvasElement, streamId?: string) {
    H264CanvasPlayer._ensureOsdHotkey()
    this.canvas = canvas
    this.streamId = streamId || ''
    this.ctx = canvas.getContext('2d')!
  }

  /**
   * 帧投喂入口：拒绝处理不匹配 stream_id 的帧防止跨流交错
   * pts: 90kHz 时钟基准的 PTS（来自后端 RTP 透传），用于 MSE tfdt/sampleDuration 真实驱动
   */
  onFrameData(data: ArrayBuffer, expectStreamId?: string, pts?: number) {
    if (expectStreamId && this.streamId && expectStreamId !== this.streamId) {
      console.warn(
        `[DecoderPool] Stream mismatch: expected ${this.streamId}, got ${expectStreamId}, rejecting frame`,
      )
      return
    }
    if (this.xyPlayer) {
      this.xyPlayer.onFrameData(data, expectStreamId, pts)
    }
  }

  /** 设置视频编码类型（仅记录，由 xiaoyuPlayer 内部 NAL 嗅探决定实际路径） */
  setVideoCodec(codec: VideoCodec) {
    if (this.videoCodec === codec) return
    this.videoCodec = codec
    vlog(`[VIDEO] Codec hint set to ${codec} (xiaoyuPlayer will sniff NAL anyway)`)
  }

  /** [P2修复] 返回实际绘制 FPS */
  getPaintedFps(): number {
    return this.paintedFps
  }

  /** [P2修复] 返回已绘制帧数 */
  getPaintedFrameCount(): number {
    return this.paintedFrameCount
  }

  start() {
    if (this.active) return
    this.active = true
    this._fatalRaised = false
    this.lastFpsTime = performance.now()
    this.lastFpsCount = 0
    this.paintedFrameCount = 0
    this.paintedFps = 0

    // 实例化 XiaoyuPlayer（核心视频解码）
    this.xyPlayer = new XiaoyuPlayer(
      this.canvas,
      this.streamId,
      (msg, level) => {
        if (level === 'error') console.error(msg)
        else if (level === 'warn') console.warn(msg)
        else vlog(msg)
      },
    )
    this.xyPlayer.onMseFatal = (reason, code) => {
      if (!this.active || this._fatalRaised) return
      this._fatalRaised = true
      vwarn('[VIDEO] XiaoyuPlayer MSE fatal → 切 HTTP-FLV fallback:', reason, 'code=', code)
      if (this.onMseFatal) {
        try { this.onMseFatal(reason, code) } catch {}
      }
    }
    // ★ [play() 失败通知] 转发到外层（不等轮询，立即显示"点击播放"按钮）
    this.xyPlayer.onPlayFailed = (err) => {
      vwarn(`[VIDEO] XiaoyuPlayer play() failed: ${err} → 外层应显示点击播放按钮`)
      if (this.onPlayFailed) {
        try { this.onPlayFailed(err) } catch {}
      }
    }
    this.xyPlayer.start()

    // 音频
    this.audioDecoder = new G711Decoder(G711Type.ALAW, 8000, 1)
    if (this.audioEnabled) {
      this.audioDecoder.setVolume(this.audioVolume)
    }

    // 早期诊断：3s 后还没收到首帧
    this._firstFrameDiagTimer = setTimeout(() => {
      if (!this.active) return
      const xy = this.xyPlayer as any
      if (xy && xy.framesOut === 0) {
        vwarn(`[VIDEO] 3s 内未收到首帧 (sps=${!!xy.sps} pps=${!!xy.pps})`)
      }
    }, this.FIRST_FRAME_DIAG_MS)

    // watchdog：8s 内 framesOut=0 → 触发 onMseFatal
    // ★★★ [4 屏全卡死根因修复] 仅在 WebCodecs 路径下启用 watchdog ★★★
    //   原 bug：HTTP 下 WebCodecs 不可用 → xiaoyuPlayer 走 MSE fMP4 降级。
    //   MSE 路径首帧延迟（init segment 构建 + 首帧 appendBuffer + autoplay 解锁）
    //   在 4 屏并发下可能 > 8s。旧 watchdog 不区分路径 → 误判无首帧 →
    //   触发 onMseFatal → webSocketStream 切 HTTP-FLV → 4 屏同时跑 flv.js +
    //   4 屏残留 xiaoyu MSE = 浏览器资源耗尽 → 全卡死。
    //   修复：MSE 路径下禁 watchdog（已有 xiaoyu mseFatalRaised + webSocketStream
    //   6s 黑屏 fallback 双重兜底），仅在 WebCodecs 路径下保留。
    this._firstFrameTimer = setTimeout(() => {
      if (!this.active) return
      const xy = this.xyPlayer as any
      if (!xy || xy.framesOut > 0 || this._fatalRaised) return
      // ★ MSE 模式：watchdog 不触发 fatal（避免 4 屏误切 FLV 卡死）
      if (xy.useMse) {
        vwarn(
          `[VIDEO] 8s MSE watchdog: 仍无首帧 (sps=${!!xy.sps} pps=${!!xy.pps} needKey=${xy.needKey} mseStarted=${xy.mseStarted}) — MSE 路径下不触发 fallback，等待 6s 黑屏检测兜底`,
        )
        return
      }
      this._fatalRaised = true
      vwarn('[VIDEO] 8s WebCodecs watchdog: 仍无首帧, 触发上层 fallback')
      if (this.onMseFatal) {
        try { this.onMseFatal('8s watchdog: no first frame', -1) } catch {}
      }
    }, this.FIRST_FRAME_TIMEOUT_MS)

    // 1s 周期：检查 xiaoyuPlayer 的 framesOut，更新 FPS
    this._firstFrameCheckInterval = setInterval(() => this.tickFps(), 1000)

    // 渲染循环
    this.animId = requestAnimationFrame(() => this.render())
  }

  /** 更新 FPS 统计 + 检测 framesOut 变化 */
  private tickFps() {
    if (!this.xyPlayer) return
    const now = performance.now()
    const xy = this.xyPlayer as any
    const newFramesOut = xy.framesOut ?? 0
    const delta = newFramesOut - this.lastFpsCount
    if (delta > 0) {
      this.paintedFrameCount = newFramesOut
      this._lastPaintedTs = now
      const elapsed = (now - this.lastFpsTime) / 1000
      if (elapsed > 0) {
        const instFps = delta / elapsed
        this.paintedFps = Math.round(this.paintedFps * 0.7 + instFps * 0.3)
      }
    }
    this.lastFpsCount = newFramesOut
    // 每秒重置时间窗口
    if (now - this.lastFpsTime > 5000) {
      this.lastFpsTime = now
      this.lastFpsCount = newFramesOut
    }
  }

  stop() {
    this.active = false
    if (this.animId) cancelAnimationFrame(this.animId)
    this.animId = null

    if (this._firstFrameTimer) {
      clearTimeout(this._firstFrameTimer)
      this._firstFrameTimer = null
    }
    if (this._firstFrameDiagTimer) {
      clearTimeout(this._firstFrameDiagTimer)
      this._firstFrameDiagTimer = null
    }
    if (this._firstFrameCheckInterval) {
      clearInterval(this._firstFrameCheckInterval)
      this._firstFrameCheckInterval = null
    }
    if (this.xyPlayer) {
      this.xyPlayer.stop()
      this.xyPlayer = null
    }
    if (this.audioDecoder) {
      this.audioDecoder.stop()
      this.audioDecoder = null
    }
    this.aacDecoder = null
    if (this.aacAudioContext) {
      try { this.aacAudioContext.close() } catch {}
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
      const type = codecLower.includes('a') ? G711Type.ALAW : G711Type.MULAW
      this.audioDecoder = new G711Decoder(type, meta.sampleRate || 8000, 1)
      this.audioDecoder.setVolume(this.audioVolume)
      this.aacDecoder = null
    } else if (codecLower.includes('aac')) {
      this.initAacDecoder()
    }
  }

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
    if (this.aacDecoder) {
      const buf = data.slice(0)
      this.aacDecoder.decode(buf).then((audioBuffer) => {
        if (audioBuffer && this.aacDecoder) {
          this.aacDecoder.play(audioBuffer, pts ?? 0)
        }
      })
      return
    }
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

  /**
   * 渲染循环：仅负责 OSD + audio PTS 同步。
   * 视频帧由 xiaoyuPlayer 内部的 paintLatest() 绘制到 canvas。
   * [花屏ROOT修复] 外层 render() 绝不能重置 canvas.width/height，
   *   否则会清空 xiaoyuPlayer 已画好的帧。
   */
  private render() {
    if (!this.active) return
    const now = performance.now()

    // audio PTS 同步（节流 250ms）
    if (this.audioDecoder && now - this.lastAudioPtsPush > 250) {
      this.lastAudioPtsPush = now
      this.audioDecoder.updateVideoPts(now * 90)
    }

    // ★ [黑屏修复] MSE 模式下跳过 canvas 绘制（画面由 <video> 元素渲染）
    //   避免 canvas 重绘干扰 MSE video 显示
    if (this.xyPlayer && this.xyPlayer.isMseMode()) {
      // MSE 模式：canvas 已被隐藏，不需要绘制
      // 但需要持续刷新 FPS 统计
      this.animId = requestAnimationFrame(() => this.render())
      return
    }

    // 等待态：xaiouPlayer 还未画过帧 → 画占位脉冲背景
    if (this.paintedFrameCount === 0) {
      const w = this.canvas.clientWidth || 640
      const h = this.canvas.clientHeight || 360
      const pulse = 0.15 + 0.05 * Math.sin(now / 500)
      this.ctx.save()
      this.ctx.fillStyle = `rgba(15, 25, 35, ${pulse + 0.75})`
      this.ctx.fillRect(0, 0, w, h)
      this.ctx.restore()
    } else {
      // 已绘制过帧：基于当前 canvas 尺寸（xaiouPlayer 已设置）做 OSD
      // [ROOT修复] 不重置 canvas.width/height，只读使用
      const cw = this.canvas.width || 640
      const ch = this.canvas.height || 360
      // OSD 限频 500ms
      if (now - this.lastOsdDraw >= 500) {
        this.lastOsdDraw = now
        this.drawOsd(cw, ch)
      }
    }

    this.animId = requestAnimationFrame(() => this.render())
  }

  /** OSD 状态条：与 carptms 视觉风格一致 */
  private drawOsd(w: number, h: number) {
    if (!H264CanvasPlayer.osdEnabled) return
    const typeColor: Record<string, string> = { I: '#67c23a', P: '#409eff', B: '#e6a23c' }
    const ft = this.lastMeta?.frameType || '?'
    this.ctx.save()
    this.ctx.fillStyle = typeColor[ft] || '#909399'
    this.ctx.fillRect(0, 0, w, 4)
    this.ctx.restore()

    this.ctx.font = '12px monospace'
    this.ctx.textAlign = 'left'

    // 左上角：codec + 流 ID
    const xy = this.xyPlayer as any
    const sniff = xy?.streamCodec ?? 'auto'
    const cfg = xy?.configured ? 'cfg✓' : 'cfg?'
    this.ctx.fillStyle = 'rgba(15,25,35,0.75)'
    this.ctx.fillRect(4, 6, 250, 18)
    this.ctx.fillStyle = '#fff'
    this.ctx.fillText(`${sniff} ${cfg} stream:${this.streamId.slice(-12)}`, 10, 19)

    // 底部 3 行
    this.ctx.fillStyle = 'rgba(0,0,0,0.55)'
    this.ctx.fillRect(0, h - 50, Math.min(w, 760), 50)
    this.ctx.fillStyle = '#fff'

    const codecTag = this.videoCodec === 'H265' ? 'H265' : this.videoCodec === 'AV1' ? 'AV1' : 'H264'
    const framesIn = xy?.framesIn ?? 0
    const framesOut = xy?.framesOut ?? 0
    const dropped = xy?.droppedFrames ?? 0
    const binaryCount = xy?.binaryCount ?? 0
    const useMse = xy?.useMse ?? false
    const line1 = `F:${this.paintedFrameCount} FPS:${this.paintedFps} xiaoyu-${codecTag} useMse:${useMse} src:${ft}`
    this.ctx.fillText(line1, 6, h - 34)

    const line2 = `bin:${binaryCount} in:${framesIn} out:${framesOut} drop:${dropped} lastPainted:${this._lastPaintedTs > 0 ? '✓' : '⏳'}`
    this.ctx.fillStyle = dropped > 0 ? '#f6c177' : '#fff'
    this.ctx.fillText(line2, 6, h - 20)

    const sps = !!xy?.sps
    const pps = !!xy?.pps
    const vps = !!xy?.vps
    this.ctx.fillStyle = '#7fdbca'
    this.ctx.fillText(`sps:${sps ? '✓' : '✗'} pps:${pps ? '✓' : '✗'} vps:${vps ? '✓' : '✗'}`, 6, h - 6)

    this.ctx.restore()
  }

  /** [HTTP autoplay 修复] 委托 xiaoyuPlayer.play() */
  play(): boolean {
    return this.xyPlayer?.play() ?? false
  }

  /** 判断 MSE 视频是否处于暂停状态 */
  isMsePaused(): boolean {
    return this.xyPlayer?.isMsePaused() ?? false
  }
}
