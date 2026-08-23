#!/usr/bin/env node
/**
 * verify_sc_fix.mjs — play 后抓取 WS 帧，统计双重 start code 是否仍存在。
 * 判断 merge_consecutive_start_codes 是否生效。
 */
import WebSocket from 'ws'
import fs from 'node:fs'

const STREAM = process.argv[2] || '78044090363_ch1'
const DURATION = Number(process.argv[3] || 10)
const BASE = 'http://127.0.0.1:8082'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token
if (!token) { console.log('login fail'); process.exit(1) }
try { await fetch(`${BASE}/api/video/streams/${STREAM}/play`, { headers: { Authorization: 'Bearer '+token }, method: 'POST' }) } catch {}

const stats = { frames: 0, audio: 0, double_sc_frames: 0, single_sc_frames: 0, sc_counts: [], first_frames: [] }

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(STREAM)}`)
ws.binaryType = 'arraybuffer'
ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))
ws.on('message', (data, isBinary) => {
  if (!isBinary) return
  const buf = Buffer.from(data)
  if (buf[0]===0xaa && buf[1]===0xaa) { stats.audio++; return }
  stats.frames++
  let sc = 0, doubleSc = 0
  for (let i = 0; i + 3 < buf.length; i++) {
    const is4 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1
    const is3 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===1
    if (is4 || is3) {
      const scLen = is4 ? 4 : 3
      if (i+scLen+3 < buf.length) {
        const n4 = buf[i+scLen]===0 && buf[i+scLen+1]===0 && buf[i+scLen+2]===0 && buf[i+scLen+3]===1
        const n3 = buf[i+scLen]===0 && buf[i+scLen+1]===0 && buf[i+scLen+2]===1
        if (n4 || n3) { doubleSc++; i += scLen-1; continue }
      }
      sc++
    }
  }
  stats.sc_counts.push(sc)
  if (doubleSc > 0) stats.double_sc_frames++
  else stats.single_sc_frames++
  if (stats.first_frames.length < 3) stats.first_frames.push({ len: buf.length, sc, doubleSc, head: buf.subarray(0, 24).toString('hex') })
})
ws.on('error', () => {})
setTimeout(() => {
  try { ws.close() } catch {}
  console.log(`frames=${stats.frames} audio=${stats.audio}`)
  console.log(`含双重SC帧=${stats.double_sc_frames} 正常帧=${stats.single_sc_frames}`)
  console.log(`每帧SC数(前15): ${stats.sc_counts.slice(0,15).join(',')}`)
  console.log(`示例: ${JSON.stringify(stats.first_frames)}`)
  fs.writeFileSync('scripts/sc_verify.json', JSON.stringify(stats, null, 2))
  process.exit(0)
}, DURATION*1000)
