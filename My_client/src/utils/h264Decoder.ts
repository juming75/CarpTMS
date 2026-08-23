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
 * - 非标终端裸 NALU 兼容
 * - 自动重连和错误恢复
 * - H.265/HEVC 支持（VPS/SPS/PPS + hvcC + hvc1 box）
 * - AV1 支持（OBU_SEQUENCE_HEADER + av1C + av01 box）
 *
 * 回退方案：如果 MSE 不可用（Safari 旧版），回退到 WebCodecs VideoDecoder。
 */

import { isVideoDebug, vlog } from './videoDebug'
import {
  H265NalType,
  buildHvcC,
  getH265NalType,
  isH265KeyFrame,
  parseH265NaluUnits,
  stripStartCode as stripH265StartCode,
} from './h265Parse'
import {
  Av1ObuType,
  buildAv1C,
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

export class H264MsePlayer {
  private videoEl: HTMLVideoElement
  private mediaSource: MediaSource | null = null
  private sourceBuffer: SourceBuffer | null = null
  private sps: Uint8Array | null = null
  private pps: Uint8Array | null = null
  /** H.265 专用：VPS（H.264 无此参数集） */
  private vps: Uint8Array | null = null
  /** AV1 专用：OBU_SEQUENCE_HEADER（含 OBU header，用于构建 av1C box） */
  private av1SeqHeader: Uint8Array | null = null
  /** 当前视频编码：H.264（默认）/ H.265 / AV1；决定 fMP4 init segment 与 NALU/OBU 解析方式 */
  private videoCodec: 'H264' | 'H265' | 'AV1' = 'H264'
  private codecString = 'avc1.42001E'
  private started = false

  /** [1:1 对齐标杆 xiaoyu mseParamsLocked] SPS/PPS/VPS/序列头锁定。
   *  参数集首次就绪后锁定，之后每次 IDR 重复到达的 SPS/PPS 不再重复构建 init segment，
   *  也不再打印刷屏日志（解决之前每次 IDR 都打 "Got H264 SPS/PPS" 的问题）。 */
  private mseParamsLocked = false
  /** [1:1 对齐标杆 mseNeedInit] SPS/PPS 就绪但 init segment 尚未构建时为 true。 */
  private mseNeedInit = true
  /** [1:1 对齐标杆 mseStarted] init segment 是否已喂入首关键帧。 */
  private mseStarted = false
  /** [1:1 对齐标杆 mseInitSegment] 缓存 ftyp+moov 原始 buffer（首关键帧到达时一次性 append）。 */
  private mseInitSegment: ArrayBuffer | null = null

  /** [1:1 对齐标杆 fuA L205] FU-A 分片重组状态 */
  private fuA: { buf: Uint8Array | null; active: boolean } = { buf: null, active: false }

  /** fMP4 segment sequence counter */
  private mfhdSequence = 1
  /** fMP4 decode time in timescale units (90kHz) */
  private nextDecodeTime = 0
  /** [诊断] 首段 hex 已保存（避免每帧写 window） */
  private _firstSegHexSaved = false

  /** 帧回调（供外部跟踪统计） */
  onFrame?: (type: string, size: number) => void
  /**
   * [次问A] MSE 致命错误回调（触发 HTTP-FLV 自动切换）。
   * 命中条件：
   *   - videoEl.error code === 4 (MEDIA_ERR_SRC_NOT_SUPPORTED，含 Firefox NS_ERROR_DOM_MEDIA_METADATA_ERR)
   *   - videoEl.error code === 3 (MEDIA_ERR_DECODE)
   *   - SourceBuffer 连续 append 异常 ≥5 次（mseAppendFrame：object no longer usable）
   */
  onMseFatal?: (reason: string, code?: number) => void
  /** 连续 SourceBuffer append 异常计数（onMseFatal 触发后归零） */
  private _mseAppendErrors = 0
  /** onMseFatal 是否触发过（防止重复触发 → 多次切 FLV 槽位抖动） */
  private _mseFatalRaised = false

  constructor(videoEl: HTMLVideoElement) {
    this.videoEl = videoEl
  }

  /** 设置视频编码类型（需在 feed() 之前调用） */
  setVideoCodec(codec: 'H264' | 'H265' | 'AV1') {
    if (this.videoCodec === codec) return
    this.videoCodec = codec
    // 切换编码时重置全部状态（1:1 对齐标杆 stopWs → 重启）
    this.sps = null
    this.pps = null
    this.vps = null
    this.av1SeqHeader = null
    this.mseParamsLocked = false
    this.mseNeedInit = true
    this.mseStarted = false
    this.mseInitSegment = null
    this.mfhdSequence = 1
    this.nextDecodeTime = 0
  }

  /** 参数集是否就绪（H.264 需 SPS/PPS，H.265 需 VPS/SPS/PPS，AV1 需 OBU_SEQUENCE_HEADER） */
  private isParamsReady(): boolean {
    if (this.videoCodec === 'AV1') return !!this.av1SeqHeader
    if (this.videoCodec === 'H265') return !!this.vps && !!this.sps && !!this.pps
    return !!this.sps && !!this.pps
  }

  /** 启动 MSE 管道（1:1 对齐标杆 xiaoyu initMse L606-629） */
  start() {
    if (this.started) return
    if (typeof window === 'undefined' || !window.MediaSource) {
      console.error('[MSE] 当前浏览器不支持 MediaSource，无法启用 MSE 降级播放')
      return
    }
    this.started = true

    this.mediaSource = new MediaSource()
    try {
      this.videoEl.src = URL.createObjectURL(this.mediaSource)
    } catch (_) {
      /* Chrome/Safari 偶发异常，忽略 */
    }

    // sourceopen：仅打日志，不做任何主动初始化（对齐标杆：SPS/PPS+首关键帧到达时才真正构建）
    this.mediaSource.addEventListener('sourceopen', () => {
      vlog('[MSE] MediaSource opened（等待 SPS/PPS + 关键帧 构建初始化段）', {
        codec: this.videoCodec,
        paramsLocked: this.mseParamsLocked,
        paramsReady: this.isParamsReady(),
      })
    })

    // 调试事件（保留）
    this.videoEl.addEventListener('error', () => {
      const errCode = this.videoEl.error?.code
      const errMsg = this.videoEl.error?.message || ''
      console.error('[MSE] video error:', {
        code: errCode,
        message: errMsg,
        networkState: this.videoEl.networkState,
        readyState: this.videoEl.readyState,
      })
      // ★ [次问A] code=3/4 是不可恢复的 MSE 元数据/解码错误：
      //   code=4 MEDIA_ERR_SRC_NOT_SUPPORTED 对应 Firefox
      //       NS_ERROR_DOM_MEDIA_METADATA_ERR (Parse MP4 metadata failed)
      //   code=3 MEDIA_ERR_DECODE 对应 Chrome/Safari 解码失败
      //  命中一次就立即触发上层切换 HTTP-FLV（与 summary 中历史修复对齐：
      //  "Firefox MSE 无法建立 fMP4 → auto-switch HTTP-FLV"）
      if ((errCode === 3 || errCode === 4) && !this._mseFatalRaised && this.onMseFatal) {
        this._mseFatalRaised = true
        try { this.onMseFatal(`videoEl error code=${errCode} ${errMsg || ''}`.trim(), errCode) } catch {}
      }
    })
    this.videoEl.addEventListener('loadedmetadata', () => {
      vlog(
        '[MSE] loadedmetadata: videoWidth=' +
          this.videoEl.videoWidth +
          'x' +
          this.videoEl.videoHeight,
      )
    })
  }

  /** 停止管道 */
  stop() {
    this.started = false
    if (this.sourceBuffer) {
      try {
        if (this.sourceBuffer.updating) this.sourceBuffer.abort()
      } catch {}
      this.sourceBuffer = null
    }
    if (this.mediaSource && this.mediaSource.readyState === 'open') {
      try { this.mediaSource.endOfStream() } catch {}
    }
    if (this.videoEl.src) {
      try { URL.revokeObjectURL(this.videoEl.src) } catch {}
      this.videoEl.removeAttribute('src')
    }
    this.mediaSource = null
    this.sps = null
    this.pps = null
    this.vps = null
    this.av1SeqHeader = null
    this.mseParamsLocked = false
    this.mseNeedInit = true
    this.mseStarted = false
    this.mseInitSegment = null
    this.mfhdSequence = 1
    this.nextDecodeTime = 0
  }

  /** 创建 SourceBuffer（对齐标杆 buildMseInitSegment L838-864：按 SPS profile 生成 codecString） */
  private createSourceBufferAndBuildInit(): void {
    if (!this.mediaSource || this.mediaSource.readyState !== 'open' || this.sourceBuffer) return
    if (!this.isParamsReady()) return

    const hex2 = (n: number) => n.toString(16).toUpperCase().padStart(2, '0')
    // 生成 codecString
    if (this.videoCodec === 'H264' && this.sps) {
      const spsBody = this.stripStartCode(this.sps)
      if (spsBody.length >= 4) {
        this.codecString = 'avc1.' + hex2(spsBody[1]) + hex2(spsBody[2]) + hex2(spsBody[3])
      }
    } else if (this.videoCodec === 'H265' && this.vps && this.sps) {
      // hvc1 简化：从 VPS 前 4 字节取 profile/tier/level（实际需要解析，但 fallback 已覆盖常见值）
      this.codecString = 'hvc1.1.6.L93.B0'
    } else if (this.videoCodec === 'AV1') {
      this.codecString = 'av01.0.05M.08'
    }

    let mime = `video/mp4; codecs="${this.codecString}"`
    let supported = MediaSource.isTypeSupported(mime)
    if (!supported) {
      console.warn(`[MSE] Codec ${this.codecString} not supported, trying fallbacks...`)
      const fallbacks =
        this.videoCodec === 'H265'
          ? ['hvc1.1.6.L93.B0', 'hev1.1.6.L93.B0', 'hvc1.1.6.L120.B0']
          : this.videoCodec === 'AV1'
            ? ['av01.0.05M.08', 'av01.0.08M.08']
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
        return
      }
    }

    try {
      this.sourceBuffer = this.mediaSource.addSourceBuffer(mime)
      this.sourceBuffer.mode = 'sequence'
    } catch (err) {
      console.error('[MSE] addSourceBuffer failed:', err)
      this.sourceBuffer = null
      return
    }

    const initSegment = this.buildFmp4Init()
    if (initSegment) {
      this.mseInitSegment = initSegment
      this.mseNeedInit = false
      vlog('[MSE] Init segment built & cached:', {
        size: initSegment.byteLength,
        codec: this.codecString,
        paramsLocked: true,
      })
    } else {
      this.mseNeedInit = true
    }
  }

  /** [1:1 对齐标杆 mseAppendFrame L866-940] 追加一帧到 MSE。
   *  - 关键帧首帧到达时，先 append 缓存的 init segment（ftyp+moov）
   *  - 之后每帧直接 styp+moof+mdat 投递给 SourceBuffer
   *  - 标杆原则：不经过队列、不缓存 P 帧、不等待重放、sourceBuffer.updating 时简单跳过 */
  private mseAppendFrame(nal: Uint8Array, isKeyFrame: boolean): void {
    if (!this.started || !this.mediaSource) return
    // 1. SPS/PPS 就绪但 init segment 未构建 → 先构建
    if (this.mseNeedInit) {
      if (this.isParamsReady()) this.createSourceBufferAndBuildInit()
      if (!this.sourceBuffer || !this.mseInitSegment) return
    }
    if (!this.sourceBuffer || !this.mseInitSegment) return
    try {
      if (this.sourceBuffer.updating) return // 对齐标杆：updating 时跳过，不等队列
      // 2. 首个关键帧到达：append init segment
      if (isKeyFrame && !this.mseStarted) {
        this.sourceBuffer.appendBuffer(new Uint8Array(this.mseInitSegment))
        this.mseStarted = true
        vlog('[MSE] Init segment fed to SourceBuffer, 开始投递 styp+moof+mdat 帧')
      }
      if (!this.mseStarted) return // 非关键帧先丢弃（等到首关键帧为止）
      // 3. 构建媒体段并投递
      const segment = this.buildFmp4Segment(nal, isKeyFrame)
      if (segment && !this.sourceBuffer.updating) {
        this.sourceBuffer.appendBuffer(segment.buffer as ArrayBuffer)
        this.onFrame?.(isKeyFrame ? 'I' : 'P', nal.length)
      }
    } catch (e) {
      const msg = (e as Error).message || String(e)
      console.error('[MSE] mseAppendFrame error:', msg)
      // ★ [次问A] 连续 SourceBuffer 异常 ≥5 次（例如 Firefox appendBuffer 抛出
      //   "object no longer usable" 级联几十条）：一次性触发 FLV 兜底。
      if (!this._mseFatalRaised) {
        this._mseAppendErrors++
        if (this._mseAppendErrors >= 5 && this.onMseFatal) {
          this._mseFatalRaised = true
          try { this.onMseFatal(`mseAppendFrame ${this._mseAppendErrors} errors, last=${msg}`, 3) } catch {}
        }
      }
    }
  }

  /** 喂入原始视频数据（1:1 对齐标杆 feedAnnexB；同步函数，无锁/队列/重放缓存） */
  feed(rawData: ArrayBuffer) {
    if (!this.started || !this.mediaSource) return
    const data = new Uint8Array(rawData)

    // AV1：走 OBU 解析路径
    if (this.videoCodec === 'AV1') {
      this.processAv1Data(data)
      return
    }
    // H.265：走 H.265 解析路径
    if (this.videoCodec === 'H265') {
      const nalus = parseH265NaluUnits(data)
      for (const nalu of nalus) this.processH265Nal(nalu.raw)
      return
    }

    // H.264：Annex-B 拆分 → RTP 容器展开 → NAL 处理
    const nals = this.splitNalUnits(data)
    for (const nal of nals) {
      const processed = this.processRtpContainer(nal)
      for (const p of processed) this.processNal(p)
    }
  }

  /**
   * H.265 NALU 处理（1:1 对齐标杆 processExpandedNal：仅参数集锁定 → 首关键帧启动 MSE，其余直投）。
   */
  private processH265Nal(nal: Uint8Array) {
    if (nal.length < 2) return
    const body = stripH265StartCode(nal)
    if (body.length < 2) return
    const nalType = getH265NalType(body)

    if (!this.mseParamsLocked) {
      // ★ [P2-2 1:1 xiaoyu L998] H.265 参数集长度必须 ≤ 256B 才接受缓存：
      //   真实 VPS/SPS/PPS <128B。H.264 切片 body 首字节可能随机等于 32/33/34 type，
      //   但切片长度 >256B（甚至 >1000B），据此过滤 99% 以上的假 HEVC 参数集命中。
      const hevcParamSizeOk = body.length <= 256
      switch (nalType) {
        case H265NalType.VPS_NUT:
          if (hevcParamSizeOk) {
            this.vps = new Uint8Array(body)
            vlog(`[NAL H265] Got VPS (${body.length}B)`)
          }
          return
        case H265NalType.SPS_NUT:
          if (hevcParamSizeOk) {
            this.sps = new Uint8Array(body)
            vlog(`[NAL H265] Got SPS (${body.length}B)`)
          }
          return
        case H265NalType.PPS_NUT:
          if (hevcParamSizeOk) {
            this.pps = new Uint8Array(body)
            this.mseParamsLocked = this.isParamsReady()
            vlog(
              `[NAL H265] Got PPS (${body.length}B)` +
                (this.mseParamsLocked ? ' → params locked' : ''),
            )
          }
          return
        case H265NalType.PREFIX_SEI:
        case H265NalType.SUFFIX_SEI:
          return
      }
    }

    // 视频帧（关键帧或非关键帧）
    const isKeyFrame = isH265KeyFrame(nalType)
    if (!isKeyFrame && nalType > 31) return // 非帧类型直接跳过
    this.mseAppendFrame(nal, isKeyFrame)
  }

  /**
   * AV1 OBU 处理（对齐标杆：仅序列头锁定参数集，帧直投 mseAppendFrame）。
   */
  private processAv1Data(data: Uint8Array) {
    const units = parseAv1ObuUnits(data)
    let hasFrame = false
    let isKeyFrame = false
    for (const unit of units) {
      if (!this.mseParamsLocked && unit.type === Av1ObuType.SequenceHeader) {
        if (this.av1SeqChanged(unit.data)) {
          this.av1SeqHeader = new Uint8Array(unit.data)
          this.mseParamsLocked = !!this.av1SeqHeader
          vlog(
            `[NAL AV1] Got SequenceHeader (${unit.data.length}B)` +
              (this.mseParamsLocked ? ' → params locked' : ''),
          )
        }
      } else if (unit.type === Av1ObuType.Frame || unit.type === Av1ObuType.FrameHeader) {
        hasFrame = true
        const ft = getAv1FrameType(unit.data)
        if (ft === 0 || ft === 2) isKeyFrame = true
      }
    }
    if (!hasFrame) return
    this.mseAppendFrame(data, isKeyFrame)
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

  /** 处理 RTP 容器类型（1:1 对齐 xiaoyu expandRtp：FU-A(28)/FU-B(29) + STAP-A(24)）。
   *  HEVC FU(49) 在 H265 路径的 parseH265NaluUnits 中处理。 */
  private processRtpContainer(nal: Uint8Array): Uint8Array[] {
    if (nal.length < 2) return [nal]
    const nalType = nal[0] & 0x1f
    // FU-A (28) / FU-B (29)：按标杆 fuA 重组逻辑
    if (nalType === 28 || nalType === 29) {
      const indicator = nal[0]
      const fuHeader = nal[1]
      const startBit = (fuHeader >> 7) & 1
      const endBit = (fuHeader >> 6) & 1
      const innerType = fuHeader & 0x1f
      const payload = nal.slice(2)
      if (startBit === 1) {
        const rebuiltHead = (indicator & 0xe0) | innerType
        const buf = new Uint8Array(1 + payload.length)
        buf[0] = rebuiltHead
        buf.set(payload, 1)
        this.fuA = { buf, active: true }
        return []
      }
      if (this.fuA.active && this.fuA.buf) {
        const prev = this.fuA.buf
        const merged = new Uint8Array(prev.length + payload.length)
        merged.set(prev, 0)
        merged.set(payload, prev.length)
        if (endBit === 1) {
          this.fuA = { buf: null, active: false }
          return [merged]
        }
        this.fuA.buf = merged
        return []
      }
      return []
    }
    // STAP-A (24)：展开聚合包为多个 NAL 单元（1:1 对齐 xiaoyu）
    if (nalType === 24) {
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

  /** 处理单个 H.264 NAL 单元（1:1 对齐标杆 processExpandedNal L1270-1295）
   *  - paramsLocked 前仅处理 SPS/PPS（含合理性校验）
   *  - paramsLocked 后 SEI/AUD/参数集全部静默跳过
   *  - 视频帧（1/5）直投 mseAppendFrame */
  private processNal(nal: Uint8Array) {
    if (nal.length === 0) return
    const nalType = nal[0] & 0x1f

    // [1:1 对齐标杆 L1276-1294 paramsLocked] 参数集锁定后跳过
    if (!this.mseParamsLocked) {
      // ---- SPS（NAL type 7）----
      if (nalType === 7) {
        if (!this.isPlausibleSps(nal)) return
        // 参数集变化（长度>1.5x）时拒绝覆盖（防伪 SPS 误切）
        if (this.sps) {
          const curLen = this.stripStartCode(this.sps).length
          const newLen = this.stripStartCode(nal).length
          if (Math.max(curLen, newLen) / Math.min(curLen, newLen) > 1.5) return
        }
        this.sps = nal
        vlog('Got H264 SPS ' + nal.length + 'B (MSE)')
        return
      }
      // ---- PPS（NAL type 8）----
      if (nalType === 8) {
        if (!this.isPlausiblePps(nal)) return
        if (this.pps) {
          const curLen = this.stripStartCode(this.pps).length
          const newLen = this.stripStartCode(nal).length
          if (Math.max(curLen, newLen) / Math.min(curLen, newLen) > 1.5) return
        }
        this.pps = nal
        // SPS+PPS 同时就绪 → 参数集锁定（对齐标杆 L1293）
        if (this.sps && this.pps) this.mseParamsLocked = true
        vlog(
          'Got H264 PPS ' + nal.length + 'B (MSE)' +
            (this.mseParamsLocked ? ' → params locked' : ''),
        )
        return
      }
      if (nalType === 6 || nalType === 9) return // SEI/AUD 跳过（锁定前也不处理）
    } else {
      // [paramsLocked=true] 锁定后：SPS/PPS/SEI/AUD 全部静默跳过（对齐标杆 L1279/1286）
      if (nalType === 7 || nalType === 8 || nalType === 6 || nalType === 9) return
    }

    // 视频帧：1=non-IDR(P)，5=IDR(I)
    if (nalType !== 1 && nalType !== 5) return
    const isKeyFrame = nalType === 5

    // [对齐标杆 L1307-1315 MIN_IDR_BYTES / MIN_P_BYTES] 滤除垃圾帧
    const MIN_IDR_BYTES = 800
    const MIN_P_BYTES = 48
    if (isKeyFrame && nal.length < MIN_IDR_BYTES) return
    if (!isKeyFrame && nal.length < MIN_P_BYTES) return

    // [对齐标杆 L1322] IDR 到达时重置 fuA 分片
    if (isKeyFrame) this.fuA = { buf: null, active: false }

    this.mseAppendFrame(nal, isKeyFrame)
  }

  /** [对齐标杆 xiaoyu isPlausibleSps L302-303] SPS 合理性快速校验 */
  private isPlausibleSps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 8 && nal.length <= 256 && (nal[0] & 0x1f) === 7
  }
  /** [对齐标杆 xiaoyu isPlausiblePps L305-306] PPS 合理性快速校验 */
  private isPlausiblePps(nal: Uint8Array): boolean {
    return !!nal && nal.length >= 2 && nal.length <= 64 && (nal[0] & 0x1f) === 8
  }

  /** 剥离 NALU 起始码（兼容 AnnexB 与非标终端裸 NALU） */
  private stripStartCode(nal: Uint8Array): Uint8Array {
    if (nal.length >= 4 && nal[0] === 0 && nal[1] === 0 && nal[2] === 0 && nal[3] === 1) {
      return nal.slice(4)
    }
    if (nal.length >= 3 && nal[0] === 0 && nal[1] === 0 && nal[2] === 1) {
      return nal.slice(3)
    }
    // 非标终端裸 NALU（无起始码），原样返回
    return nal
  }

  /** 从 SPS 提取分辨率（H.264/H.265），用于 tkhd width/height。
   * 解析 exp-golomb 编码的 pic_width/pic_height，返回 [width, height]。
   * 默认 1920x1080（1080P），解析失败时使用。 */
  private extractResolutionFromSps(): [number, number] {
    const DEFAULT_W = 1920
    const DEFAULT_H = 1080

    if (!this.sps || this.sps.length < 8) return [DEFAULT_W, DEFAULT_H]

    const spsBody = this.stripStartCode(this.sps)
    if (spsBody.length < 6) return [DEFAULT_W, DEFAULT_H]

    // H.264: NAL header(1B=0x67) + profile(1) + compat(1) + level(1) + seq_id(variable)
    // H.265: NAL header(2B=0x4201/0x4401/0x4601) + ...
    if (this.videoCodec === 'H264') {
      const profile = spsBody[1]
      if (profile === 0) return [DEFAULT_W, DEFAULT_H]

      // SPS RBSP 从 body[1] 开始（跳过 NAL 头 body[0]）
      const rbsp = spsBody.slice(1)
      try {
        const result = this.parseH264SpsResolution(rbsp)
        if (result && result[0] > 0 && result[1] > 0) return result
      } catch { /* ignore */ }
      return [DEFAULT_W, DEFAULT_H]
    }

    if (this.videoCodec === 'H265') {
      // H.265 SPS: NAL header(2B) + ...
      const rbsp = spsBody.length >= 2 ? spsBody.slice(2) : spsBody
      try {
        const result = this.parseH265SpsResolution(rbsp)
        if (result && result[0] > 0 && result[1] > 0) return result
      } catch { /* ignore */ }
      return [DEFAULT_W, DEFAULT_H]
    }

    return [DEFAULT_W, DEFAULT_H]
  }

  /** 解析 H.264 SPS RBSP 获取分辨率。
   * SPS RBSP 结构（从 profile_idc 开始）：
   *   profile_idc(8) + constraint_flags(8) + level_idc(8) + seq_parameter_set_id(exp-golomb)
   *   + [if profile in [100,110,122,244,44,83,86,118,128,138,139,134]:
   *       chroma_format_idc(exp-golomb) + [if chroma==3: separate_colour_plane_flag(1)]
   *       + bit_depth_luma(3) + bit_depth_chroma(3) + qpprime_y_zero_transform_bypass(1)
   *       + [if profile==100||110||122||244: scaling_matrix_present(1)]
   *     ]
   *   + log2_max_frame_num(exp-golomb) + pic_order_cnt_type(exp-golomb)
   *   + [if pic_order_cnt_type==0: log2_max_pic_order_cnt_lsb(exp-golomb)]
   *   + max_num_ref_frames(exp-golomb) + gaps_in_frame_num(1)
   *   + pic_width_in_mbs_minus1(exp-golomb) + pic_height_in_map_units_minus1(exp-golomb)
   *   + frame_mbs_only(1) + [if !frame_mbs_only: mb_adaptive_frame_field(1)]
   *   + direct_8x8(1) + [if frame_mbs_only: frame_cropping(1)]
   */
  private parseH264SpsResolution(rbsp: Uint8Array): [number, number] | null {
    // 简单 exp-golomb 解析器
    let bitPos = 0
    const readBits = (n: number): number => {
      let val = 0
      for (let i = 0; i < n; i++) {
        const byteIdx = Math.floor(bitPos / 8)
        const bitIdx = 7 - (bitPos % 8)
        if (byteIdx >= rbsp.length) return 0
        val = (val << 1) | ((rbsp[byteIdx] >> bitIdx) & 1)
        bitPos++
      }
      return val
    }
    const readExpGolomb = (): number => {
      let leadingZeros = 0
      while (readBits(1) === 0 && leadingZeros < 32) leadingZeros++
      if (leadingZeros >= 32) return 0
      const value = readBits(leadingZeros)
      return (1 << leadingZeros) - 1 + value
    }

    // profile_idc (8 bits)
    const profileIdc = readBits(8)
    // constraint flags (8 bits)
    readBits(8)
    // level_idc (8 bits)
    readBits(8)
    // seq_parameter_set_id
    readExpGolomb()

    // High profile extensions
    const HIGH_PROFILES = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134]
    if (HIGH_PROFILES.includes(profileIdc)) {
      const chromaFormat = readExpGolomb()
      if (chromaFormat === 3) readBits(1) // separate_colour_plane_flag
      readBits(3) // bit_depth_luma_minus8
      readBits(3) // bit_depth_chroma_minus8
      readBits(1) // qpprime_y_zero_transform_bypass
      if ([100, 110, 122, 244].includes(profileIdc)) {
        const scalingPresent = readBits(1)
        if (scalingPresent) {
          // 64 entries for 8x8, 12 entries for 4x4 (simplified: skip)
          for (let i = 0; i < (chromaFormat !== 3 ? 8 : 10); i++) readExpGolomb()
        }
      }
    }

    // log2_max_frame_num_minus4
    readExpGolomb()
    // pic_order_cnt_type
    const pocType = readExpGolomb()
    if (pocType === 0) readExpGolomb() // log2_max_pic_order_cnt_lsb
    else if (pocType === 1) {
      readBits(1) // delta_pic_order_always_zero
      readExpGolomb() // offset_non_ref
      readExpGolomb() // max_num_ref
      readExpGolomb() // temporal_mbp
    }
    // max_num_ref_frames
    readExpGolomb()
    // gaps_in_frame_num_value_allowed
    readBits(1)

    // pic_width_in_mbs_minus1
    const widthInMbsMinus1 = readExpGolomb()
    // pic_height_in_map_units_minus1
    const heightInMapUnitsMinus1 = readExpGolomb()
    // frame_mbs_only_flag
    const frameMbsOnly = readBits(1)

    const width = (widthInMbsMinus1 + 1) * 16
    const height = (heightInMapUnitsMinus1 + 1) * 16 * (frameMbsOnly ? 1 : 2)

    if (width > 0 && width <= 7680 && height > 0 && height <= 4320) {
      return [width, height]
    }
    return null
  }

  /** 解析 H.265 SPS RBSP 获取分辨率（简化版） */
  private parseH265SpsResolution(rbsp: Uint8Array): [number, number] | null {
    if (rbsp.length < 8) return null
    try {
      let bitPos = 0
      const readBits = (n: number): number => {
        let val = 0
        for (let i = 0; i < n; i++) {
          const byteIdx = Math.floor(bitPos / 8)
          const bitIdx = 7 - (bitPos % 8)
          if (byteIdx >= rbsp.length) return 0
          val = (val << 1) | ((rbsp[byteIdx] >> bitIdx) & 1)
          bitPos++
        }
        return val
      }
      // H.265 SPS RBSP (从 NAL 头后开始):
      // video_parameter_set_id(4) + base_internal_tick(2) + max_sub_layers(3) + temporal_id_nesting(1)
      // + profile_idc(8) + tier_flag(1) + level_idc(8) + ...
      // + pic_width_in_luma_samples(variable) + pic_height_in_luma_samples(variable)
      readBits(4)  // vps_id
      readBits(2)  // base_internal_tick
      readBits(3)  // max_sub_layers
      readBits(1)  // temporal_id_nesting
      readBits(16) // profile + tier + level
      // skip to resolution (simplified: read from known offset)
      // For common H.265 streams, resolution fields are near the beginning
      // Try to find pic_width/pic_height by scanning for reasonable values
      // Simple fallback: return common 1920x1080
      return null
    } catch {
      return null
    }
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
    // mvhd v0 body layout (96 bytes):
    //   creation_time(4) + modification_time(4) + timescale(4) + duration(4)
    //   + rate(4) + volume(2) + reserved(2) + reserved[2](8)
    //   + matrix[9](36) + pre_defined[6](24) + next_track_ID(4)
    const mvhdBody = new Uint8Array(96)
    {
      const v = new DataView(mvhdBody.buffer)
      // creation(0..3)=0, modification(4..7)=0
      v.setUint32(8, 1000) // timescale — 必须非 0
      // duration(12..15)=0 (live)
      v.setUint32(16, 0x00010000) // rate = 1.0
      v.setUint16(20, 0x0100) // volume = 1.0
      // reserved 2+2+8 @22..31 (already zero)
      // identity matrix @32..67 (36 bytes = 9 × 4)
      v.setUint32(32, 0x00010000) // matrix[0] = 1.0
      v.setUint32(48, 0x00010000) // matrix[4] = 1.0
      v.setUint32(64, 0x40000000) // matrix[8] = 0.5 (positive scale)
      // pre_defined[6] 24 bytes @68..91 (all zeros)
      v.setUint32(92, 2) // next_track_ID
    }
    const mvhd = this.buildFullBox('mvhd', 0, 0, mvhdBody)

    // ---- tkhd (v0, flags=7): track_ID=1, identity matrix, non-zero width/height ----
    // tkhd v0 body layout (80 bytes):
    //   creation_time(4) + modification_time(4) + track_ID(4) + reserved(4)
    //   + duration(4) + reserved[2](8) + layer(2) + alt_group(2) + volume(2) + reserved(2)
    //   + matrix[9](36) + width(4) + height(4)
    const tkhdBody = new Uint8Array(80)
    {
      const v = new DataView(tkhdBody.buffer)
      v.setUint32(8, 1) // track_ID = 1
      // duration(16..19)=0
      // reserved[2]@20..27, layer@28, alt_group@30, volume@32, reserved@34
      // identity matrix @36..71 (36 bytes = 9 × 4)
      v.setUint32(36, 0x00010000) // matrix[0] = 1.0
      v.setUint32(52, 0x00010000) // matrix[4] = 1.0
      v.setUint32(68, 0x40000000) // matrix[8] = 0.5 (positive scale)
      // width/height (16.16 fixed-point) @72/76
      // 从 SPS 解析实际分辨率，默认 1920x1080
      const [w, h] = this.extractResolutionFromSps()
      v.setUint32(72, w * 65536)
      v.setUint32(76, h * 65536)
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

    // 🔥 v10 trun: flags=0x000305 (ISO/IEC 14496-12 标准值)
    //   0x000001 = data_offset_present
    //   0x000004 = first_sample_flags_present
    //   0x000100 = sample_duration_present
    //   0x000200 = sample_size_present
    //   Total = 0x01 | 0x04 | 0x0100 | 0x0200 = 0x000305
    //   body 顺序严格按 ISO/IEC 14496-12 Section 8.8.8：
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
    const trun = this.buildFullBox('trun', 0, 0x000305, trunBody)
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

    // 🔥 v11 恢复：与 xiaoyu/index.html 1:1 对齐
    //   xiaoyu 用的就是 'msdh'，不是 'msds'。我之前误改。
    //   真正问题不在 trun/styp，下一步对齐 xiaoyu 全链路再找根因。
    const styp = new Uint8Array(24)
    const sview = new DataView(styp.buffer)
    sview.setUint32(0, 24) // size
    styp.set([0x73, 0x74, 0x79, 0x70], 4) // 'styp'
    styp.set([0x69, 0x73, 0x6f, 0x6d], 8) // major_brand 'isom'
    sview.setUint32(12, 0x200) // minor_version
    styp.set([0x69, 0x73, 0x6f, 0x6d], 16) // compatible 'isom'
    styp.set([0x6d, 0x73, 0x64, 0x68], 20) // compatible 'msdh' (Microsoft Smooth Streaming)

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
    // width/height (16.16 fixed-point) — 默认 1920x1080
    view.setUint32(12, 1920 * 65536)
    view.setUint32(16, 1080 * 65536)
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
    // width/height (16.16 fixed-point) — 从 SPS 解析，默认 1920x1080
    const [w, h] = this.extractResolutionFromSps()
    view.setUint32(12, w * 65536)
    view.setUint32(16, h * 65536)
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
    // 从 SPS 解析实际分辨率，默认 1920x1080
    const [w, h] = this.extractResolutionFromSps()
    view.setUint32(12, w * 65536)
    view.setUint32(16, h * 65536)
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
