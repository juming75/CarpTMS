import type { Ref } from 'vue'
import { logger } from '@/utils/logger'

/** 分片渲染配置：每批渲染标记数 */
const MARKER_CHUNK_SIZE = 100

/**
 * 地图标记分片渲染器（从 MapWindow.vue 拆出，P2-3 优化）。
 * 大量标记时按 requestAnimationFrame 分批写入目标 ref，避免长任务阻塞主线程。
 * @param target 渲染目标（如 mapVehicles）
 */
export function useChunkedMarkerRender<T>(target: Ref<T[]>) {
  let renderIndex = 0
  let renderTimer: number | null = null
  let cachedItems: T[] = [] // 缓存所有数据

  function startChunkedMarkerRender(items: T[]): Promise<void> {
    return new Promise((resolve) => {
      // 停止之前的渲染
      if (renderTimer !== null) {
        cancelAnimationFrame(renderTimer)
        renderTimer = null
      }

      cachedItems = items
      renderIndex = 0

      if (items.length <= MARKER_CHUNK_SIZE) {
        // 数量较少，直接渲染
        target.value = items
        resolve()
        return
      }

      // 数量较多，使用分片渲染
      const renderChunk = () => {
        const endIndex = Math.min(renderIndex + MARKER_CHUNK_SIZE, items.length)
        target.value = cachedItems.slice(0, endIndex)

        renderIndex = endIndex

        if (renderIndex < items.length) {
          renderTimer = requestAnimationFrame(renderChunk)
        } else {
          renderTimer = null
          logger.debug(`[MapWindow] 分片渲染完成: ${items.length} 个标记`)
          resolve()
        }
      }

      renderChunk()
    })
  }

  /** 停止分片渲染 */
  function stopChunkedMarkerRender() {
    if (renderTimer !== null) {
      cancelAnimationFrame(renderTimer)
      renderTimer = null
    }
  }

  /** 清理分片渲染资源 */
  function cleanupMarkerRender() {
    stopChunkedMarkerRender()
    cachedItems = []
    target.value = []
  }

  return {
    startChunkedMarkerRender,
    stopChunkedMarkerRender,
    cleanupMarkerRender,
  }
}
