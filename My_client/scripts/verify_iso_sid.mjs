// 隔离验证：用独立终端号 78044090401_ch1 注入（避免与 78044090363 外部源混流）
// 验证第三刀输出应为纯 I 帧（SPS/PPS/IDR），无任何 P 帧/混合
import WebSocket from 'ws'
import net from 'net'
import fs from 'fs'

const HOST = '127.0.0.1'
const WS_PORT = 8082
const JT_PORT = 9788

// 终端号 78044090401 (11位) -> BCD "078044090401" -> strip -> 78044090401
const TERMINAL = '78044090401'
const SIM_BCD = Buffer.from([0x07, 0x80, 0x44, 0x09, 0x04, 0x01])
const CH = 1
const SID = `${TERMINAL}_ch${CH}`

const body = fs.readFileSync(new URL('./78044090363_ch1_iframe.bin', import.meta.url))

function buildFrame(seq, tsMs) {
  const h = Buffer.alloc(30)
  h[0] = 0x30; h[1] = 0x31; h[2] = 0x63; h[3] = 0x64
  h[4] = 0x81; h[5] = 0x60
  h.writeUInt16BE(seq & 0xffff, 6)
  SIM_BCD.copy(h, 8)
  h[14] = CH
  h[15] = (0 << 4) | 0
  h.writeBigUInt64BE(BigInt(tsMs), 16)
  h.writeUInt16BE(1000, 24)
  h.writeUInt16BE(40, 26)
  h.writeUInt16BE(body.length, 28)
  return Buffer.concat([h, body])
}

function splitAnnexB(buf) {
  const nals = []
  let i = 0
  while (i + 3 <= buf.length) {
    if (buf[i] === 0 && buf[i + 1] === 0) {
      let scLen = 0, nalOff = 0
      if (i + 3 < buf.length && buf[i + 2] === 0 && buf[i + 3] === 1) { scLen = 4; nalOff = i + 4 }
      else if (buf[i + 2] === 1) { scLen = 3; nalOff = i + 3 }
      if (scLen) {
        if (nals.length > 0) nals[nals.length - 1].end = i
        nals.push({ start: i, scLen, nalOff, end: buf.length })
        i = nalOff
        continue
      }
    }
    i++
  }
  return nals.map(n => {
    const data = buf.slice(n.nalOff, n.end)
    const type = data.length ? (data[0] & 0x1f) : -1
    return { type, len: data.length, scLen: n.scLen }
  })
}

async function login() {
  const r = await fetch(`http://127.0.0.1:${WS_PORT}/api/auth/login`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ username: 'admin', password: 'admin123' }) })
  const j = await r.json()
  return j.access_token || j.token || j.data?.access_token
}

async function main() {
  // 1. 注入 4 帧
  const sock = net.createConnection({ host: HOST, port: JT_PORT })
  let seq = 1
  await new Promise((res, rej) => {
    sock.on('error', rej)
    sock.on('connect', () => {
      let ts = 1000
      const iv = setInterval(() => {
        sock.write(buildFrame(seq++, ts))
        ts += 500
        if (seq > 4) { clearInterval(iv); setTimeout(() => { sock.end(); res() }, 250) }
      }, 150)
    })
  }).catch(e => { console.error('INJECT ERR', e.message); process.exit(1) })

  // 2. 订阅
  const token = await login()
  await fetch(`http://127.0.0.1:${WS_PORT}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
  const ws = new WebSocket(`ws://127.0.0.1:${WS_PORT}/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`)
  ws.binaryType = 'arraybuffer'
  let binCount = 0
  const t0 = Date.now()
  ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } })))
  ws.on('message', (data, isBinary) => {
    if (!isBinary) return
    binCount++
    const buf = Buffer.from(data)
    if (binCount <= 10) {
      const nals = splitAnnexB(buf)
      const types = {}
      nals.forEach(n => { types[n.type] = (types[n.type] || 0) + 1 })
      const typeSum = Object.keys(types).map(t => `t${t}:${types[t]}`).join(' ')
      console.log(`BIN#${binCount} len=${buf.length} nals=${nals.length} [${typeSum}] head=${buf.slice(0, 16).toString('hex')}`)
    }
    if (binCount >= 12 || Date.now() - t0 > 6000) { ws.close(); process.exit(0) }
  })
  setTimeout(() => { ws.close(); process.exit(0) }, 8000)
}

main()
