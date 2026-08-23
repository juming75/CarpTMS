#!/usr/bin/env node
/**
 * parse_raw_dump.mjs — 解析端口 8988 RAW-DUMP 原始帧（完整 JT1078 帧：帧头+payload），
 * 统计"端口原始数据"格式分布，与 WS 处理后数据对比。
 */
import fs from 'node:fs'
import path from 'node:path'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

const stat = {
  files: files.length,
  total_bytes: 0,
  by_type: { 0: 0, 1: 0, 2: 0, 3: 0, 4: 0, other: 0 },
  by_header_len: {},
  by_sim: {},
  by_channel: {},
  body_format: { h264: 0, h265: 0, g711a: 0, g711u: 0, aac: 0, unknown: 0, empty: 0 },
  first_nal_types: {},
  header_probe: {},
  samples: [],
}

function bcdToString(b) {
  let s = ''
  for (const x of b) {
    const hi = (x >> 4) & 0x0f, lo = x & 0x0f
    if (hi <= 9) s += hi
    if (lo <= 9) s += lo
  }
  return s
}

function sniffBody(body) {
  if (!body || body.length === 0) return 'empty'
  const n = body.length
  let sc = -1
  for (let i = 0; i + 3 < n && i < 64; i++) {
    if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) { sc = i; break }
    if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) { sc = i; break }
  }
  if (sc >= 0) {
    let nalIdx = sc
    while (nalIdx + 2 < n && body[nalIdx] === 0 && body[nalIdx + 1] === 0) nalIdx++
    if (nalIdx < n && body[nalIdx] === 1) nalIdx++
    if (nalIdx < n) {
      const type = body[nalIdx] & 0x1f
      return type >= 0 && type <= 23 ? 'h264' : (type >= 32 && type <= 34 ? 'h265' : 'nalu?' + type)
    }
  }
  if (body[0] === 0xff && (body[1] & 0xf0) === 0xf0) return 'aac'
  let a = 0, u = 0
  for (let i = 0; i < n && i < 64; i += 2) {
    const b = body[i]
    if ((b >> 4) === 0xd || (b >> 4) === 0x9) a++
    else if ((b >> 4) === 0xf || (b >> 4) === 0x7) u++
  }
  if (a >= 8) return 'g711a'
  if (u >= 8) return 'g711u'
  return 'unknown'
}

for (const f of files) {
  const data = fs.readFileSync(path.join(DIR, f))
  stat.total_bytes += data.length
  if (data.length < 17) continue

  // 尝试候选帧头长度
  const candidates = [30, 26, 20, 18, 17]
  let parsed = null
  for (const h of candidates) {
    if (data.length < h) continue
    const bodyLen = (data[h - 2] << 8) | data[h - 1]
    if (bodyLen === 0 && h !== 17 && h !== 20) continue
    if (bodyLen > 200000) continue
    if (h + bodyLen !== data.length && h + bodyLen < data.length - 2 && h + bodyLen > data.length) continue
    const isStd = (data[4] & 0x80) !== 0 && (data[5] & 0x3f) === 0x11
    parsed = { h, bodyLen, isStd }
    break
  }
  if (!parsed) {
    stat.body_format['unknown'] = (stat.body_format['unknown'] || 0) + 1
    continue
  }
  const { h: headerLen, bodyLen, isStd } = parsed
  let dataType, sim, ch
  if (isStd) {
    dataType = data[15] >> 4
    ch = data[14]
    sim = bcdToString(data.slice(8, 14))
  } else {
    dataType = data[4] & 0x0f
    ch = data[5]
    sim = bcdToString(data.slice(8, 14))
  }
  const typeKey = dataType > 4 ? 'other' : String(dataType)
  stat.by_type[typeKey] = (stat.by_type[typeKey] || 0) + 1
  stat.by_header_len[headerLen] = (stat.by_header_len[headerLen] || 0) + 1
  const sk = sim || '?'
  stat.by_sim[sk] = (stat.by_sim[sk] || 0) + 1
  stat.by_channel[String(ch)] = (stat.by_channel[String(ch)] || 0) + 1
  stat.header_probe[`${isStd ? 'std' : 'vendor'}_${headerLen}`] = (stat.header_probe[`${isStd ? 'std' : 'vendor'}_${headerLen}`] || 0) + 1

  const body = data.subarray(headerLen, headerLen + Math.min(bodyLen, data.length - headerLen))
  const fmt = sniffBody(body)
  stat.body_format[fmt] = (stat.body_format[fmt] || 0) + 1
  if (body.length > 2) {
    let i = 0
    while (i + 3 < body.length) {
      if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) i += 3
      else if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) i += 4
      else { i++; continue }
      if (i < body.length) {
        const t = body[i] & 0x1f
        stat.first_nal_types[t] = (stat.first_nal_types[t] || 0) + 1
      }
      break
    }
  }
  if (stat.samples.length < 6) {
    stat.samples.push({
      file: f, len: data.length, headerLen, isStd, dataType, sim, ch, bodyLen,
      bodyFmt: fmt,
      first24: data.subarray(0, Math.min(24, data.length)).toString('hex'),
    })
  }
}

console.log('[RAW] ============ 端口原始数据（8988 RAW-DUMP）统计 ============')
console.log(JSON.stringify(stat, null, 2))
fs.writeFileSync('scripts/port_raw/parsed_stats.json', JSON.stringify(stat, null, 2))
