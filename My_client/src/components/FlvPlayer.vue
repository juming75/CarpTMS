<template>
  <div class="flv-player-container">
    <video
      ref="videoElement"
      class="flv-video"
      :autoplay="autoplay"
      :muted="muted"
      :playsinline="true"
      :crossorigin="'anonymous'"
      @loadedmetadata="onLoadedMetadata"
      @play="onPlay"
      @pause="onPause"
      @ended="onEnded"
      @error="onError"
      @waiting="onWaiting"
      @playing="onPlaying"
      @timeupdate="onTimeUpdate"
      @progress="onProgress"
    ></video>

    <div v-if="isLoading && !hasError" class="loading-overlay">
      <div class="loading-spinner"></div>
      <span class="loading-text">连接中...</span>
    </div>

    <div v-if="hasError" class="error-overlay">
      <span class="error-text">{{ errorMessage }}</span>
      <button class="retry-btn" @click="retry">重试</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch, nextTick } from 'vue'
import FlvJs from 'flv.js'
import logger from '@/utils/logger'

interface Props {
  src: string
  autoplay?: boolean
  muted?: boolean
  /** 视频编码类型：H264 / H265 / AV1，用于编解码能力检测与日志 */
  videoCodec?: 'H264' | 'H265' | 'AV1'
}

const props = withDefaults(defineProps<Props>(), {
  autoplay: true,
  muted: true,
  videoCodec: 'H264',
})

const emit = defineEmits<{
  (e: 'ready'): void
  (e: 'error', error: Error): void
  (e: 'loadedmetadata'): void
  (e: 'play'): void
  (e: 'pause'): void
  (e: 'ended'): void
  (e: 'waiting'): void
  (e: 'playing'): void
  (e: 'timeupdate', time: number): void
}>()

const videoElement = ref<HTMLVideoElement | null>(null)
const flvPlayer = ref<FlvJs.Player | null>(null)

const isPlaying = ref(false)
const isLoading = ref(true)
const hasError = ref(false)
const errorMessage = ref('')
const currentTime = ref(0)

function initFlv() {
  if (!videoElement.value) return

  // H.265/HEVC 能力检测：标准 flv.js 对 HEVC 支持有限，
  // 需要浏览器 MSE 支持 hvc1 codec 且 flv.js 能正确解析 HEVC FLV 流
  if (props.videoCodec === 'H265') {
    const hevcSupported =
      videoElement.value.canPlayType('video/mp4; codecs="hvc1.1.6.L93.B0"') !== ''
    if (!hevcSupported) {
      logger.warn(
        '[FLV] H.265/HEVC 检测到，但当前浏览器 MSE 不支持 HEVC 解码，FLV 播放可能失败',
      )
    } else {
      logger.info('[FLV] H.265/HEVC 播放，浏览器支持 HEVC 解码（依赖 flv.js HEVC 解析能力）')
    }
  }

  if (!FlvJs.isSupported()) {
    errorMessage.value = '浏览器不支持 FLV 播放'
    hasError.value = true
    emit('error', new Error('Browser does not support FLV playback'))
    return
  }

  destroyFlv()

  // 第一参为 MediaDataSource（流源描述），第二参为 Config（播放行为配置）
  flvPlayer.value = FlvJs.createPlayer(
    {
      type: 'flv',
      url: props.src,
      isLive: true,
      hasAudio: false,
      hasVideo: true,
    },
    {
      enableStashBuffer: false,
      stashInitialSize: 128,
      autoCleanupSourceBuffer: true,
      autoCleanupMaxBackwardDuration: 10,
      autoCleanupMinBackwardDuration: 5,
      fixAudioTimestampGap: false,
      lazyLoad: false,
      liveBufferLatencyChasing: true,
      liveBufferLatencyMaxLatency: 3.0,
      liveBufferLatencyMinRemain: 0.5,
      liveBufferLatencyMinFactor: 0.6,
      catchVideoException: true,
    } as FlvJs.Config,
  )

  flvPlayer.value.attachMediaElement(videoElement.value)
  flvPlayer.value.load()

  flvPlayer.value.on(
    FlvJs.Events.ERROR,
    (errorType: string, errorDetail: string, errorInfo?: { isFatal?: boolean }) => {
      console.error('[FLV] Error:', errorType, errorDetail)
      isLoading.value = false

      if (errorInfo && errorInfo.isFatal) {
        errorMessage.value = `播放错误: ${errorDetail}`
        hasError.value = true
        emit('error', new Error(`${errorType}: ${errorDetail}`))
      }
    },
  )

  flvPlayer.value.on(FlvJs.Events.LOADING_COMPLETE, () => {
    isLoading.value = false
  })

  flvPlayer.value.on(FlvJs.Events.MEDIA_INFO, (mediaInfo: Record<string, unknown>) => {
    logger.info('[FLV] Media info:', mediaInfo)
  })

  flvPlayer.value.on(FlvJs.Events.STATISTICS_INFO, () => {
    if (isLoading.value) {
      isLoading.value = false
      emit('ready')
    }
  })

  if (props.autoplay) {
    const playPromise = videoElement.value.play()
    if (playPromise) {
      playPromise.catch((e) => {
        console.warn('[FLV] Autoplay failed:', e)
      })
    }
  }
}

function destroyFlv() {
  if (flvPlayer.value) {
    flvPlayer.value.pause()
    flvPlayer.value.unload()
    flvPlayer.value.detachMediaElement()
    flvPlayer.value.destroy()
    flvPlayer.value = null
  }
}

function retry() {
  hasError.value = false
  errorMessage.value = ''
  isLoading.value = true
  nextTick(() => {
    initFlv()
  })
}

function onLoadedMetadata() {
  isLoading.value = false
  emit('loadedmetadata')
}

function onPlay() {
  isPlaying.value = true
  isLoading.value = false
  emit('play')
}

function onPause() {
  isPlaying.value = false
  emit('pause')
}

function onEnded() {
  isPlaying.value = false
  emit('ended')
}

function onError() {
  errorMessage.value = '视频播放错误'
  hasError.value = true
  isLoading.value = false
  emit('error', new Error('Video playback error'))
}

function onWaiting() {
  isLoading.value = true
  emit('waiting')
}

function onPlaying() {
  isLoading.value = false
  emit('playing')
}

function onTimeUpdate() {
  if (!videoElement.value) return
  currentTime.value = videoElement.value.currentTime
  emit('timeupdate', currentTime.value)
}

function onProgress() {
  isLoading.value = false
}

watch(
  () => props.src,
  (newSrc) => {
    if (newSrc) {
      isLoading.value = true
      hasError.value = false
      errorMessage.value = ''
      nextTick(() => {
        initFlv()
      })
    }
  },
)

onMounted(() => {
  if (props.src) {
    isLoading.value = true
    nextTick(() => {
      initFlv()
    })
  }
})

onUnmounted(() => {
  destroyFlv()
})

defineExpose({
  play: () => videoElement.value?.play(),
  pause: () => videoElement.value?.pause(),
  destroy: destroyFlv,
})
</script>

<style scoped>
.flv-player-container {
  position: relative;
  width: 100%;
  height: 100%;
  background: #000;
  overflow: hidden;
}

.flv-video {
  width: 100%;
  height: 100%;
  object-fit: contain;
  background: #000;
}

.loading-overlay {
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  bottom: 0;
  display: flex;
  flex-direction: column;
  justify-content: center;
  align-items: center;
  background: rgba(0, 0, 0, 0.6);
  z-index: 10;
}

.loading-spinner {
  width: 32px;
  height: 32px;
  border: 3px solid rgba(255, 255, 255, 0.3);
  border-top-color: #409eff;
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.loading-text {
  color: #fff;
  margin-top: 10px;
  font-size: 13px;
}

.error-overlay {
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  bottom: 0;
  display: flex;
  flex-direction: column;
  justify-content: center;
  align-items: center;
  background: rgba(0, 0, 0, 0.8);
  z-index: 10;
}

.error-text {
  color: #f56c6c;
  font-size: 14px;
  margin-bottom: 12px;
}

.retry-btn {
  background: #409eff;
  color: #fff;
  border: none;
  padding: 6px 18px;
  border-radius: 4px;
  cursor: pointer;
  font-size: 13px;
  transition: background 0.2s;
}

.retry-btn:hover {
  background: #66b1ff;
}
</style>
