/**
 * AAC 音频解码器
 *
 * 使用 Web Audio API 的 decodeAudioData() 解码 AAC（ADTS 封装）。
 * 与 G711Decoder 并存：JT1078 默认 G.711，部分终端支持 AAC。
 *
 * 注意：decodeAudioData() 需要完整的 ADTS 帧（含 7 字节头），
 * 调用方应保证喂入的是完整 AAC 帧。
 */

/** ADTS 头解析结果 */
export interface AdtsHeader {
  /** 0=Main, 1=LC, 2=SSR, 3=LTP */
  profile: number
  /** 采样率索引：0=96000, 1=88200, 2=64000, 3=48000, 4=44100, 5=32000, 6=24000, 7=22050, 8=16000, 9=12000, 10=11025, 11=8000 */
  samplingFreqIndex: number
  /** 声道配置 */
  channelConfig: number
  /** 完整帧长度（含 ADTS 头） */
  frameLength: number
}

/** ADTS 采样率索引 → 采样率映射表 */
export const AAC_SAMPLE_RATES = [
  96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
]

/**
 * 解析 ADTS 头（7 字节）。
 * 返回 null 表示不是合法 ADTS 帧。
 */
export function parseAdtsHeader(data: Uint8Array): AdtsHeader | null {
  if (data.length < 7) return null
  // 同步字：12 bit 全 1（0xFFF）
  if (data[0] !== 0xff || (data[1] & 0xf0) !== 0xf0) return null

  const profile = (data[2] >> 6) & 0x03
  const samplingFreqIndex = (data[2] >> 2) & 0x0f
  const channelConfig = ((data[2] & 0x01) << 2) | ((data[3] >> 6) & 0x03)
  const frameLength =
    ((data[3] & 0x03) << 11) | (data[4] << 3) | ((data[5] >> 5) & 0x07)

  return { profile, samplingFreqIndex, channelConfig, frameLength }
}

/**
 * AAC 解码器：基于 Web Audio API 的 decodeAudioData()。
 *
 * 使用方法：
 *   const aac = new AacDecoder(audioContext, gainNode)
 *   const buf = await aac.decode(aacFrameArrayBuffer)
 *   if (buf) aac.play(buf, 0)
 *
 * 与 G711Decoder 不同，AAC 解码依赖浏览器原生 AAC 解码能力
 * （decodeAudioData 内部走平台 AAC 解码器），无需手写解码表。
 */
export class AacDecoder {
  private audioContext: AudioContext | null
  private gainNode: GainNode | null

  constructor(audioContext: AudioContext, gainNode: GainNode) {
    this.audioContext = audioContext
    this.gainNode = gainNode
  }

  /**
   * 解码 AAC 帧（含 ADTS 头），返回 AudioBuffer。
   * 解码失败返回 null（不抛出，避免上层未 catch 导致崩溃）。
   */
  async decode(aacData: ArrayBuffer): Promise<AudioBuffer | null> {
    if (!this.audioContext) return null
    try {
      // decodeAudioData 会复制输入数据，无需额外拷贝
      return await this.audioContext.decodeAudioData(aacData)
    } catch (e) {
      console.warn('[AAC] decodeAudioData failed:', e)
      return null
    }
  }

  /** 播放 AudioBuffer（timestamp 参数保留供未来 A/V 同步使用） */
  play(buffer: AudioBuffer, _timestamp: number) {
    if (!this.audioContext || !this.gainNode) return
    const source = this.audioContext.createBufferSource()
    source.buffer = buffer
    source.connect(this.gainNode)
    try {
      source.start()
    } catch (e) {
      console.warn('[AAC] source.start failed:', e)
    }
  }
}
