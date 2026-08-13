<template>
  <div class="hls-player-container">
    <video
      ref="videoElement"
      class="hls-video"
      :poster="poster"
      @timeupdate="onTimeUpdate"
      @loadedmetadata="onLoadedMetadata"
      @play="onPlay"
      @pause="onPause"
      @ended="onEnded"
      @error="onError"
    ></video>

    <div class="hls-controls" :class="{ hidden: !showControls }">
      <div class="progress-bar" @click="seek">
        <div class="progress-fill" :style="{ width: progressPercent + '%' }"></div>
        <div class="progress-buffer" :style="{ width: bufferPercent + '%' }"></div>
        <div class="progress-handle" :style="{ left: progressPercent + '%' }"></div>
      </div>

      <div class="controls-bar">
        <div class="time-display">
          <span>{{ formatTime(currentTime) }}</span>
          <span class="time-separator">/</span>
          <span>{{ formatTime(duration) }}</span>
        </div>

        <div class="control-buttons">
          <button class="control-btn" title="播放/暂停" @click="togglePlay">
            <svg v-if="!isPlaying" viewBox="0 0 24 24" fill="currentColor">
              <path d="M8 5v14l11-7z" />
            </svg>
            <svg v-else viewBox="0 0 24 24" fill="currentColor">
              <path d="M6 19h4V5H6v14zm8-14v14h4V5h-4z" />
            </svg>
          </button>

          <button class="control-btn" title="停止" @click="stop">
            <svg viewBox="0 0 24 24" fill="currentColor">
              <path d="M6 6h12v12H6z" />
            </svg>
          </button>

          <div class="volume-control">
            <button class="control-btn" title="静音" @click="toggleMute">
              <svg v-if="!isMuted && volume > 0.5" viewBox="0 0 24 24" fill="currentColor">
                <path
                  d="M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z"
                />
              </svg>
              <svg v-else-if="!isMuted && volume <= 0.5" viewBox="0 0 24 24" fill="currentColor">
                <path
                  d="M7 9v6h4l5 5V4L11 9H7zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z"
                />
              </svg>
              <svg v-else viewBox="0 0 24 24" fill="currentColor">
                <path
                  d="M16.5 12c0-1.77-1.02-3.29-2.5-4.03v2.21l2.45 2.45c.03-.2.05-.41.05-.63zm2.5 0c0 .94-.2 1.82-.54 2.64l1.51 1.51C20.63 14.91 21 13.5 21 12c0-4.28-2.99-7.86-7-8.77v2.06c2.89.86 5 3.54 5 6.71zM4.27 3L3 4.27 7.73 9H3v6h4l5 5v-6.73l4.25 4.25c-.67.52-1.42.93-2.25 1.18v2.06c1.38-.31 2.63-.95 3.69-1.81L19.73 21 21 19.73 4.27 3zM12 4L9.91 6.09 12 8.18V4z"
                />
              </svg>
            </button>
            <input
              type="range"
              min="0"
              max="1"
              step="0.1"
              :value="volume"
              class="volume-slider"
              @input="onVolumeChange"
            />
          </div>

          <div class="speed-control">
            <select :value="playbackRate" class="speed-select" @change="onSpeedChange">
              <option :value="0.5">0.5x</option>
              <option :value="1">1x</option>
              <option :value="1.5">1.5x</option>
              <option :value="2">2x</option>
            </select>
          </div>
        </div>
      </div>
    </div>

    <div v-if="isLoading" class="loading-overlay">
      <div class="loading-spinner"></div>
      <span class="loading-text">加载中...</span>
    </div>

    <div v-if="hasError" class="error-overlay">
      <span class="error-text">{{ errorMessage }}</span>
      <button class="retry-btn" @click="retry">重试</button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch, computed, nextTick } from 'vue'
import Hls from 'hls.js'
import logger from '@/utils/logger'

interface Props {
  src: string
  autoplay?: boolean
  controls?: boolean
  poster?: string
  /** 视频编码类型：H264 / H265 / AV1，用于编解码能力检测与日志 */
  videoCodec?: 'H264' | 'H265' | 'AV1'
}

const props = withDefaults(defineProps<Props>(), {
  autoplay: false,
  controls: true,
  poster: '',
  videoCodec: 'H264',
})

const emit = defineEmits<{
  (e: 'timeupdate', time: number): void
  (e: 'loadedmetadata', duration: number): void
  (e: 'play'): void
  (e: 'pause'): void
  (e: 'ended'): void
  (e: 'error', error: Error): void
}>()

const videoElement = ref<HTMLVideoElement | null>(null)
const hls = ref<Hls | null>(null)

const isPlaying = ref(false)
const isMuted = ref(false)
const volume = ref(0.8)
const currentTime = ref(0)
const duration = ref(0)
const playbackRate = ref(1)
const isLoading = ref(false)
const hasError = ref(false)
const errorMessage = ref('')
const showControls = ref(props.controls)
const bufferPercent = ref(0)

const progressPercent = computed(() => {
  if (duration.value === 0) return 0
  return (currentTime.value / duration.value) * 100
})

function formatTime(seconds: number): string {
  const mins = Math.floor(seconds / 60)
  const secs = Math.floor(seconds % 60)
  return `${mins.toString().padStart(2, '0')}:${secs.toString().padStart(2, '0')}`
}

function initHls() {
  if (!videoElement.value) return

  // H.265/HEVC 能力检测：hls.js 支持 HEVC，但需要浏览器 MSE 支持 hvc1 codec
  if (props.videoCodec === 'H265') {
    const hevcSupported =
      videoElement.value.canPlayType('video/mp4; codecs="hvc1.1.6.L93.B0"') !== ''
    if (!hevcSupported) {
      logger.warn(
        '[HLS] H.265/HEVC 检测到，但当前浏览器 MSE 可能不支持 HEVC 硬解，播放可能失败',
      )
    } else {
      logger.info('[HLS] H.265/HEVC 播放，浏览器支持 HEVC 解码')
    }
  }

  if (Hls.isSupported()) {
    hls.value = new Hls({
      enableWorker: true,
      // 低延迟模式加速首帧起播（原 lowInitialPlaylist 非 hls.js 合法配置项，已移除）
      lowLatencyMode: true,
      autoStartLoad: true,
      enableSoftwareAES: true,
    })

    hls.value.loadSource(props.src)
    hls.value.attachMedia(videoElement.value)

    hls.value.on(Hls.Events.MANIFEST_PARSED, () => {
      isLoading.value = false
      if (props.autoplay) {
        videoElement.value?.play()
      }
    })

    hls.value.on(Hls.Events.FRAG_LOADING, () => {
      isLoading.value = true
    })

    hls.value.on(Hls.Events.FRAG_LOADED, () => {
      isLoading.value = false
    })

    hls.value.on(Hls.Events.ERROR, (_event, data) => {
      console.error('HLS error:', data)
      if (data.fatal) {
        switch (data.type) {
          case Hls.ErrorTypes.NETWORK_ERROR:
            errorMessage.value = '网络错误，正在重试...'
            hls.value?.startLoad()
            break
          case Hls.ErrorTypes.MEDIA_ERROR:
            errorMessage.value = '媒体解码错误'
            hasError.value = true
            break
          default:
            errorMessage.value = '播放错误'
            hasError.value = true
            break
        }
      }
    })
  } else if (videoElement.value.canPlayType('application/vnd.apple.mpegurl')) {
    videoElement.value.src = props.src
    videoElement.value.addEventListener('loadedmetadata', () => {
      isLoading.value = false
      if (props.autoplay) {
        videoElement.value?.play()
      }
    })
  } else {
    errorMessage.value = '浏览器不支持HLS播放'
    hasError.value = true
  }
}

function togglePlay() {
  if (!videoElement.value) return
  if (isPlaying.value) {
    videoElement.value.pause()
  } else {
    videoElement.value.play()
  }
}

function stop() {
  if (!videoElement.value) return
  videoElement.value.pause()
  videoElement.value.currentTime = 0
}

function seek(e: MouseEvent) {
  if (!videoElement.value) return
  const target = e.currentTarget as HTMLElement
  const rect = target.getBoundingClientRect()
  const percent = (e.clientX - rect.left) / rect.width
  videoElement.value.currentTime = percent * duration.value
}

function toggleMute() {
  if (!videoElement.value) return
  isMuted.value = !isMuted.value
  videoElement.value.muted = isMuted.value
}

function onVolumeChange(e: Event) {
  if (!videoElement.value) return
  const target = e.target as HTMLInputElement
  volume.value = parseFloat(target.value)
  videoElement.value.volume = volume.value
  isMuted.value = volume.value === 0
}

function onSpeedChange(e: Event) {
  if (!videoElement.value) return
  const target = e.target as HTMLSelectElement
  playbackRate.value = parseFloat(target.value)
  videoElement.value.playbackRate = playbackRate.value
}

function onTimeUpdate() {
  if (!videoElement.value) return
  currentTime.value = videoElement.value.currentTime

  const buffered = videoElement.value.buffered
  if (buffered.length > 0) {
    const bufferedEnd = buffered.end(buffered.length - 1)
    bufferPercent.value = (bufferedEnd / duration.value) * 100
  }

  emit('timeupdate', currentTime.value)
}

function onLoadedMetadata() {
  if (!videoElement.value) return
  duration.value = videoElement.value.duration
  emit('loadedmetadata', duration.value)
}

function onPlay() {
  isPlaying.value = true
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
  emit('error', new Error('Video playback error'))
}

function retry() {
  hasError.value = false
  errorMessage.value = ''
  isLoading.value = true
  if (hls.value) {
    hls.value.destroy()
  }
  initHls()
}

function destroyHls() {
  if (hls.value) {
    hls.value.destroy()
    hls.value = null
  }
}

watch(
  () => props.src,
  (newSrc) => {
    if (newSrc) {
      destroyHls()
      isLoading.value = true
      hasError.value = false
      nextTick(() => {
        initHls()
      })
    }
  },
)

onMounted(() => {
  if (props.src) {
    isLoading.value = true
    nextTick(() => {
      initHls()
    })
  }
})

onUnmounted(() => {
  destroyHls()
})

defineExpose({
  play: () => videoElement.value?.play(),
  pause: () => videoElement.value?.pause(),
  stop,
  seek: (time: number) => {
    if (videoElement.value) {
      videoElement.value.currentTime = time
    }
  },
  getCurrentTime: () => currentTime.value,
  getDuration: () => duration.value,
  isPlaying: () => isPlaying.value,
})
</script>

<style scoped>
.hls-player-container {
  position: relative;
  width: 100%;
  height: 100%;
  background: #000;
  overflow: hidden;
}

.hls-video {
  width: 100%;
  height: 100%;
  object-fit: contain;
}

.hls-controls {
  position: absolute;
  bottom: 0;
  left: 0;
  right: 0;
  background: linear-gradient(to top, rgba(0, 0, 0, 0.9), rgba(0, 0, 0, 0.3));
  padding: 12px;
  transition: opacity 0.3s;
}

.hls-controls.hidden {
  opacity: 0;
  pointer-events: none;
}

.progress-bar {
  position: relative;
  height: 6px;
  background: rgba(255, 255, 255, 0.2);
  border-radius: 3px;
  cursor: pointer;
  margin-bottom: 10px;
}

.progress-fill {
  position: absolute;
  left: 0;
  top: 0;
  height: 100%;
  background: #409eff;
  border-radius: 3px;
  z-index: 2;
}

.progress-buffer {
  position: absolute;
  left: 0;
  top: 0;
  height: 100%;
  background: rgba(255, 255, 255, 0.4);
  border-radius: 3px;
  z-index: 1;
}

.progress-handle {
  position: absolute;
  top: 50%;
  width: 14px;
  height: 14px;
  background: #fff;
  border-radius: 50%;
  transform: translate(-50%, -50%);
  z-index: 3;
  opacity: 0;
  transition: opacity 0.2s;
}

.progress-bar:hover .progress-handle {
  opacity: 1;
}

.controls-bar {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.time-display {
  color: #fff;
  font-size: 12px;
  font-family: monospace;
}

.time-separator {
  margin: 0 4px;
  color: rgba(255, 255, 255, 0.6);
}

.control-buttons {
  display: flex;
  align-items: center;
  gap: 12px;
}

.control-btn {
  background: none;
  border: none;
  color: #fff;
  cursor: pointer;
  padding: 4px;
  transition: color 0.2s;
}

.control-btn:hover {
  color: #409eff;
}

.control-btn svg {
  width: 20px;
  height: 20px;
}

.volume-control {
  display: flex;
  align-items: center;
  gap: 6px;
}

.volume-slider {
  width: 60px;
  height: 4px;
  -webkit-appearance: none;
  appearance: none;
  background: rgba(255, 255, 255, 0.3);
  border-radius: 2px;
  cursor: pointer;
}

.volume-slider::-webkit-slider-thumb {
  -webkit-appearance: none;
  appearance: none;
  width: 12px;
  height: 12px;
  background: #fff;
  border-radius: 50%;
  cursor: pointer;
}

.speed-control {
  margin-left: 8px;
}

.speed-select {
  background: rgba(255, 255, 255, 0.2);
  border: 1px solid rgba(255, 255, 255, 0.3);
  color: #fff;
  padding: 4px 8px;
  border-radius: 4px;
  font-size: 12px;
  cursor: pointer;
}

.speed-select option {
  background: #333;
  color: #fff;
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
  width: 40px;
  height: 40px;
  border: 4px solid rgba(255, 255, 255, 0.3);
  border-top-color: #409eff;
  border-radius: 50%;
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.loading-text {
  color: #fff;
  margin-top: 12px;
  font-size: 14px;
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
  font-size: 16px;
  margin-bottom: 16px;
}

.retry-btn {
  background: #409eff;
  color: #fff;
  border: none;
  padding: 8px 24px;
  border-radius: 4px;
  cursor: pointer;
  font-size: 14px;
  transition: background 0.2s;
}

.retry-btn:hover {
  background: #66b1ff;
}
</style>
