#!/usr/bin/env node
/** capture_first_bin.mjs — 抓首条视频 WS 帧，保存到文件并打印 start code 位置 */
import WebSocket from 'ws'
import fs from 'node:fs'

const STREAM = '78044090363_ch1'
const BASE = 'http://127.0.0.1:8082'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const token = (await loginRes.json()).access_token
try { await fetch(`${BASE}/api/video/streams/${STREAM}/play`, { headers: { Authorization: 'Bearer '+token }, method: 'POST' }) } catch {}

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${token}&stream_id=${STREAM}`)
ws.binaryType = 'arraybuffer'
let first = null, second = null
ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))
ws.on('message', (data, isBinary) => {
  if (!isBinary) return
  const buf = Buffer.from(data)
  if (buf[0]===0xaa) return
  if (!first) first = buf
  else if (!second) second = buf
})
setTimeout(() => {
  try { ws.close() } catch {}
  if (!first) { console.log('no frame'); process.exit(0) }
  fs.writeFileSync('scripts/first_video.bin', first)
  if (second) fs.writeFileSync('scripts/second_video.bin', second)
  for (const [name, buf] of [['FIRST', first], ['SECOND', second]]) {
    if (!buf) continue
    console.log(`\n=== ${name} len=${buf.length} ===`)
    console.log(`head[0..24]: ${buf.subarray(0,24).toString('hex')}`)
    // start code 位置
    const scs = []
    for (let i = 0; i + 3 < buf.length; i++) {
      const is4 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1
      const is3 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===1
      if (is4 || is3) {
        const n = i + (is4?4:3)
        const dup = n+3 < buf.length && buf[n]===0 && buf[n+1]===0 && (buf[n+2]===1 || (buf[n+2]===0 && buf[n+3]===1))
        scs.push(`${i}${dup?'(DUP)':''}`)
      }
    }
    console.log(`start codes (${scs.length}): ${scs.slice(0,10).join(', ')}`)
  }
  process.exit(0)
}, 5000)
