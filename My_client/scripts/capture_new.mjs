#!/usr/bin/env node
/** capture_new.mjs — play 后抓取 WS 帧并保存（验证双重 SC 是否修复） */
import WebSocket from 'ws'
import fs from 'node:fs'

const STREAM = process.argv[2] || '78044090363_ch1'
const DURATION = Number(process.argv[3] || 8)
const BASE = 'http://127.0.0.1:8082'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token
if (!token) { console.log('login fail'); process.exit(1) }
try { await fetch(`${BASE}/api/video/streams/${STREAM}/play`, { headers: { Authorization: 'Bearer '+token }, method: 'POST' }) } catch {}

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(STREAM)}`)
ws.binaryType = 'arraybuffer'
const frames = []
ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))
ws.on('message', (data, isBinary) => {
  if (!isBinary) return
  const buf = Buffer.from(data)
  if (buf[0]===0xaa && buf[1]===0xaa) return
  frames.push(buf)
})
ws.on('error', (e) => console.error('ws err', e.message))
setTimeout(() => {
  try { ws.close() } catch {}
  fs.mkdirSync('scripts/ws_new', { recursive: true })
  frames.slice(0, 8).forEach((f, i) => fs.writeFileSync(`scripts/ws_new/frame_${i}_${f.length}.bin`, f))
  console.log(`saved ${Math.min(8, frames.length)} frames`)
  process.exit(0)
}, DURATION*1000)
