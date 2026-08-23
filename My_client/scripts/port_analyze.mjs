#!/usr/bin/env node
/**
 * port_analyze.mjs — 直接抓取 8988 端口原始 UDP 数据（与后端共享绑定），
 * 解析 JT1078 帧头并统计格式分布，用于对比"端口原始数据" vs "后端处理后数据"。
 *
 * 用法: node scripts/port_analyze.mjs [时长秒] [输出文件]
 */
import dgram from 'node:dgram'
import fs from 'node:fs'

const DURATION = Number(process.argv[2] || 12)
const OUT = process.argv[3] || 'scripts/port_raw_stats.json'

const sock = dgram.createSocket({ type: 'udp4', reuseAddr: true })
let totalBytes = 0
let totalPkts = 0
let parsedFrames = 0
const byType = { 0: 0, 1: 0, 2: 0, 3: 0, 4: 0, other: 0 }
const byHeaderLen = {}
const bySim = {}
const byChannel = {}
const bodyFormat = { h264: 0, h265: 0, g711a: 0, g711u: 0, aac: 0, unknown: 0 }
const samples = []
const nalTypes = {}

const MAGIC = [0x30, 0x31, 0x63, 0x64]

function bcdToString(b) {
  let s = ''
  for (const x of b) {
    const hi = (x >> 4) & 0x0f
    const lo = x & 0x0f
    if (hi <= 9) s += hi
    if (lo <= 9) s += lo
  }
  return s
}

/** 嗅探 JT1078 数据体内容格式 */
function sniffBody(body) {
  if (!body || body.length === 0) return 'empty'
  // H.264 NAL 头: 00 00 00 01 / 00 00 01 + forbidden_zero_bit + nal_ref_idc + type(0-31)
  const n = body.length
  // 找 start code
  let sc = -1
  for (let i = 0; i + 3 < n; i++) {
    if (body[i] === 0 && body[i + 1] === 0) {
      if (i + 3 < n && body[i + 2] === 1) { sc = i; break }
      if (i + 4 < n && body[i + 2] === 0 && body[i + 3] === 1) { sc = i; break }
    }
  }
  if (sc >= 0) {
    let nalIdx = sc
    while (nalIdx + 3 < n && body[nalIdx] === 0 && body[nalIdx + 1] === 0) nalIdx++
    if (nalIdx < n && body[nalIdx] === 1) nalIdx++
    if (nalIdx < n) {
      const type = body[nalIdx] & 0x1f
      if (type >= 0 && type <= 23) return 'h264'
      if (type >= 32 && type <= 34) return 'h265'
      return 'nalu?' + type
    }
  }
  // G.711 A-law: 8kHz, 高4位通常 0xD5/0x55/0x85 等非规律；AAC ADTS: 0xFF F1/F9
  let adtsCount = 0
  let g711aCount = 0
  let g711uCount = 0
  for (let i = 0; i + 6 < n && i < 32; i += 7) {
    if (body[i] === 0xff && (body[i + 1] & 0xf0) === 0xf0) adtsCount++
    else if (body[i] & 0x80 && ((body[i] >> 4) & 0x0f) >= 0xd) g711aCount++
  }
  if (adtsCount >= 1) return 'aac'
  if (g711aCount >= 2) return 'g711a'
  return 'unknown'
}

sock.on('message', (msg, rinfo) => {
  totalPkts++
  totalBytes += msg.length
  // 尝试解析 JT1078 帧头
  if (msg.length < 18) return
  if (msg[0] !== MAGIC[0] || msg[1] !== MAGIC[1] || msg[2] !== MAGIC[2] || msg[3] !== MAGIC[3]) return
  const b4 = msg[4]
  const isStd = (b4 & 0x81) === 0x81 && (b4 & 0xc0) === 0x80 && (b4 & 0x10) === 0 && (b4 & 0x0f) === 1
  let dataType = -1
  let headerLen = 0
  let sim = ''
  let ch = -1
  let body = null
  if (isStd) {
    dataType = msg[15] >> 4
    const sub = msg[15] & 0x0f
    sim = bcdToString(msg.slice(8, 14))
    ch = msg[14]
    if (dataType === 4) headerLen = 18
    else if (dataType === 3) headerLen = 26
    else headerLen = 30
    if (dataType > 4) { byType.other++; return }
    const bodyLen = (msg[headerLen - 2] << 8) | msg[headerLen - 1]
    body = msg.subarray(headerLen, headerLen + Math.min(bodyLen, msg.length - headerLen))
  } else {
    // 厂商 20B 变体: 帧头标识 + 1B数据类型 + 1B通道 + 6B SIM + 4B时间 + 2B间隔 + 4B间隔 + 2B保留
    // offset: 4=类型, 5=通道, 6-11=SIM, 12-13=?, 14-15=lastI, 16-17=lastFrame, 18-19=reserved
    dataType = msg[4] & 0x0f
    ch = msg[5]
    sim = bcdToString(msg.slice(6, 12))
    headerLen = 20
    body = msg.subarray(20)
  }
  parsedFrames++
  byType[dataType] = (byType[dataType] || 0) + 1
  byHeaderLen[headerLen] = (byHeaderLen[headerLen] || 0) + 1
  const simKey = sim || '?'
  bySim[simKey] = (bySim[simKey] || 0) + 1
  const chKey = String(ch)
  byChannel[chKey] = (byChannel[chKey] || 0) + 1
  const fmt = sniffBody(body)
  bodyFormat[fmt] = (bodyFormat[fmt] || 0) + 1
  if (body && body.length > 2) {
    // NAL 类型分布
    let i = 0
    while (i + 3 < body.length) {
      if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) { i += 3 }
      else if (i + 3 < body.length && body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) { i += 4 }
      else { i++; continue }
      if (i < body.length) {
        const t = body[i] & 0x1f
        nalTypes[t] = (nalTypes[t] || 0) + 1
      }
      break // 只嗅探第一个 NAL
    }
  }
  if (samples.length < 5) {
    samples.push({
      src: `${rinfo.address}:${rinfo.port}`,
      len: msg.length,
      headerLen,
      std: isStd,
      dataType,
      sim,
      ch,
      first16: msg.subarray(0, 16).toString('hex'),
    })
  }
})

sock.on('error', (e) => {
  console.error('[PORT] socket error:', e.message)
})

sock.bind(8988, () => {
  console.log(`[PORT] 已共享绑定 UDP 8988，抓取 ${DURATION}s...`)
})

setTimeout(() => {
  try { sock.close() } catch {}
  const stat = {
    duration_sec: DURATION,
    total_packets: totalPkts,
    total_bytes: totalBytes,
    parsed_frames: parsedFrames,
    parse_rate: totalPkts ? (parsedFrames / totalPkts * 100).toFixed(2) + '%' : 'n/a',
    by_type: byType,
    by_header_len: byHeaderLen,
    by_sim: bySim,
    by_channel: byChannel,
    body_format: bodyFormat,
    first_nal_types: nalTypes,
    samples,
  }
  console.log('[PORT] 统计结果:', JSON.stringify(stat, null, 2))
  fs.writeFileSync(OUT, JSON.stringify(stat, null, 2))
  console.log(`[PORT] 已写入 ${OUT}`)
  process.exit(0)
}, DURATION * 1000)
