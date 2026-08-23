#!/usr/bin/env node
/**
 * parse_raw_detail.mjs — 深度解析端口 RAW-DUMP 帧：
 * - 帧头布局字段（magic/类型/通道/SIM/时间/间隔/bodyLen）
 * - body 内 NAL 组合（SPS/PPS/IDR/P/B/AUD/SEI）
 * - 按通道分组统计
 */
import fs from 'node:fs'
import path from 'node:path'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

const NAL_NAMES = { 1: 'P', 5: 'IDR', 6: 'SEI', 7: 'SPS', 8: 'PPS', 9: 'AUD', 20: 'AUD?', 32: 'VPS', 33: 'SPS(h265)', 34: 'PPS(h265)' }

function bcdToString(b) {
  let s = ''
  for (const x of b) {
    const hi = (x >> 4) & 0x0f, lo = x & 0x0f
    if (hi <= 9) s += hi
    if (lo <= 9) s += lo
  }
  return s
}

/** 解析帧内所有 NAL（Annex-B），返回类型列表 */
function extractNals(body) {
  const nals = []
  let i = 0
  const n = body.length
  while (i + 3 < n) {
    if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) i += 3
    else if (i + 3 < n && body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) i += 4
    else { i++; continue }
    if (i < n) {
      const t = body[i] & 0x1f
      nals.push(t)
    }
  }
  return nals
}

const perChannel = {}
let parsed = 0, unparsed = 0
const combos = {}

for (const f of files) {
  const data = fs.readFileSync(path.join(DIR, f))
  if (data.length < 30) { unparsed++; continue }

  // 厂商 30B 帧头：bodyLen 在 data[28-29]
  const bodyLen = (data[28] << 8) | data[29]
  if (bodyLen === 0 || bodyLen > 200000) { unparsed++; continue }
  // 校验：帧头+body 应该≈文件长度（允许少量差异）
  if (Math.abs(30 + bodyLen - data.length) > 2) { unparsed++; continue }

  const dataType = data[4] & 0x0f
  const ch = data[5]
  const sim = bcdToString(data.slice(8, 14))
  const body = data.subarray(30, 30 + Math.min(bodyLen, data.length - 30))
  const nals = extractNals(body)
  const combo = nals.length ? nals.join(',') : '(none)'
  combos[combo] = (combos[combo] || 0) + 1

  const c = perChannel[ch] || (perChannel[ch] = {
    frames: 0, bytes: 0, bodyLen: 0, dataType: {}, nalCount: {}, combos: {},
    firstHeader: null,
  })
  c.frames++; c.bytes += data.length; c.bodyLen += bodyLen
  c.dataType[dataType] = (c.dataType[dataType] || 0) + 1
  for (const t of nals) c.nalCount[t] = (c.nalCount[t] || 0) + 1
  c.combos[combo] = (c.combos[combo] || 0) + 1
  if (!c.firstHeader) c.firstHeader = data.subarray(0, 30).toString('hex')
  parsed++
}

const out = { total_files: files.length, parsed, unparsed, combos, perChannel }
console.log('[RAW-DETAIL] ============ 端口原始数据深度分析 ============')
console.log(JSON.stringify(out, null, 2))
fs.writeFileSync('scripts/port_raw/detail_stats.json', JSON.stringify(out, null, 2))
