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
import type { VideoDeviceInfo } from '@/utils/videoDeviceTree'
import { type VideoPlayerHandle, type VideoCodec } from '@/utils/h264Player'
import { vlog, vwarn } from '@/utils/videoDebug'

/** 播放协议类型（2026-08-22 架构收敛：统一 WebSocket + xiaoyu MSE fMP4 单路径） */
export type PlayProtocol = 'websocket'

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
  hasAlarm: boolean
  alarmCount: number
  streamUrl: string | null
  videoUrl: string | null
  ws: WebSocket | null
  xhr: XMLHttpRequest | null
  videoEl: HTMLVideoElement | null
  flvOffset: number | null
  player?: VideoPlayerHandle | null
  /** 视频编码类型：H264（默认）/ H265 / AV1，由后端 play API 返回的 video_codec 决定 */
  videoCodec?: VideoCodec
  /** [黑屏诊断] 后端 stats 端点返回：ok|no_frames|waiting_keyframe|stream_stalled */
  diagnosis?: string
  diagnosisFps?: number
  diagnosisFrames?: number
  diagnosisKeyframes?: number
  // ===== [视频调试] 收到数据的实时统计（由 webSocketStream 写入） =====
  /** 收到的视频帧总数 */
  rxFrames: number
  /** 收到的音频帧总数 */
  rxAudioFrames: number
  /** 收到的总字节数（视频+音频） */
  rxBytes: number
  /** 最近 1 秒接收帧率（滑动窗口） */
  rxFps: number
  /** 最近一帧的 NAL 类型/说明，如 "IDR"、"P"、"SPS"、"PPS"、"AUD"、"SEI"、"HEVC-Unknown" */
  lastNalType: string
  /** 最近一帧大小（字节） */
  lastFrameSize: number
  /** 环形日志缓冲（最多保留 MAX_DEBUG_LOGS 条，用于底部"视频调试"标签） */
  debugLogs: string[]
  /** [HTTP autoplay 修复] 浏览器阻止 autoplay 时显示可见的播放按钮 */
  needsUserPlay: boolean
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
    hasAlarm: false,
    alarmCount: 0,
    streamUrl: null,
    videoUrl: null,
    ws: null,
    xhr: null,
    videoEl: null,
    flvOffset: null,
    videoCodec: 'H264',
    diagnosis: undefined,
    diagnosisFps: undefined,
    diagnosisFrames: undefined,
    diagnosisKeyframes: undefined,
    rxFrames: 0,
    rxAudioFrames: 0,
    rxBytes: 0,
    rxFps: 0,
    lastNalType: '',
    lastFrameSize: 0,
    debugLogs: [],
    needsUserPlay: false,
  }
}

/** 调试日志最大保留条数（环形缓冲，防止内存膨胀） */
export const MAX_DEBUG_LOGS = 200

/** 追加一条视频调试日志（超出上限时移除最旧条目） */
export function pushDebugLog(slot: VideoSlot, msg: string): void {
  if (!slot.debugLogs) slot.debugLogs = []
  const ts = new Date().toTimeString().slice(0, 8)
  slot.debugLogs.push(`[${ts}] ${msg}`)
  if (slot.debugLogs.length > MAX_DEBUG_LOGS) {
    slot.debugLogs.splice(0, slot.debugLogs.length - MAX_DEBUG_LOGS)
  }
}

/** 从 H.264/H.265 NAL 首字节推断类型描述（用于调试面板展示） */
export function describeNalType(firstByte: number): string {
  const h264Type = firstByte & 0x1f
  switch (h264Type) {
    case 1: return 'P'
    case 5: return 'IDR'
    case 6: return 'SEI'
    case 7: return 'SPS'
    case 8: return 'PPS'
    case 9: return 'AUD'
    default: return `H264-T${h264Type}`
  }
}

/**
 * 探测设备实际推流通道号。
 *
 * [BUG修复] 最高优先级：用户明确勾选某个通道时（TreeNode.device.channel 有效），
 * **直接返回用户选择的通道号，绝不通过 quality-stats 覆盖**。
 *   - 用户选通道1 → 就订阅ch1
 *   - 用户选通道4（offline）→ 就订阅ch4（后端会下发0x9101尝试拉流，失败会有空闲提示）
 *   - 旧行为"统一探测一个全局活跃通道"会造成：选4个不同通道 → 全部被强制改成同一个ch2，4个窗口重复播放
 *
 * 只有在 device.channel 无效（undefined/null/<=0/对象污染）时，
 * 才降级用 quality-stats 探测实际活跃通道（避免默认=1订阅到空流）。
 */
export async function detectDeviceChannel(device: VideoDeviceInfo): Promise<number> {
  // Step 1: 优先使用用户在设备树中**明确勾选**的通道号
  let userChannel: number | null = null
  const rc = device.channel
  if (typeof rc === 'number' && rc > 0 && rc <= 128) {
    userChannel = rc
  } else if (typeof rc === 'object' && rc !== null) {
    // 历史兼容：VideoDeviceInfo.channel = { channel: n } 嵌套对象
    const n = Number((rc as { channel?: unknown }).channel)
    if (!isNaN(n) && n > 0 && n <= 128) userChannel = n
  } else if (typeof rc === 'string') {
    const n = parseInt(rc, 10)
    if (!isNaN(n) && n > 0 && n <= 128) userChannel = n
  }
  // deviceId 形如 "dev-66-ch4" 包含显式通道后缀时，也信任其中的通道号（比 quality-stats 更可靠）
  if (userChannel == null && device.deviceId) {
    const m = String(device.deviceId).match(/[_\-]ch(\d+)(?:[_\-]|$)/i)
    if (m) {
      const n = Number(m[1])
      if (!isNaN(n) && n > 0 && n <= 128) userChannel = n
    }
  }
  if (userChannel != null) {
    const deviceNo = device.deviceNo || device.deviceId || String(device.id)
    vlog('[VIDEO DEBUG] detectDeviceChannel → 使用用户勾选的通道', userChannel,
      '(deviceNo=' + deviceNo.replace(/^0+/, '') + ')')
    return userChannel
  }

  // 获取设备号（用于查询quality-stats，作为fallback方案）
  const deviceNo = device.deviceNo || device.deviceId || String(device.id)
  vlog('[VIDEO DEBUG] detectDeviceChannel device.channel无效 → fallback quality-stats, device:', deviceNo)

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
