#!/usr/bin/env node
/**
 * ch134_probe.mjs — 探测 ch134 帧的真实帧头结构，并分析 body 是否为 G711 音频
 */
import fs from 'node:fs'
import path from 'node:path'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

// 收集 ch134 帧
const ch134 = []
for (const f of files) {
  const data = fs.readFileSync(path.join(DIR, f))
  if (data.length < 17) continue
  if (data[5] !== 134) continue
  ch134.push(data)
  if (ch134.length >= 10) break
}
console.log(`ch134 样本数: ${ch134.length}`)

// 尝试不同帧头长度，找 bodyLen 匹配
for (let si = 0; si < Math.min(3, ch134.length); si++) {
  const d = ch134[si]
  console.log(`\n样本${si}: len=${d.length}`)
  console.log(`完整hex: ${d.toString('hex')}`)
  for (const h of [17, 18, 20, 26, 30]) {
    if (d.length < h) continue
    const bodyLen = (d[h - 2] << 8) | d[h - 1]
    const match = h + bodyLen === d.length
    console.log(`  h=${h}: bodyLen字段@[${h - 2}-${h - 1}]=${bodyLen} ${match ? '★MATCH' : ''}`)
  }
}

// G711A 检测（A-law 特征：高4位 0xD0-0xDF 常见，静音 0x55/0xD5）
function g711aScore(body) {
  let score = 0
  for (let i = 0; i < Math.min(body.length, 256); i++) {
    const b = body[i]
    const hi = (b >> 4) & 0x0f
    if (hi === 0xd || hi === 0x9 || hi === 0x5 || hi === 0x1) score++
  }
  return (score / Math.min(body.length, 256)).toFixed(2)
}
// G711U 检测（u-law 特征：高4位 0xF0-0x7F 常见）
function g711uScore(body) {
  let score = 0
  for (let i = 0; i < Math.min(body.length, 256); i++) {
    const b = body[i]
    const hi = (b >> 4) & 0x0f
    if (hi === 0xf || hi === 0x7 || hi === 0xe || hi === 0x6) score++
  }
  return (score / Math.min(body.length, 256)).toFixed(2)
}

const d = ch134[0]
// 假设 h=20（厂商通用），body 从 20 开始
for (const h of [17, 18, 20, 26, 30]) {
  if (d.length <= h) continue
  const body = d.subarray(h, d.length)
  console.log(`\nh=${h} 假设: body[0..16]=${body.subarray(0, 16).toString('hex')} g711A分数=${g711aScore(body)} g711U分数=${g711uScore(body)}`)
}
