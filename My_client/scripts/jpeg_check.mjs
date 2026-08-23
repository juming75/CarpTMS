#!/usr/bin/env node
/**
 * jpeg_check.mjs — 检查 ch98/ch134 帧 body 是否为 JPEG/压缩数据
 */
import fs from 'node:fs'
import path from 'node:path'
import zlib from 'node:zlib'

const DIR = 'scripts/port_raw'
const files = fs.readdirSync(DIR).filter(f => f.startsWith('raw_') && f.endsWith('.bin'))

const targets = { 98: [], 134: [] }
for (const f of files) {
  const data = fs.readFileSync(path.join(DIR, f))
  if (data.length < 30) continue
  const ch = data[5]
  if (targets[ch] && targets[ch].length < 4) targets[ch].push(data)
}

for (const [ch, arr] of Object.entries(targets)) {
  console.log(`\n=== ch${ch}: ${arr.length} 个样本 ===`)
  for (let si = 0; si < arr.length; si++) {
    const data = arr[si]
    const bodyLen = (data[28] << 8) | data[29]
    const body = data.subarray(30, Math.min(30 + bodyLen, data.length))
    // JPEG 标记
    let ffd8 = 0, ffd9 = 0, ffdb = 0, ffc4 = 0, ffc0 = 0
    for (let i = 0; i < body.length - 1; i++) {
      if (body[i] === 0xff) {
        const n = body[i + 1]
        if (n === 0xd8) ffd8++
        else if (n === 0xd9) ffd9++
        else if (n === 0xdb) ffdb++
        else if (n === 0xc4) ffc4++
        else if (n === 0xc0) ffc0++
      }
    }
    // zlib 解压测试
    let zlibOk = false, zlibRatio = 0
    try {
      const out = zlib.inflateSync(body)
      zlibOk = true
      zlibRatio = (out.length / body.length).toFixed(2)
    } catch {}
    let gzipOk = false
    try { zlib.gunzipSync(body); gzipOk = true } catch {}
    console.log(`样本${si}: len=${data.length} bodyLen=${bodyLen} JPEG(FFD8=${ffd8},FFD9=${ffd9},FFDB=${ffdb},FFC4=${ffc4},FFC0=${ffc0}) zlib=${zlibOk ? 'YES ratio=' + zlibRatio : 'no'} gzip=${gzipOk ? 'YES' : 'no'} head=${body.subarray(0, 16).toString('hex')}`)
  }
}
