import logger from './logger'

const ALAW_TABLE = new Int16Array(256)
const MULAW_TABLE = new Int16Array(256)

function initAlawTable() {
  for (let i = 0; i < 256; i++) {
    const sign = (i & 0x80) !== 0 ? -1 : 1
    const exponent = (i >> 4) & 0x07
    const mantissa = i & 0x0f

    if (exponent === 0) {
      ALAW_TABLE[i] = sign * mantissa
    } else {
      ALAW_TABLE[i] = sign * ((1 << exponent) + mantissa + (1 << (exponent - 1)))
    }
  }
}

function initMulawTable() {
  for (let i = 0; i < 256; i++) {
    const sign = (i & 0x80) !== 0 ? -1 : 1
    const exponent = (i >> 4) & 0x07
    const mantissa = i & 0x0f

    const step = 1 << exponent
    const segment = (1 << (exponent + 1)) - 1
    MULAW_TABLE[i] = sign * (segment + step * (mantissa + 1))
  }
}

initAlawTable()
initMulawTable()

export enum G711Type {
  ALAW = 'alaw',
  MULAW = 'mulaw',
}

interface JitterBufferEntry {
  /** PTS in 90kHz clock domain (same as video PTS) */
  pts: number
  /** Decoded PCM samples (Int16 mono) */
  pcm: Int16Array
  /** Wall-clock arrival time (ms, performance.now()) for jitter measurement */
  arrivalMs: number
}

/** 日志级别 */
export type JitterLogLevel = 'debug' | 'info' | 'warn' | 'error' | 'none'

/** Jitter Buffer 配置 */
export interface JitterBufferConfig {
  /** 最大缓冲帧数 */
  maxBufferSize: number
  /** 起播前最小缓冲时长（ms） */
  preRollMs: number
  /** 软调整阈值（ms） */
  syncAdjustThresholdMs: number
  /** 硬调整阈值（ms） */
  syncHardThresholdMs: number
  /** 速率调整步长 */
  rateStep: number
  /** 速率下限 */
  rateMin: number
  /** 速率上限 */
  rateMax: number
  /** 日志级别 */
  logLevel: JitterLogLevel
  /** 统计快照间隔（ms） */
  statsIntervalMs: number
  /** 是否启用 PUT/GET 边界日志 */
  traceBoundary: boolean
  /** PUT/GET 日志抽样率（1/N，仅记录每 N 次） */
  traceSampleRate: number
}

export const DEFAULT_JITTER_CONFIG: JitterBufferConfig = {
  maxBufferSize: 50,
  preRollMs: 240,
  syncAdjustThresholdMs: 120,
  syncHardThresholdMs: 400,
  rateStep: 0.03,
  rateMin: 0.9,
  rateMax: 1.1,
  logLevel: 'debug',
  statsIntervalMs: 2000,
  traceBoundary: true,
  traceSampleRate: 30,
}

/**
 * G711 解码器 + Jitter Buffer
 *
 * 设计目标：
 * 1. 缓存音频帧，按 PTS 排序输出，消除网络抖动
 * 2. 动态调整播放速率对齐视频：
 *    - 音频落后视频 → playbackRate > 1.0（加速追赶）
 *    - 音频超前视频 → playbackRate < 1.0（减速等待）
 *    - 偏差过大 → 丢弃旧帧或插入静音
 * 3. 首次播放需积累 preRollMs 缓冲，避免起播即卡顿
 */
export class G711Decoder {
  private sampleRate: number
  private channels: number
  private type: G711Type
  private audioContext: AudioContext | null = null
  private gainNode: GainNode | null = null

  /** Jitter Buffer 配置 */
  private config: JitterBufferConfig

  /** Jitter buffer：按 PTS 升序的待播放帧 */
  private jitterBuffer: JitterBufferEntry[] = []
  /** 当前是否已通过 pre-roll 阶段 */
  private primed = false
  /** 当前播放的 sourceNode */
  private currentSource: AudioBufferSourceNode | null = null
  /** 当前播放片段的起始 PTS（90kHz） */
  private currentSegmentStartPts = 0
  /** 当前播放片段的起始 AudioContext 时间（秒） */
  private currentSegmentStartTime = 0
  /** 当前播放速率（受 A/V 偏差控制） */
  private currentPlaybackRate = 1.0
  /** 上一帧 PTS，用于检测乱序 */
  private lastFeedPts = 0
  /** 已喂入帧数（统计） */
  private feedCount = 0
  /** 丢弃帧数（统计） */
  private droppedCount = 0

  /** 外部传入的视频 PTS（用于 A/V 同步） */
  private videoPts = 0

  // ===== 日志与诊断状态 =====
  /** 上一次 PUT 日志的时间（限频） */
  private lastPutLogTime = 0
  /** 上一次 GET 日志的时间（限频） */
  private lastGetLogTime = 0
  /** 上一次统计快照的时间 */
  private lastStatsTime = 0
  /** PUT 抽样计数器 */
  private putSampleCounter = 0
  /** GET 抽样计数器 */
  private getSampleCounter = 0
  /** 连续 overflow 次数（限频告警） */
  private overflowStreak = 0
  /** 连续 underflow 次数（限频告警） */
  private underflowStreak = 0
  /** 最近 N 帧的到达间隔统计（ms） */
  private recentIntervals: number[] = []
  /** 最大到达间隔（jitter 指标） */
  private maxJitterMs = 0
  /** 总调度次数 */
  private scheduleCount = 0
  /** pre-roll 触发次数 */
  private primedCount = 0
  /** 速率调整次数 */
  private rateAdjustCount = 0
  /** 硬调整次数（跳帧/插静音） */
  private hardAdjustCount = 0

  constructor(
    type: G711Type = G711Type.ALAW,
    sampleRate: number = 8000,
    channels: number = 1,
    config?: Partial<JitterBufferConfig>,
  ) {
    this.type = type
    this.sampleRate = sampleRate
    this.channels = channels
    this.config = { ...DEFAULT_JITTER_CONFIG, ...config }
  }

  /** 动态更新配置 */
  updateConfig(partial: Partial<JitterBufferConfig>): void {
    this.config = { ...this.config, ...partial }
    this._log('info', `[JitterBuffer] Config updated: ${JSON.stringify(partial)}`)
  }

  /** 获取当前配置 */
  getConfig(): Readonly<JitterBufferConfig> {
    return { ...this.config }
  }

  /**
   * 分级日志系统
   * - debug: 详细边界跟踪（PUT/GET/调度），需 traceBoundary=true
   * - info: 状态变更（pre-roll、速率调整）
   * - warn: 异常（丢帧、buffer overflow/underflow、A/V 偏差过大）
   * - error: 严重错误
   * - none: 静默
   */
  private _log(level: JitterLogLevel, msg: string): void {
    const order: JitterLogLevel[] = ['debug', 'info', 'warn', 'error', 'none']
    if (order.indexOf(level) < order.indexOf(this.config.logLevel)) return
    const prefix = `[JitterBuffer][${level.toUpperCase()}]`
    const ts = new Date().toISOString().substr(11, 12)
    switch (level) {
      case 'error':
        console.error(`${prefix} ${ts} ${msg}`)
        break
      case 'warn':
        console.warn(`${prefix} ${ts} ${msg}`)
        break
      case 'info':
        logger.info(`${prefix} ${ts} ${msg}`)
        break
      default:
        logger.debug(`${prefix} ${ts} ${msg}`)
    }
  }

  /** 限频日志工具：每隔 minIntervalMs 最多输出一次（供 put/get 高频路径调用） */
  private _throttledLog(
    level: JitterLogLevel,
    msg: string,
    lastTimeKey: 'lastPutLogTime' | 'lastGetLogTime',
  ): void {
    const now = performance.now()
    const interval = 1000 // 1秒限频
    if (now - this[lastTimeKey] < interval) return
    this[lastTimeKey] = now
    this._log(level, msg)
  }

  decodeAlaw(data: Uint8Array): Int16Array {
    const result = new Int16Array(data.length)
    for (let i = 0; i < data.length; i++) {
      result[i] = ALAW_TABLE[data[i]]
    }
    return result
  }

  decodeMulaw(data: Uint8Array): Int16Array {
    const result = new Int16Array(data.length)
    for (let i = 0; i < data.length; i++) {
      result[i] = MULAW_TABLE[data[i]]
    }
    return result
  }

  decode(data: Uint8Array): Int16Array {
    if (this.type === G711Type.ALAW) {
      return this.decodeAlaw(data)
    } else {
      return this.decodeMulaw(data)
    }
  }

  async initAudioContext(): Promise<void> {
    if (!this.audioContext) {
      this.audioContext = new (
        window.AudioContext ||
        (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
      )()
      this.gainNode = this.audioContext.createGain()
      this.gainNode.connect(this.audioContext.destination)
      this.gainNode.gain.value = 1.0
    }
    if (this.audioContext.state === 'suspended') {
      await this.audioContext.resume()
    }
  }

  /**
   * 喂入 G711 编码数据（带 PTS）。
   *
   * @param data G711 压缩数据
   * @param pts 90kHz 时钟域的 PTS（与视频 PTS 同源）。可选，缺省时退化为立即播放。
   */
  feed(data: Uint8Array, pts?: number): void {
    const decoded = this.decode(data)
    this.feedCount++
    const now = performance.now()

    // 无 PTS 时退化为旧的立即播放模式（兼容老调用方）
    if (pts === undefined) {
      this.playDecodedAudio(decoded)
      return
    }

    // 记录到达间隔（用于 jitter 测量）
    if (this.lastPutLogTime > 0) {
      const interval = now - this.lastPutLogTime
      this.recentIntervals.push(interval)
      if (this.recentIntervals.length > 60) this.recentIntervals.shift()
      if (interval > this.maxJitterMs) this.maxJitterMs = interval
    }

    // 乱序检测：PTS 倒退则丢弃（限频告警，异常时可能每帧触发）
    if (this.lastFeedPts > 0 && pts < this.lastFeedPts - 90) {
      this.droppedCount++
      this._throttledLog(
        'warn',
        `[PUT] Dropping out-of-order: pts=${pts} < last=${this.lastFeedPts} (total dropped=${this.droppedCount})`,
        'lastPutLogTime',
      )
      return
    }
    this.lastFeedPts = pts

    // 插入 jitter buffer（按 PTS 升序）
    const entry: JitterBufferEntry = { pts, pcm: decoded, arrivalMs: now }
    let insertIdx = this.jitterBuffer.length
    for (let i = this.jitterBuffer.length - 1; i >= 0; i--) {
      if (this.jitterBuffer[i].pts <= pts) {
        insertIdx = i + 1
        break
      }
      insertIdx = i
    }
    this.jitterBuffer.splice(insertIdx, 0, entry)

    // PUT 边界抽样日志
    if (this.config.traceBoundary) {
      this.putSampleCounter++
      if (this.putSampleCounter % this.config.traceSampleRate === 0) {
        const bufferedMs = this._bufferedDurationMs()
        this._log(
          'debug',
          `[PUT#${this.feedCount}] pts=${pts} buf=${this.jitterBuffer.length}/${this.config.maxBufferSize} buffered=${bufferedMs.toFixed(0)}ms samples=${decoded.length} insertIdx=${insertIdx}`,
        )
      }
    }

    // 容量限制：丢弃最旧帧
    if (this.jitterBuffer.length > this.config.maxBufferSize) {
      const overflow = this.jitterBuffer.length - this.config.maxBufferSize
      this.jitterBuffer.splice(0, overflow)
      this.droppedCount += overflow
      this.overflowStreak++
      this._throttledLog(
        'warn',
        `[OVERFLOW] Dropped ${overflow} oldest frames (streak=${this.overflowStreak}, total dropped=${this.droppedCount})`,
        'lastPutLogTime',
      )
    } else {
      this.overflowStreak = 0
    }

    // 触发调度
    this.schedulePlayback().catch((e) => {
      this._log('error', `Schedule error: ${e}`)
    })
  }

  /** 旧的立即播放接口（保留供 feed 无 PTS 分支及外部直接调用） */
  async playDecodedAudio(pcmData: Int16Array): Promise<void> {
    await this.initAudioContext()
    if (!this.audioContext) return

    const floatData = new Float32Array(pcmData.length)
    for (let i = 0; i < pcmData.length; i++) {
      floatData[i] = pcmData[i] / 32768.0
    }

    const audioBuffer = this.audioContext.createBuffer(
      this.channels,
      floatData.length,
      this.sampleRate,
    )
    audioBuffer.copyToChannel(floatData, 0)

    const source = this.audioContext.createBufferSource()
    source.buffer = audioBuffer
    source.connect(this.gainNode!)
    source.start(0)
  }

  /**
   * Jitter buffer 调度核心：
   * 1. pre-roll 阶段：积累 >= preRollMs 的样本后再开始播放
   * 2. 播放中：根据 A/V 偏差调整 playbackRate
   * 3. 当前片段播完：从 buffer 取下一片段无缝衔接
   */
  private async schedulePlayback(): Promise<void> {
    this.scheduleCount++
    await this.initAudioContext()
    if (!this.audioContext || !this.gainNode) return

    // pre-roll 检查
    if (!this.primed) {
      const bufferedMs = this._bufferedDurationMs()
      if (bufferedMs < this.config.preRollMs) {
        // underflow 限频告警
        this.underflowStreak++
        if (this.underflowStreak <= 3 || this.underflowStreak % 30 === 0) {
          this._log(
            'debug',
            `[PREROLL] Waiting: ${bufferedMs.toFixed(0)}/${this.config.preRollMs}ms (streak=${this.underflowStreak})`,
          )
        }
        return
      }
      this.primed = true
      this.primedCount++
      this.underflowStreak = 0
      this._log(
        'info',
        `[PREROLL] Primed: ${bufferedMs.toFixed(0)}ms, ${this.jitterBuffer.length} frames`,
      )
    }

    // 当前片段仍在播放：检查是否需要调整速率
    if (this.currentSource && this._isPlaying()) {
      this._adjustPlaybackRate()
      // 周期性统计快照
      const now = performance.now()
      if (now - this.lastStatsTime >= this.config.statsIntervalMs) {
        this._emitStatsSnapshot()
        this.lastStatsTime = now
      }
      return
    }

    // 当前片段播完或无片段：取下一帧
    if (this.jitterBuffer.length === 0) {
      // buffer 为空：限频告警
      this.underflowStreak++
      if (this.underflowStreak <= 3 || this.underflowStreak % 30 === 0) {
        this._log('warn', `[UNDERFLOW] Buffer empty (streak=${this.underflowStreak})`)
      }
      return
    }

    const entry = this.jitterBuffer.shift()!
    this._playEntry(entry)
  }

  /** 播放一个 buffer entry */
  private _playEntry(entry: JitterBufferEntry): void {
    if (!this.audioContext || !this.gainNode) return

    const floatData = new Float32Array(entry.pcm.length)
    for (let i = 0; i < entry.pcm.length; i++) {
      floatData[i] = entry.pcm[i] / 32768.0
    }

    const audioBuffer = this.audioContext.createBuffer(
      this.channels,
      floatData.length,
      this.sampleRate,
    )
    audioBuffer.copyToChannel(floatData, 0)

    const source = this.audioContext.createBufferSource()
    source.buffer = audioBuffer
    source.connect(this.gainNode)

    // 应用当前速率
    source.playbackRate.value = this.currentPlaybackRate

    this.currentSource = source
    this.currentSegmentStartPts = entry.pts
    this.currentSegmentStartTime = this.audioContext.currentTime

    // GET 边界抽样日志
    if (this.config.traceBoundary) {
      this.getSampleCounter++
      if (this.getSampleCounter % this.config.traceSampleRate === 0) {
        const now = performance.now()
        const queueMs = entry.arrivalMs > 0 ? now - entry.arrivalMs : 0
        this._log(
          'debug',
          `[GET#${this.getSampleCounter}] pts=${entry.pts} rate=${this.currentPlaybackRate.toFixed(3)} samples=${entry.pcm.length} queue_delay=${queueMs.toFixed(0)}ms buf_left=${this.jitterBuffer.length}`,
        )
      }
    }

    source.onended = () => {
      if (this.currentSource === source) {
        this.currentSource = null
      }
      // 继续调度下一帧
      this.schedulePlayback().catch((e) => {
        this._log('error', `Schedule onended error: ${e}`)
      })
    }

    source.start(0)
  }

  /** 根据 A/V 偏差调整播放速率 */
  private _adjustPlaybackRate(): void {
    if (!this.audioContext) return

    // 计算当前音频实际播放到的 PTS
    const elapsedSec = this.audioContext.currentTime - this.currentSegmentStartTime
    const elapsedPts = elapsedSec * 90000 * this.currentPlaybackRate
    const currentAudioPts = this.currentSegmentStartPts + elapsedPts

    // A/V 偏差（正数=音频超前视频，负数=音频落后视频）
    const avOffsetMs = (currentAudioPts - this.videoPts) / 90

    if (Math.abs(avOffsetMs) < this.config.syncAdjustThresholdMs) {
      // 偏差在容忍范围内，恢复正常速率
      if (this.currentPlaybackRate !== 1.0) {
        this.currentPlaybackRate = 1.0
        this._applyRateToCurrentSource()
        this.rateAdjustCount++
        this._log('debug', `[RATE] Synced back to 1.0 (A/V=${avOffsetMs.toFixed(0)}ms)`)
      }
      return
    }

    // 硬阈值处理：偏差过大直接跳帧或插静音
    if (Math.abs(avOffsetMs) > this.config.syncHardThresholdMs) {
      if (avOffsetMs > 0) {
        // 音频严重超前：丢弃 buffer 中的旧帧
        const dropCount = Math.min(this.jitterBuffer.length, Math.floor(avOffsetMs / 40))
        if (dropCount > 0) {
          this.jitterBuffer.splice(0, dropCount)
          this.droppedCount += dropCount
          this._log(
            'warn',
            `[HARD-ADJUST] A/V=${avOffsetMs.toFixed(0)}ms, dropped ${dropCount} audio frames (ahead)`,
          )
        }
      } else {
        // 音频严重落后：插入静音帧补充时长
        const silenceMs = Math.min(-avOffsetMs, 200)
        const silenceSamples = Math.floor((silenceMs / 1000) * this.sampleRate)
        const silence = new Int16Array(silenceSamples)
        const silenceEntry: JitterBufferEntry = {
          pts: this.currentSegmentStartPts,
          pcm: silence,
          arrivalMs: performance.now(),
        }
        this.jitterBuffer.unshift(silenceEntry)
        this._log(
          'warn',
          `[HARD-ADJUST] A/V=${avOffsetMs.toFixed(0)}ms, inserted ${silenceMs.toFixed(0)}ms silence (behind)`,
        )
      }
      this.currentPlaybackRate = 1.0
      this._applyRateToCurrentSource()
      this.hardAdjustCount++
      return
    }

    // 软调整：音频超前则减速，落后则加速
    const targetRate =
      avOffsetMs > 0
        ? Math.max(this.config.rateMin, 1.0 - this.config.rateStep)
        : Math.min(this.config.rateMax, 1.0 + this.config.rateStep)

    if (Math.abs(targetRate - this.currentPlaybackRate) > 0.001) {
      this.currentPlaybackRate = targetRate
      this._applyRateToCurrentSource()
      this.rateAdjustCount++
      this._log('info', `[RATE] A/V=${avOffsetMs.toFixed(0)}ms, rate=${targetRate.toFixed(3)}`)
    }
  }

  /** 将新速率应用到当前正在播放的 source */
  private _applyRateToCurrentSource(): void {
    if (this.currentSource && this.audioContext) {
      try {
        this.currentSource.playbackRate.setValueAtTime(
          this.currentPlaybackRate,
          this.audioContext.currentTime,
        )
      } catch {
        this.currentSource.playbackRate.value = this.currentPlaybackRate
      }
    }
  }

  /** 计算 jitter buffer 中已缓冲的音频时长（ms） */
  private _bufferedDurationMs(): number {
    if (this.jitterBuffer.length === 0) return 0
    const totalSamples = this.jitterBuffer.reduce((sum, e) => sum + e.pcm.length, 0)
    return (totalSamples / this.sampleRate) * 1000
  }

  /** 当前是否正在播放 */
  private _isPlaying(): boolean {
    return this.currentSource !== null
  }

  /** 周期性统计快照 */
  private _emitStatsSnapshot(): void {
    if (this.config.logLevel === 'none') return
    const stats = this._getInternalStats()
    const avgInterval =
      stats.intervals.length > 0
        ? stats.intervals.reduce((a, b) => a + b, 0) / stats.intervals.length
        : 0
    const avgAheadMs =
      stats.aheadIntervals.length > 0
        ? stats.aheadIntervals.reduce((a, b) => a + b, 0) / stats.aheadIntervals.length
        : 0
    const behindCount = stats.intervals.filter((i) => i < 20).length

    this._log(
      'info',
      `[STATS] feed=${stats.feedCount} drop=${stats.droppedCount} buf=${stats.bufferSize}(${stats.bufferedMs.toFixed(0)}ms) rate=${stats.rate.toFixed(3)} jitter_max=${stats.maxJitterMs.toFixed(0)}ms jitter_avg=${avgInterval.toFixed(0)}ms ahead_avg=${avgAheadMs.toFixed(0)}ms behind_count=${behindCount}/${stats.intervals.length} schedule=${stats.scheduleCount} primed=${stats.primedCount} rate_adj=${stats.rateAdjustCount} hard_adj=${stats.hardAdjustCount}`,
    )
  }

  /** 内部统计数据收集 */
  private _getInternalStats(): {
    feedCount: number
    droppedCount: number
    bufferSize: number
    bufferedMs: number
    rate: number
    maxJitterMs: number
    intervals: number[]
    aheadIntervals: number[]
    scheduleCount: number
    primedCount: number
    rateAdjustCount: number
    hardAdjustCount: number
  } {
    // 标记超过 50ms 的到达间隔为"抖动"
    const aheadIntervals = this.recentIntervals.filter((i) => i > 50)
    return {
      feedCount: this.feedCount,
      droppedCount: this.droppedCount,
      bufferSize: this.jitterBuffer.length,
      bufferedMs: this._bufferedDurationMs(),
      rate: this.currentPlaybackRate,
      maxJitterMs: this.maxJitterMs,
      intervals: [...this.recentIntervals],
      aheadIntervals,
      scheduleCount: this.scheduleCount,
      primedCount: this.primedCount,
      rateAdjustCount: this.rateAdjustCount,
      hardAdjustCount: this.hardAdjustCount,
    }
  }

  /** 外部更新视频 PTS（由 H264CanvasPlayer 在每帧渲染时调用） */
  updateVideoPts(pts: number): void {
    this.videoPts = pts
  }

  /** 获取当前 A/V 偏差（ms），用于外部诊断 */
  getAvOffsetMs(): number {
    if (!this.audioContext || !this.currentSource) return 0
    const elapsedSec = this.audioContext.currentTime - this.currentSegmentStartTime
    const elapsedPts = elapsedSec * 90000 * this.currentPlaybackRate
    const currentAudioPts = this.currentSegmentStartPts + elapsedPts
    return (currentAudioPts - this.videoPts) / 90
  }

  /** 获取统计信息 */
  getStats(): {
    feedCount: number
    droppedCount: number
    bufferSize: number
    bufferedMs: number
    rate: number
    maxJitterMs: number
    avgJitterMs: number
    scheduleCount: number
    primedCount: number
    rateAdjustCount: number
    hardAdjustCount: number
    avOffsetMs: number
  } {
    const intervals = this.recentIntervals
    const avgJitterMs =
      intervals.length > 0 ? intervals.reduce((a, b) => a + b, 0) / intervals.length : 0
    return {
      feedCount: this.feedCount,
      droppedCount: this.droppedCount,
      bufferSize: this.jitterBuffer.length,
      bufferedMs: this._bufferedDurationMs(),
      rate: this.currentPlaybackRate,
      maxJitterMs: this.maxJitterMs,
      avgJitterMs,
      scheduleCount: this.scheduleCount,
      primedCount: this.primedCount,
      rateAdjustCount: this.rateAdjustCount,
      hardAdjustCount: this.hardAdjustCount,
      avOffsetMs: this.getAvOffsetMs(),
    }
  }

  setVolume(volume: number): void {
    if (this.gainNode) {
      this.gainNode.gain.value = Math.max(0, Math.min(1, volume))
    }
  }

  getVolume(): number {
    return this.gainNode ? this.gainNode.gain.value : 1.0
  }

  stop(): void {
    if (this.currentSource) {
      try {
        this.currentSource.stop()
      } catch {}
      this.currentSource = null
    }
    this.jitterBuffer = []
    this.primed = false
    this.currentPlaybackRate = 1.0
    this.lastFeedPts = 0
    this.feedCount = 0
    this.droppedCount = 0
    // 重置诊断状态
    this.lastPutLogTime = 0
    this.lastGetLogTime = 0
    this.lastStatsTime = 0
    this.putSampleCounter = 0
    this.getSampleCounter = 0
    this.overflowStreak = 0
    this.underflowStreak = 0
    this.recentIntervals = []
    this.maxJitterMs = 0
    this.scheduleCount = 0
    this.primedCount = 0
    this.rateAdjustCount = 0
    this.hardAdjustCount = 0
  }

  destroy(): void {
    this.stop()
    if (this.audioContext) {
      this.audioContext.close()
      this.audioContext = null
    }
    this.gainNode = null
  }
}

export function g711ToWav(
  g711Data: Uint8Array,
  type: G711Type,
  sampleRate: number = 8000,
): ArrayBuffer {
  const decoder = new G711Decoder(type, sampleRate)
  const pcmData = decoder.decode(g711Data)

  const wavHeader = new Uint8Array(44)
  const view = new DataView(wavHeader.buffer)

  view.setUint32(0, 0x52494646, true)
  view.setUint32(4, 44 + pcmData.length * 2, true)
  view.setUint32(8, 0x57415645, true)
  view.setUint32(12, 0x666d7420, true)
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, sampleRate * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  view.setUint32(36, 0x64617461, true)
  view.setUint32(40, pcmData.length * 2, true)

  const wavData = new Uint8Array(44 + pcmData.length * 2)
  wavData.set(wavHeader, 0)

  let offset = 44
  for (let i = 0; i < pcmData.length; i++) {
    wavData[offset++] = pcmData[i] & 0xff
    wavData[offset++] = (pcmData[i] >> 8) & 0xff
  }

  return wavData.buffer
}
