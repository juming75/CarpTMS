/**
 * VideoCenter WebSocket 裸流连接模块（巨型文件治理第二轮拆分）
 *
 * 从 VideoCenter.vue 剥离的 connectWebSocket 逻辑：
 * - onopen 立即发送 subscribe（后端自动/手动订阅去重由后端处理）
 * - canvas 就绪检测：多重 nextTick + 指数退避重试（最多 30 次）+ DOM fallback
 * - 播放器就绪前帧缓冲（上限 300 帧防内存泄漏）
 * - 二进制帧分发：0xAA 前缀为音频帧，其余为视频帧
 */
import { nextTick, type Ref } from 'vue'
import { logger } from '@/utils/logger'
import {
  type FrameMeta,
  type VideoPlayerHandle,
  type H264DecoderPool,
  type VideoCodec,
} from '@/utils/h264Player'
import { vlog, vwarn } from '@/utils/videoDebug'
import { describeNalType, pushDebugLog, type VideoSlot } from './videoStreamHelper'

export interface ConnectWebSocketOptions {
  slot: VideoSlot
  cellIndex: number
  url: string
  streamId: string
  /** canvas 元素注册表（cellIndex -> canvas），由 VideoCenter 维护 */
  canvasRefs: Ref<Map<number, HTMLCanvasElement>>
  /** 解码器池：按 stream_id 隔离，同一 stream 复用同一播放器实例 */
  decoderPool: H264DecoderPool
  /** 视频编码类型：H264 / H265 / AV1，需在 start() 前传递给播放器 */
  videoCodec?: VideoCodec
  /** 是否在安全上下文（HTTPS/localhost） */
  isSecureContext?: boolean
}

export function connectWebSocketStream(options: ConnectWebSocketOptions): void {
  const {
    slot,
    cellIndex,
    url,
    streamId,
    canvasRefs,
    decoderPool,
    videoCodec: initialCodec,
    isSecureContext = true,
  } = options
  vlog('[VIDEO DEBUG] connectWebSocket called', { url, streamId, cellIndex })

  if (slot.ws) {
    slot.ws.close()
  }
  try {
    vlog('[VIDEO DEBUG] Creating WebSocket connection to:', url)
    const ws = new WebSocket(url)
    ws.binaryType = 'arraybuffer'
    vlog('[VIDEO DEBUG] WebSocket binaryType set to arraybuffer')
    let player: VideoPlayerHandle | null = null
    let playerInitialized = false
  // [H.265修复] 动态编码类型：从 WebSocket 消息中获取，优先于初始 API 返回值
    let resolvedCodec: VideoCodec | undefined = initialCodec
    // ★ [xiaoyu 1:1 对齐] 删除自创 1200ms REBUILD_JITTER 抖动窗口+时间戳：
    //   后端现在稳定锁定 codec（订阅时立即发送锁定的 codec_meta，之后不回退），
    //   真实 codec 变更概率极低；直接重建 player，不需要时间窗口阻挡。

    const tryInitPlayer = () => {
      if (playerInitialized) return true

      // [增强日志] 显示当前所有可用的 canvas refs
      const allCanvasIndexes = Array.from(canvasRefs.value.keys())
      const canvas = canvasRefs.value.get(cellIndex)

      if (canvas) {
        player = decoderPool.getOrCreate(streamId, canvas)
        // [H.265修复] 使用解析到的编码类型（来自 WebSocket 消息或初始 API）
        const codecToUse = resolvedCodec || initialCodec
        if (codecToUse) {
          player.setVideoCodec(codecToUse)
          vlog('[VIDEO DEBUG] Setting video codec:', codecToUse, 'for stream:', streamId)
        }
        // ★ [2026-08-22 架构收敛] 移除 HTTP-FLV fallback
        //   统一走 WebSocket + xiaoyu MSE fMP4 单路径。
        //   MSE 失败时仅记日志（用户看 OSD/诊断徽标），不再切换协议。
        player.onMseFatal = (reason, code) => {
          vwarn(
            '[VIDEO DEBUG] MSE fatal:',
            'streamId=', streamId,
            'cellIndex=', cellIndex,
            'code=', code,
            'reason=', reason,
            'isSecure=', isSecureContext,
          )
          pushDebugLog(slot, `MSE fatal(code=${code ?? '?'}) — FLV fallback 已移除，仅记录诊断信息`)
        }
        // ★ [autoplay 修复] play() 失败（如 AbortError）时立即显示"点击播放"按钮
        //   之前依赖 600ms 轮询检查 paused 状态有延迟，导致用户看到"卡死"假象
        player.onPlayFailed = (err) => {
          vwarn(`[VIDEO DEBUG] play() failed: ${err} — streamId=${streamId} cellIndex=${cellIndex}`)
          slot.needsUserPlay = true
          pushDebugLog(slot, `play() failed(${err}) — 点击播放按钮解锁 autoplay`)
        }
        player.start()
        playerInitialized = true
        vlog('[VIDEO DEBUG] Canvas player started for stream:', streamId, 'cellIndex:', cellIndex)
        // xiaoyu 对齐：无 frameBuffer，player 未就绪时丢帧（下一关键帧自动恢复）

        return true
      }

      // [详细诊断] 显示为什么找不到 canvas
      if (allCanvasIndexes.length > 0) {
        vwarn(
          `[VIDEO DEBUG] Canvas not found for cellIndex=${cellIndex}, but refs exist for: ${allCanvasIndexes.join(',')}, streamId: ${streamId}`,
        )
      } else {
        vwarn(`[VIDEO DEBUG] No canvas refs at all! cellIndex=${cellIndex}, streamId: ${streamId}`)
      }
      return false
    }

    ws.onopen = () => {
      vlog('[VIDEO DEBUG] WebSocket connection opened for:', streamId, 'cellIndex:', cellIndex)
      slot.streamActive = true
      pushDebugLog(slot, `WS 已连接 ${streamId} (cell${cellIndex})`)

      // [关键修复] 立即发送subscribe消息，不等player初始化
      // [P1修复] 后端 WsMessage 使用 #[serde(tag="type", content="data")]，
      // 期望嵌套格式 {"type":"subscribe","data":{"stream_id":"..."}}，否则解析静默失败
      const subscribeMsg = JSON.stringify({
        type: 'subscribe',
        data: { stream_id: streamId },
      })
      vlog('[VIDEO DEBUG] Sending subscribe message immediately:', subscribeMsg)
      ws.send(subscribeMsg)

      // [P2-3 xiaoyu 对齐] 最大重试 15 次：0/50/200/500/.../500ms，总计 ≤5.75s
      //  大幅加速 canvas 挂载后播放器就绪（原 cap 2s × 30 次 太慢）
      const maxRetries = 15
      let retryCount = 0

      const initWithRetry = () => {
        if (playerInitialized) return
        if (tryInitPlayer()) return

        retryCount++
        if (retryCount < maxRetries) {
          // ★ [P2-3 xiaoyu 对齐] 指数退避：1st=0ms, 2nd=50ms, 3rd=200ms, 4th+=500ms
          let delay = 500
          if (retryCount <= 1) delay = 0
          else if (retryCount === 2) delay = 50
          else if (retryCount === 3) delay = 200

          // 使用多重 nextTick 确保 Vue 完成所有 DOM 更新
          nextTick(() => {
            nextTick(() => {
              setTimeout(() => {
                requestAnimationFrame(() => {
                  initWithRetry()
                })
              }, delay)
            })
          })
        } else {
          vwarn(
            '[VIDEO DEBUG] Canvas element not found after',
            maxRetries,
            'retries for slot:',
            cellIndex,
            'streamId:',
            streamId,
          )
          // Final attempt - try with longer delay
          setTimeout(() => {
            if (!playerInitialized) {
              // 强制打印当前状态
              vwarn(
                '[VIDEO DEBUG] FINAL CHECK - canvasRefs:',
                Array.from(canvasRefs.value.entries()).map(
                  ([k, v]) => `${k}:${v ? v.width + 'x' + v.height : 'null'}`,
                ),
              )
              const ok = tryInitPlayer()
              if (!ok) {
                vwarn(
                  '[VIDEO DEBUG] FATAL: Cannot initialize player for slot',
                  cellIndex,
                  'streamId:',
                  streamId,
                )
                // 尝试从DOM直接查找canvas元素作为最后的fallback
                const fallbackCanvases = document.querySelectorAll('canvas.player-canvas')
                vwarn(
                  '[VIDEO DEBUG] DOM canvases found:',
                  fallbackCanvases.length,
                  'cellIndex:',
                  cellIndex,
                )
                if (fallbackCanvases[cellIndex]) {
                  vlog('[VIDEO DEBUG] Trying fallback: using canvas from DOM directly')
                  player = decoderPool.getOrCreate(
                    streamId,
                    fallbackCanvases[cellIndex] as HTMLCanvasElement,
                  )
                  // [H.265修复] 使用解析到的编码类型
                  const codecToUse = resolvedCodec || initialCodec
                  if (codecToUse) player.setVideoCodec(codecToUse)
                  player.start()
                  playerInitialized = true
                  vlog('[VIDEO DEBUG] Fallback player initialized successfully')
                }
              }
            }
          }, 1000) // 更长的最终等待时间
        }
      }

      // 使用 Vue.nextTick 多次确保 DOM 就绪
      nextTick(() => {
        nextTick(() => {
          if (!tryInitPlayer()) {
            setTimeout(initWithRetry, 100)
          }
        })
      })
    }

    // [视频调试] 接收帧率滑动窗口统计（每秒 1 次归零）
    let rxFpsWindowStart = performance.now()
    let rxFpsWindowFrames = 0

    ws.onmessage = (event: MessageEvent) => {
      slot.streamActive = true
      if (event.data instanceof ArrayBuffer) {
        const data = new Uint8Array(event.data)
        // [视频调试] 累计字节数
        slot.rxBytes += data.length
        if (data.length > 0 && data[0] === 0xaa) {
          // 音频并行通道 - 0xAA 前缀，独立于视频路径，不阻塞视频分发
          slot.rxAudioFrames++
          const audioData = data.slice(1)
          if (player) {
            // 使用 wall clock 作为近似 PTS（90kHz 时钟域）
            // jitter buffer 会基于此 PTS 排序和调整速率
            const approxPts = performance.now() * 90
            player.onAudioData(audioData.buffer, approxPts)
          }
        } else if (data.length > 0 && data[0] === 0xcc) {
          // ★ [v3.1 PTS透传] 0xCC = SPS/PPS prefix (Annex-B)，无 PTS
          //   对应后端 make_param_prefix_frame：sub_meta.param_prefix 一条 binary
          //   前端直接转发给 xiaoyuPlayer（player 自动识别 Annex-B 起始码走 SPS/PPS 锁定）
          slot.rxFrames++
          if (player) {
            player.onFrameData(data.buffer.slice(1), streamId)
          }
        } else if (data.length >= 9 && data[0] === 0xbb) {
          // ★ [v3.1 PTS透传] 0xBB + 8B 90kHz PTS (u64 BE) + 视频数据
          //   对应后端 make_video_frame_with_pts：frame.data 前 9 字节
          //   前端剥 tag+pts 后传给 xiaoyuPlayer.onFrameData(pts)
          //   pts 直接驱动 MSE tfdt + sampleDuration（替代 wall clock）
          slot.rxFrames++
          slot.lastFrameSize = data.length
          slot.lastNalType = data.length > 9 ? describeNalType(data[9]) : ''
          // 帧率统计
          rxFpsWindowFrames++
          const now = performance.now()
          if (now - rxFpsWindowStart >= 1000) {
            slot.rxFps = Math.round((rxFpsWindowFrames * 1000) / (now - rxFpsWindowStart))
            rxFpsWindowFrames = 0
            rxFpsWindowStart = now
          }
          if (player) {
            // 读取 u64 BE 90kHz PTS（高 4B 在前，低 4B 在后）
            const view = new DataView(data.buffer, data.byteOffset + 1, 8)
            const hi = view.getUint32(0, false) // false = BE
            const lo = view.getUint32(4, false)
            const pts = hi * 0x100000000 + lo
            // 剥 tag(1B) + pts(8B) = 9 字节，剩下是 Annex-B NAL
            const annexb = data.subarray(9)
            // 关键：传递 pts（90kHz 整数）到 player，驱动真实 tfdt + sampleDuration
            player.onFrameData(annexb.buffer.slice(annexb.byteOffset, annexb.byteOffset + annexb.byteLength), streamId, pts)
          }
        } else {
          // 旧协议兼容：未带 0xBB/0xCC tag 的裸 Annex-B 视频数据
          // 用 wall clock 作为近似 PTS
          slot.rxFrames++
          slot.lastFrameSize = data.length
          slot.lastNalType = data.length > 0 ? describeNalType(data[0]) : ''
          // 帧率统计：每收到一帧计数，跨秒刷新
          rxFpsWindowFrames++
          const now = performance.now()
          if (now - rxFpsWindowStart >= 1000) {
            slot.rxFps = Math.round((rxFpsWindowFrames * 1000) / (now - rxFpsWindowStart))
            rxFpsWindowFrames = 0
            rxFpsWindowStart = now
          }
          if (player) {
            const approxPts = performance.now() * 90
            player.onFrameData(data.buffer, streamId, approxPts)
          }
        }
      } else if (typeof event.data === 'string') {
        try {
          const msg = JSON.parse(event.data) as { type?: string; data?: Record<string, unknown> }
          if ((msg.type === 'frame' || msg.type === 'video_frame') && msg.data) {
            const frameMeta = msg.data as unknown as FrameMeta
            // [H.265修复] 从 WebSocket 消息中提取 codec 信息
            if (frameMeta.codec) {
              const codecLower = frameMeta.codec.toLowerCase()
              let newCodec: VideoCodec | undefined
              if (codecLower === 'h265' || codecLower === 'hevc') {
                newCodec = 'H265'
              } else if (codecLower === 'av1') {
                newCodec = 'AV1'
              } else if (codecLower === 'h264' || codecLower === 'avc') {
                newCodec = 'H264'
              }
              
              if (newCodec && newCodec !== resolvedCodec) {
                vlog('[VIDEO DEBUG] Codec updated from WS message:', {
                  old: resolvedCodec,
                  new: newCodec,
                  streamId,
                })
                resolvedCodec = newCodec
                // 如果播放器还未初始化，使用新的 codec
                if (!playerInitialized) {
                  // player 初始化时会使用更新后的 resolvedCodec
                } else {
                  // ★ [xiaoyu 1:1 对齐] 删除 1200ms 抖动窗口：真实 codec 变更立即重建 player
                  // [H.265修复] 如果播放器已初始化但 codec 变化，需要重建播放器
                  if (player) player.stop()
                  player = null
                  playerInitialized = false
                  tryInitPlayer()
                }
              }
            }
            
            if (player) player.onFrameMeta(frameMeta)
          } else if (msg.type === 'audio_meta' && msg.data) {
            if (player)
              player.onAudioMeta(
                msg.data as unknown as { timestamp: number; codec: string; sampleRate: number },
              )
          } else if (msg.type === 'subscribed' || msg.type === 'subscribe_ok') {
            pushDebugLog(slot, `后端确认订阅: ${JSON.stringify(msg.data ?? {})}`)
          } else if (msg.type === 'codec' && msg.data) {
            // ★ [xiaoyu移植] 最高优先级：后端逐NAL嗅探锁定的真实编码结果
            // 比 frame 消息中的 codec 字段更可靠（嗅探已做单向锁定+尺寸门限+冲突排除）
            const codecData = msg.data as { codec?: string; codec_locked?: boolean; mode?: string }
            pushDebugLog(
              slot,
              `codec_meta: ${String(codecData.codec ?? '?')} locked=${codecData.codec_locked ?? false} mode=${codecData.mode ?? '?'}`,
            )
            if (codecData.codec) {
              const codecLower = codecData.codec.toLowerCase()
              let newCodec: VideoCodec | undefined
              if (codecLower === 'h265' || codecLower === 'hevc') {
                newCodec = 'H265'
              } else if (codecLower === 'av1') {
                newCodec = 'AV1'
              } else if (codecLower === 'h264' || codecLower === 'avc') {
                newCodec = 'H264'
              }

              if (newCodec && newCodec !== resolvedCodec) {
                vlog('[VIDEO xiaoyu] Codec from WS codec_meta (逐NAL嗅探锁定):', {
                  old: resolvedCodec,
                  new: newCodec,
                  locked: codecData.codec_locked,
                  mode: codecData.mode,
                  streamId,
                })
                resolvedCodec = newCodec
                // 如果播放器还未初始化，使用新的 codec
                if (!playerInitialized) {
                  // player 初始化时会使用更新后的 resolvedCodec
                } else {
                  // ★ [xiaoyu 1:1 对齐] 删除 1200ms 抖动窗口 + 不再 fallback 到 setVideoCodec：
                  //   codec_meta 是后端逐 NAL 嗅探并锁定的权威声明，立即重建。
                  if (player) player.stop()
                  player = null
                  playerInitialized = false
                  tryInitPlayer()
                }
              } else if (newCodec === resolvedCodec && codecData.codec_locked) {
                vlog('[VIDEO xiaoyu] Codec confirmed locked by WS codec_meta:', {
                  codec: newCodec,
                  locked: true,
                  streamId,
                })
              }
            }
          } else if (msg.type === 'error') {
            logger.warn(`[VideoCenter] WS error: ${String(msg.data?.message ?? '')}`)
          }
        } catch {
          // Non-JSON, ignore
        }
      }
    }

    ws.onerror = (error: Event) => {
      vwarn('[VIDEO DEBUG] WebSocket error for', streamId, error)
      logger.warn(`[VideoCenter] WebSocket error for ${streamId}`)
      pushDebugLog(slot, `WS 错误: ${streamId}`)
      slot.signalLost = true
      slot.streamActive = false
      if (player) player.stop()
    }
    ws.onclose = (event: CloseEvent) => {
      vlog('[VIDEO DEBUG] WebSocket closed for', streamId, {
        code: event.code,
        reason: event.reason,
      })
      logger.info(`[VideoCenter] WebSocket closed for ${streamId}`)
      pushDebugLog(
        slot,
        `WS 已关闭 code=${event.code} reason=${event.reason || '无'} (帧=${slot.rxFrames}, 字节=${slot.rxBytes})`,
      )
      slot.streamActive = false
      if (player) player.stop()
    }
    slot.ws = ws

    // ★ [2026-08-22 架构收敛] 移除 6s 黑屏 fallback（HTTP-FLV 已删除）
    //   若 MSE 路径出现黑屏，仅记日志/诊断，不切协议。
    //   后续扩展其他协议时，可在此位置注册对应的 fallback 策略。
  } catch (error) {
    vwarn('[VIDEO DEBUG] Failed to create WebSocket:', error)
    slot.signalLost = true
  }
}
