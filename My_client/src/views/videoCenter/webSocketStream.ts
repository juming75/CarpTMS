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
}

export function connectWebSocketStream(options: ConnectWebSocketOptions): void {
  const { slot, cellIndex, url, streamId, canvasRefs, decoderPool, videoCodec: initialCodec } = options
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
    // Frame buffer: store frames while player is being initialized
    const frameBuffer: ArrayBuffer[] = []
    let frameBufferWarned = false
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
        player.start()
        playerInitialized = true
        vlog('[VIDEO DEBUG] Canvas player started for stream:', streamId, 'cellIndex:', cellIndex)

        // Flush buffered frames
        if (frameBuffer.length > 0) {
          vlog(`[VIDEO DEBUG] Flushing ${frameBuffer.length} buffered frames for ${streamId}`)
          for (const buf of frameBuffer) {
            if (player) player.onFrameData(buf, streamId)
          }
          frameBuffer.length = 0
        }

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

      // [关键修复] 使用指数退避重试 + 多次 nextTick 确保 DOM 完全就绪
      const maxRetries = 30
      let retryCount = 0

      const initWithRetry = () => {
        if (playerInitialized) return
        if (tryInitPlayer()) return

        retryCount++
        if (retryCount < maxRetries) {
          // 指数退避: 100ms, 150ms, 225ms, 337ms, 506ms, ... 最大2秒
          const delay = Math.min(100 * Math.pow(1.5, retryCount), 2000)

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
                  lastRebuildTs = performance.now()
                  // Flush buffered frames
                  for (const buf of frameBuffer) {
                    if (player) player.onFrameData(buf, streamId)
                  }
                  frameBuffer.length = 0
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
          // Audio frame - 0xAA prefix
          slot.rxAudioFrames++
          const audioData = data.slice(1)
          if (player) {
            // 使用 wall clock 作为近似 PTS（90kHz 时钟域）
            // jitter buffer 会基于此 PTS 排序和调整速率
            const approxPts = performance.now() * 90
            player.onAudioData(audioData.buffer, approxPts)
          }
        } else {
          // Video frame
          // [视频调试] 累计视频帧数与最近一帧信息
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
            player.onFrameData(event.data, streamId)
          } else {
            // Buffer frame until player is ready
            if (frameBuffer.length < 300) {
              // Cap buffer to prevent memory leak
              frameBuffer.push(event.data)
              if (!frameBufferWarned && frameBuffer.length % 50 === 0) {
                frameBufferWarned = true
                vwarn(
                  `[VIDEO DEBUG] Buffering frames (${frameBuffer.length}) - player not ready yet for ${streamId}`,
                )
              }
            }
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
                  // 重新冲刷缓冲帧
                  if (frameBuffer.length > 0) {
                    vlog(`[VIDEO DEBUG] Re-flushing ${frameBuffer.length} buffered frames after codec change`)
                    for (const buf of frameBuffer) {
                      const p = player as VideoPlayerHandle | null
                      if (p) p.onFrameData(buf, streamId)
                    }
                    frameBuffer.length = 0
                  }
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
                  if (frameBuffer.length > 0) {
                    vlog(`[VIDEO xiaoyu] Re-flushing ${frameBuffer.length} buffered frames after locked codec correction`)
                    for (const buf of frameBuffer) {
                      const p = player as VideoPlayerHandle | null
                      if (p) p.onFrameData(buf, streamId)
                    }
                    frameBuffer.length = 0
                  }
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
  } catch (error) {
    vwarn('[VIDEO DEBUG] Failed to create WebSocket:', error)
    slot.signalLost = true
  }
}
