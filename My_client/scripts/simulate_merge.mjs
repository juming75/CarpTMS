#!/usr/bin/env node
/**
 * simulate_merge.mjs — 模拟 merge_double_start_codes 对首帧的处理，
 * 验证合并后是否还有双重 start code。
 */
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
  // 模拟 merge_double_start_codes
  const out = Buffer.alloc(buf.length)
  let oi = 0
  let lastWasSC = false
  let i = 0
  const n = buf.length
  while (i < n) {
    const is4 = i+3 < n && buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1
    const is3 = i+2 < n && buf[i]===0 && buf[i+1]===0 && buf[i+2]===1
    const scLen = is4 ? 4 : (is3 ? 3 : 0)
    if (scLen > 0) {
      if (!lastWasSC) {
        buf.copy(out, oi, i, i+scLen); oi += scLen
        lastWasSC = true
      }
      i += scLen
    } else {
      out[oi++] = buf[i]
      lastWasSC = false
      i++
    }
  }
  const merged = out.subarray(0, oi)
  console.log(`原始帧 len=${buf.length}`)
  console.log(`原始头: ${buf.subarray(0, 16).toString('hex')}`)
  console.log(`merge后 len=${merged.length}`)
  console.log(`merge后头: ${merged.subarray(0, 16).toString('hex')}`)
  // 检查 merge 后是否还有双重 SC
  let doubleSc = 0
  for (let j = 0; j + 6 < merged.length; j++) {
    const is4 = merged[j]===0 && merged[j+1]===0 && merged[j+2]===0 && merged[j+3]===1
    if (is4 && merged[j+4]===0 && merged[j+5]===0 && (merged[j+6]===1 || (merged[j+6]===0 && merged[j+7]===1))) {
      doubleSc++
    }
  }
  console.log(`merge后仍含双重SC数: ${doubleSc}`)
  process.exit(0)
}, 5000)
