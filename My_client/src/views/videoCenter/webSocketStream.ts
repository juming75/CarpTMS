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
import type { VideoSlot } from './videoStreamHelper'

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
  const { slot, cellIndex, url, streamId, canvasRefs, decoderPool, videoCodec } = options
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

    const tryInitPlayer = () => {
      if (playerInitialized) return true

      // [增强日志] 显示当前所有可用的 canvas refs
      const allCanvasIndexes = Array.from(canvasRefs.value.keys())
      const canvas = canvasRefs.value.get(cellIndex)

      if (canvas) {
        player = decoderPool.getOrCreate(streamId, canvas)
        // 在 start() 前设置视频编码类型，决定 NALU 解析与解码器配置（avcC/hvcC）
        if (videoCodec) player.setVideoCodec(videoCodec)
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

      // [关键修复] 立即发送subscribe消息，不等player初始化
      // 后端自动订阅（URL参数）和手动订阅都走这条路径，后端会处理重复
      const subscribeMsg = JSON.stringify({ type: 'subscribe', stream_id: streamId })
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
                  if (videoCodec) player.setVideoCodec(videoCodec)
                  player.start()
                  playerInitialized = true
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

    ws.onmessage = (event: MessageEvent) => {
      slot.streamActive = true
      if (event.data instanceof ArrayBuffer) {
        const data = new Uint8Array(event.data)
        if (data.length > 0 && data[0] === 0xaa) {
          // Audio frame - 0xAA prefix
          const audioData = data.slice(1)
          if (player) {
            // 使用 wall clock 作为近似 PTS（90kHz 时钟域）
            // jitter buffer 会基于此 PTS 排序和调整速率
            const approxPts = performance.now() * 90
            player.onAudioData(audioData.buffer, approxPts)
          }
        } else {
          // Video frame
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
            if (player) player.onFrameMeta(msg.data as unknown as FrameMeta)
          } else if (msg.type === 'audio_meta' && msg.data) {
            if (player)
              player.onAudioMeta(
                msg.data as unknown as { timestamp: number; codec: string; sampleRate: number },
              )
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
      slot.streamActive = false
      if (player) player.stop()
    }
    slot.ws = ws
  } catch (error) {
    vwarn('[VIDEO DEBUG] Failed to create WebSocket:', error)
    slot.signalLost = true
  }
}
