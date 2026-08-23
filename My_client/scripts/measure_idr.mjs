#!/usr/bin/env node
/**
 * measure_idr.mjs — 抓取 WS 视频帧，统计 IDR(5) / P(1) 实际字节数分布，
 * 判断前端 MIN_IDR_BYTES=800 是否误杀真实 IDR。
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
if (!token) { console.log('[WS] login fail', JSON.stringify(loginJson).slice(0,200)); process.exit(1) }

try { await fetch(`${BASE}/api/video/streams/${STREAM}/play`, { headers: { Authorization: 'Bearer '+token }, method: 'POST' }) } catch {}

const stats = {
  stream: STREAM, total_video: 0, total_audio: 0,
  idr_sizes: [], p_sizes: [], sps_sizes: [], pps_sizes: [],
  nal_types: {}, idr_under_800: 0, idr_under_100: 0, idr_samples: [],
}

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(STREAM)}`)
ws.binaryType = 'arraybuffer'

ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))

ws.on('message', (data, isBinary) => {
  if (!isBinary) return
  const buf = Buffer.from(data)
  if (buf[0] === 0xaa && buf[1] === 0xaa) { stats.total_audio++; return }
  stats.total_video++
  let i = 0
  const n = buf.length
  while (i + 3 < n) {
    let scLen = 0
    if (buf[i] === 0 && buf[i+1] === 0 && buf[i+2] === 0 && buf[i+3] === 1) scLen = 4
    else if (buf[i] === 0 && buf[i+1] === 0 && buf[i+2] === 1) scLen = 3
    if (scLen) {
      const start = i + scLen
      let j = start
      let nextSc = n
      while (j + 3 < n) {
        if (buf[j] === 0 && buf[j+1] === 0 && (buf[j+2] === 1 || (buf[j+2] === 0 && buf[j+3] === 1))) { nextSc = j; break }
        j++
      }
      if (start < n) {
        const type = buf[start] & 0x1f
        const nalLen = nextSc - start
        stats.nal_types[type] = (stats.nal_types[type] || 0) + 1
        if (type === 5) { stats.idr_sizes.push(nalLen); if (nalLen < 800) stats.idr_under_800++; if (nalLen < 100) stats.idr_under_100++; if (stats.idr_samples.length<8) stats.idr_samples.push(nalLen) }
        else if (type === 1) stats.p_sizes.push(nalLen)
        else if (type === 7) stats.sps_sizes.push(nalLen)
        else if (type === 8) stats.pps_sizes.push(nalLen)
      }
      i = nextSc
    } else i++
  }
})

ws.on('error', (e) => console.error('[WS] err', e.message))

setTimeout(() => {
  try { ws.close() } catch {}
  const fmt = (a) => {
    if (!a.length) return 'n/a'
    const s = [...a].sort((x,y)=>x-y)
    return `min=${s[0]} p25=${s[Math.floor(a.length*0.25)]} med=${s[Math.floor(a.length*0.5)]} p75=${s[Math.floor(a.length*0.75)]} max=${s[a.length-1]} n=${a.length}`
  }
  console.log('[MEASURE] WS 帧尺寸')
  console.log(`video=${stats.total_video} audio=${stats.total_audio}`)
  console.log(`nal_types=${JSON.stringify(stats.nal_types)}`)
  console.log(`IDR(5): ${fmt(stats.idr_sizes)}  <800=${stats.idr_under_800} <100=${stats.idr_under_100} samples=${stats.idr_samples}`)
  console.log(`P(1):   ${fmt(stats.p_sizes)}`)
  console.log(`SPS(7): ${fmt(stats.sps_sizes)}`)
  console.log(`PPS(8): ${fmt(stats.pps_sizes)}`)
  fs.writeFileSync('scripts/idr_measure.json', JSON.stringify(stats, null, 2))
  process.exit(0)
}, DURATION * 1000)
