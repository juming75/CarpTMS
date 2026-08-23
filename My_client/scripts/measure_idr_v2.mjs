#!/usr/bin/env node
/**
 * measure_idr_v2.mjs — 以"完整 WS 帧"为单位统计，重点：
 * 1. 单帧是否含 SPS(7)+PPS(8)+IDR(5) 组合（关键帧结构完整性）
 * 2. 完整关键帧（含参数集的帧）总字节数 —— 判断是否 < 800 被前端丢弃
 * 3. 普通 P 帧字节数
 */
import WebSocket from 'ws'
import fs from 'node:fs'

const STREAM = process.argv[2] || '78044090363_ch1'
const DURATION = Number(process.argv[3] || 12)
const BASE = 'http://127.0.0.1:8082'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token
if (!token) process.exit(1)
try { await fetch(`${BASE}/api/video/streams/${STREAM}/play`, { headers: { Authorization: 'Bearer '+token }, method: 'POST' }) } catch {}

function nalsIn(buf) {
  const nals = []
  let i = 0
  const n = buf.length
  while (i + 3 < n) {
    let scLen = 0
    if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1) scLen=4
    else if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===1) scLen=3
    if (scLen) {
      const start = i+scLen
      let j=start, next=n
      while (j+3 < n) {
        if (buf[j]===0 && buf[j+1]===0 && (buf[j+2]===1 || (buf[j+2]===0 && buf[j+3]===1))) { next=j; break }
        j++
      }
      if (start < n) nals.push({ type: buf[start]&0x1f, len: next-start, start })
      i = next
    } else i++
  }
  return nals
}

const stats = {
  stream: STREAM, frames: 0, audio: 0,
  frameTypes: {},         // 帧内 NAL 组合
  keyFrameTotalSizes: [], // 含 IDR 的完整帧字节数
  pFrameSizes: [],        // 仅 P 帧的字节数
  keyFramesUnder800: 0,
  keyFramesUnder100: 0,
  keyFrameStructures: {}, // 组合计数
  examples: [],
}

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(STREAM)}`)
ws.binaryType = 'arraybuffer'
ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))

ws.on('message', (data, isBinary) => {
  if (!isBinary) return
  const buf = Buffer.from(data)
  if (buf[0]===0xaa && buf[1]===0xaa) { stats.audio++; return }
  stats.frames++
  const nals = nalsIn(buf)
  const types = nals.map(n=>n.type)
  const combo = types.join(',')
  stats.frameTypes[combo] = (stats.frameTypes[combo]||0)+1
  const hasKey = types.includes(5)
  if (hasKey) {
    const struct = (types.includes(7)?'SPS+':'')+(types.includes(8)?'PPS+':'')+'IDR'
    stats.keyFrameStructures[struct] = (stats.keyFrameStructures[struct]||0)+1
    stats.keyFrameTotalSizes.push(buf.length)
    if (buf.length < 800) stats.keyFramesUnder800++
    if (buf.length < 100) stats.keyFramesUnder100++
    if (stats.examples.length < 8) stats.examples.push({ len: buf.length, types: combo })
  } else if (types.length === 1 && types[0] === 1) {
    stats.pFrameSizes.push(buf.length)
  }
})

ws.on('error', () => {})
setTimeout(() => {
  try { ws.close() } catch {}
  const fmt = (a) => { if(!a.length) return 'n/a'; const s=[...a].sort((x,y)=>x-y); return `min=${s[0]} med=${s[Math.floor(a.length*0.5)]} max=${s[a.length-1]} n=${a.length}` }
  console.log('[MEASURE-v2]')
  console.log(`frames=${stats.frames} audio=${stats.audio}`)
  console.log(`关键帧结构: ${JSON.stringify(stats.keyFrameStructures, null, 0)}`)
  console.log(`关键帧(含IDR)总字节: ${fmt(stats.keyFrameTotalSizes)}`)
  console.log(`  <800=${stats.keyFramesUnder800} <100=${stats.keyFramesUnder100}`)
  console.log(`P帧字节: ${fmt(stats.pFrameSizes)}`)
  console.log(`帧组合Top: ${JSON.stringify(Object.entries(stats.frameTypes).sort((a,b)=>b[1]-a[1]).slice(0,10))}`)
  console.log(`示例: ${JSON.stringify(stats.examples)}`)
  fs.writeFileSync('scripts/idr_measure_v2.json', JSON.stringify(stats, null, 2))
  process.exit(0)
}, DURATION*1000)
