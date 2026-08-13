/**
 * VideoCenter 视频流辅助模块（巨型文件治理第二轮拆分）
 *
 * 从 VideoCenter.vue 剥离的纯逻辑：
 * - VideoSlot 槽位类型与空槽位工厂
 * - detectDeviceChannel：基于 quality-stats 探测终端实际推流通道
 * - rewritePlayUrl：将后端返回的播放 URL 主机替换为当前页面主机
 * - appendWsToken：为 WebSocket URL 附加鉴权 token
 */
import { videoApi } from '@/api'
import type FlvPlayer from '@/components/FlvPlayer.vue'
import type { VideoDeviceInfo } from '@/utils/videoDeviceTree'
import { type VideoPlayerHandle, type VideoCodec } from '@/utils/h264Player'
import { vlog, vwarn } from '@/utils/videoDebug'

/** 播放协议类型 */
export type PlayProtocol = 'flv' | 'hls' | 'websocket'

// ====== 视频槽位 ======
export interface VideoSlot {
  device: VideoDeviceInfo | null
  /** 流标识（历史回放等场景直接赋值；WebSocket 链路经 connectWebSocketStream 参数传递） */
  streamId?: string
  channel?: number
  streamActive: boolean
  connecting: boolean
  signalLost: boolean
  muted: boolean
  fps: number
  isRecording: boolean
  isHls: boolean
  isFlv: boolean
  hasAlarm: boolean
  alarmCount: number
  streamUrl: string | null
  videoUrl: string | null
  ws: WebSocket | null
  xhr: XMLHttpRequest | null
  videoEl: HTMLVideoElement | null
  flvOffset: number | null
  flvPlayerRef: InstanceType<typeof FlvPlayer> | null
  player?: VideoPlayerHandle | null
  /** 视频编码类型：H264（默认）/ H265 / AV1，由后端 play API 返回的 video_codec 决定 */
  videoCodec?: VideoCodec
  /** [黑屏诊断] 后端 stats 端点返回：ok|no_frames|waiting_keyframe|stream_stalled */
  diagnosis?: string
  diagnosisFps?: number
  diagnosisFrames?: number
  diagnosisKeyframes?: number
}

/** 创建一个空视频槽位 */
export function createEmptySlot(): VideoSlot {
  return {
    device: null,
    channel: undefined,
    streamActive: false,
    connecting: false,
    signalLost: false,
    muted: true,
    fps: 0,
    isRecording: false,
    isHls: false,
    isFlv: false,
    hasAlarm: false,
    alarmCount: 0,
    streamUrl: null,
    videoUrl: null,
    ws: null,
    xhr: null,
    videoEl: null,
    flvOffset: null,
    flvPlayerRef: null,
    videoCodec: 'H264',
    diagnosis: undefined,
    diagnosisFps: undefined,
    diagnosisFrames: undefined,
    diagnosisKeyframes: undefined,
  }
}

/**
 * 探测设备实际推流通道号。
 *
 * [P0 最高优先级] 查询 quality-stats，找到终端实际推流的通道。
 * 终端可能推流到任意通道（ch1-ch8），必须通过 quality-stats 确认实际活跃通道，
 * 否则 playStream 默认 channel=1 会订阅到没有推流的通道 → 黑屏。
 */
export async function detectDeviceChannel(device: VideoDeviceInfo): Promise<number> {
  // 获取设备号（用于查询quality-stats）
  const deviceNo = device.deviceNo || device.deviceId || String(device.id)
  vlog('[VIDEO DEBUG] detectDeviceChannel for device:', deviceNo)

  // [P0修复] 归一化设备号：去除前导零，确保与stream_id格式一致
  // stream_id格式：{normalized_phone}_ch{channel}，phone已去除前导零
  const normalizedDeviceNo = deviceNo.replace(/^0+/, '')
  vlog('[VIDEO DEBUG] Normalized deviceNo:', normalizedDeviceNo)

  try {
    // [P0修复] axios拦截器已将响应 {code, data, message} 解包为纯 data，
    // 所以 qualityStats 就是流数据本身，不需要再取 .data
    const qualityStats = (await videoApi.getQualityStats()) as Record<string, unknown>
    const data = qualityStats && typeof qualityStats === 'object' && !Array.isArray(qualityStats)
      ? (Object.keys(qualityStats).length > 0 ? qualityStats : undefined)
      : undefined
    if (data) {
      const activeChannels: number[] = []
      // [P0修复] 遍历所有流，找到匹配当前设备的流
      // 设备匹配逻辑：流ID中包含归一化后的deviceNo
      for (const [streamId, stats] of Object.entries(data)) {
        const channelMatch = streamId.match(/_ch(\d+)$/)
        if (channelMatch) {
          const ch = parseInt(channelMatch[1], 10)
          const stat = stats as Record<string, unknown>
          if (stat.quality_score !== undefined || stat.avg_latency_ms !== undefined) {
            // 检查流ID是否匹配当前设备（使用归一化后的设备号）
            // 流ID格式：{phone}_ch{channel}，phone已去除前导零
            if (
              streamId.startsWith(normalizedDeviceNo + '_') ||
              streamId.startsWith(normalizedDeviceNo + '-')
            ) {
              activeChannels.push(ch)
            }
          }
        }
      }
      if (activeChannels.length > 0) {
        activeChannels.sort((a, b) => a - b)
        const selectedChannel = activeChannels[0]
        vlog(
          '[VIDEO DEBUG] quality-stats found active channels:',
          activeChannels,
          'selecting:',
          selectedChannel,
        )
        return selectedChannel
      }

      // [P0修复] 如果deviceNo是数字（vehicle_id），但匹配不到流ID，
      // 说明流ID中的phone是sim_card_no，不是vehicle_id
      // 此时遍历所有活跃流，找到第一个有数据的通道
      if (deviceNo.match(/^\d+$/)) {
        vlog(
          '[VIDEO DEBUG] deviceNo is numeric but no match found, searching all active streams...',
        )
        const allActiveChannels: number[] = []
        for (const [streamId, stats] of Object.entries(data)) {
          const channelMatch = streamId.match(/_ch(\d+)$/)
          if (channelMatch) {
            const ch = parseInt(channelMatch[1], 10)
            const stat = stats as Record<string, unknown>
            if (stat.quality_score !== undefined || stat.avg_latency_ms !== undefined) {
              allActiveChannels.push(ch)
            }
          }
        }
        if (allActiveChannels.length > 0) {
          allActiveChannels.sort((a, b) => a - b)
          const selectedChannel = allActiveChannels[0]
          vlog(
            '[VIDEO DEBUG] Found active channels from all streams:',
            allActiveChannels,
            'selecting:',
            selectedChannel,
          )
          return selectedChannel
        }
      }

      vlog('[VIDEO DEBUG] quality-stats: no active channels found for device:', deviceNo)
    }
  } catch (e) {
    vwarn('[VIDEO DEBUG] Failed to get quality stats:', e)
  }

  // [降级] quality-stats 无数据时，使用设备配置的通道号
  const rawChannel = device.channel
  const numericChannel =
    typeof rawChannel === 'number'
      ? rawChannel
      : typeof rawChannel === 'object' && rawChannel !== null
        ? Number(rawChannel.channel || 1)
        : Number(rawChannel || 1)
  if (numericChannel > 0) {
    vlog('[VIDEO DEBUG] Fallback to device.channel:', numericChannel)
    return numericChannel
  }

  // 默认使用通道 1
  return 1
}

/**
 * 替换播放 URL 中的主机地址为当前页面地址（支持所有IP地址和域名），
 * 并按协议类型选择正确的协议前缀。解析失败时原样返回。
 */
export function rewritePlayUrl(playUrl: string, protocol: PlayProtocol): string {
  try {
    const urlObj = new URL(playUrl)
    let newProtocol: string
    if (protocol === 'websocket') {
      newProtocol = playUrl.startsWith('wss') ? 'wss:' : 'ws:'
    } else {
      newProtocol = playUrl.startsWith('https') ? 'https:' : 'http:'
    }
    return `${newProtocol}//${window.location.host}${urlObj.pathname}${urlObj.search}`
  } catch (e) {
    vwarn('[VIDEO DEBUG] URL parsing failed:', e)
    return playUrl
  }
}

/** 为 WebSocket URL 附加鉴权 token（已带 token 则不重复附加） */
export function appendWsToken(url: string, token: string): string {
  if (!token || url.includes('?token=')) return url
  return url + (url.includes('?') ? '&' : '?') + `token=${encodeURIComponent(token)}`
}
