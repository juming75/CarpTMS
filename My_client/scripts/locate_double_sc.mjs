#!/usr/bin/env node
/** locate_double_sc.mjs — 打印首帧 start code 位置，定位双重 SC */
import WebSocket from 'ws'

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
let first = null
ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } })))
ws.on('message', (data, isBinary) => {
  if (!isBinary || first) return
  const buf = Buffer.from(data)
  if (buf[0]===0xaa) return
  first = buf
})
setTimeout(() => {
  try { ws.close() } catch {}
  if (!first) { console.log('no frame'); process.exit(0) }
  const buf = first
  console.log(`first frame len=${buf.length}`)
  for (let row = 0; row < 5; row++) {
    const s = row*32
    const hex = buf.subarray(s, s+32).toString('hex').match(/.{2}/g).join(' ')
    console.log(`${String(s).padStart(4)}  ${hex}`)
  }
  console.log('\nStart codes:')
  for (let i = 0; i + 3 < buf.length; i++) {
    const is4 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1
    const is3 = buf[i]===0 && buf[i+1]===0 && buf[i+2]===1
    if (is4 || is3) {
      const next = i + (is4?4:3)
      const isDup = next+3 < buf.length && buf[next]===0 && buf[next+1]===0 && (buf[next+2]===1||(buf[next+2]===0&&buf[next+3]===1))
      const nalType = buf[next] & 0x1f
      console.log(`  @${i} ${is4?'4B':'3B'}${isDup?' DUP':''} type=${nalType} head=${buf.subarray(i, i+16).toString('hex')}`)
    }
  }
  process.exit(0)
}, 5000)
