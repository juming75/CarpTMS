#!/usr/bin/env node
/**
 * analyze_channels.mjs — 逐帧检查所有 RAW-DUMP 文件，按通道(ch data[5])分组，
 * 统计每通道的 body 首字节模式、熵特征、是否含 start code / AVCC 长度前缀。
 */
import fs from 'node:fs'
import path from 'node:path'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

function entropy(bytes) {
  const freq = new Array(256).fill(0)
  for (const b of bytes) freq[b]++
  let e = 0
  const n = bytes.length
  for (const c of freq) { if (c > 0) { const p = c / n; e -= p * Math.log2(p) } }
  return e
}

const ch = {}

for (const f of files) {
  const data = fs.readFileSync(path.join(DIR, f))
  if (data.length < 30) continue
  const chId = data[5]
  const c = ch[chId] || (ch[chId] = { frames: 0, headerLen: {}, bodyFirstByte: {}, hasStartCode: 0, avcc: 0, entropy: [], samples: [], bodyLen: {} })
  c.frames++
  const bodyLen = (data[28] << 8) | data[29]
  c.bodyLen[bodyLen] = (c.bodyLen[bodyLen] || 0) + 1
  const body = data.subarray(30, Math.min(30 + bodyLen, data.length))
  if (body.length === 0) continue
  c.bodyFirstByte[body[0]] = (c.bodyFirstByte[body[0]] || 0) + 1
  // start code 检测
  if (body[0] === 0 && body[1] === 0 && (body[2] === 1 || (body[2] === 0 && body[3] === 1))) c.hasStartCode++
  // AVCC 长度前缀检测（4字节长度，值 = 后续 NAL 长度合理范围）
  const avLen = (body[0] << 24) | (body[1] << 16) | (body[2] << 8) | body[3]
  if (avLen > 10 && avLen < body.length && body[4] && (body[4] & 0x1f) <= 23) c.avcc++
  // 熵抽样
  if (c.entropy.length < 20) c.entropy.push(Number(entropy(body.subarray(0, Math.min(64, body.length))).toFixed(2)))
  if (c.samples.length < 3) {
    c.samples.push({
      file: f, len: data.length, bodyLen,
      head: body.subarray(0, Math.min(16, body.length)).toString('hex'),
    })
  }
}

// 输出
const out = {}
for (const [k, v] of Object.entries(ch)) {
  const bodyLenDist = Object.entries(v.bodyLen).sort((a, b) => b[1] - a[1]).slice(0, 5)
  const firstByteDist = Object.entries(v.bodyFirstByte).sort((a, b) => b[1] - a[1]).slice(0, 8)
  out[`ch${k}`] = {
    frames: v.frames,
    hasStartCode: v.hasStartCode,
    avccPrefix: v.avcc,
    entropyRange: v.entropy.length ? `${Math.min(...v.entropy)} ~ ${Math.max(...v.entropy)} (bits/byte)` : 'n/a',
    topBodyLen: bodyLenDist,
    topFirstByte: firstByteDist,
    samples: v.samples,
  }
}
console.log('[CH] ============ 各通道 body 特征 ============')
console.log(JSON.stringify(out, null, 2))
fs.writeFileSync('scripts/port_raw/channel_features.json', JSON.stringify(out, null, 2))
