#!/usr/bin/env node
/**
 * header_field_stats.mjs — 统计端口原始帧头各字段分布，
 * 找出厂商帧头中真正区分"视频/音频/加密"的字段。
 */
import fs from 'node:fs'
import path from 'node:path'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

// 按 (channel) 统计 data[4]/data[14]/data[15]/bodyLen
const byCh = {}

for (const f of files) {
  const d = fs.readFileSync(path.join(DIR, f))
  if (d.length < 30) continue
  const ch = d[5]
  const c = byCh[ch] || (byCh[ch] = { frames: 0, d4: {}, d14: {}, d15: {}, bodyLen: {}, samples: [] })
  c.frames++
  c.d4[d[4]] = (c.d4[d[4]] || 0) + 1
  c.d14[d[14]] = (c.d14[d[14]] || 0) + 1
  c.d15[d[15]] = (c.d15[d[15]] || 0) + 1
  const bl = (d[28] << 8) | d[29]
  c.bodyLen[bl] = (c.bodyLen[bl] || 0) + 1
  if (c.samples.length < 2) c.samples.push({ f, hdr: d.subarray(0, 30).toString('hex') })
}

const out = {}
for (const [k, v] of Object.entries(byCh)) {
  out[`ch${k}`] = {
    frames: v.frames,
    data4: v.d4,
    data14: v.d14,
    data15: v.d15,
    topBodyLen: Object.entries(v.bodyLen).sort((a, b) => b[1] - a[1]).slice(0, 6),
    samples: v.samples,
  }
}
console.log(JSON.stringify(out, null, 2))
fs.writeFileSync('scripts/port_raw/header_fields.json', JSON.stringify(out, null, 2))
