// 深度诊断：解析 WS 推送 I 帧的完整 NAL 结构
import WebSocket from 'ws'
const BASE = 'http://127.0.0.1:8082'
const SID = process.argv[2] || '78044090363_ch1'

async function login() {
  const r = await fetch(BASE + '/api/auth/login', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ username: 'admin', password: 'admin123' }) })
  const j = await r.json()
  return j.access_token || j.token || j.data?.access_token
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
    const avcType = data.length ? (data[0] & 0x1f) : -1
    return { scAt: n.start, scLen: n.scLen, nalOff: n.nalOff, len: data.length, avcType, data }
  })
}

function main() {
  return new Promise(async (resolve) => {
    const token = await login()
    await fetch(`${BASE}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
    const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`)
    ws.binaryType = 'arraybuffer'
    let binCount = 0
    const t0 = Date.now()

    ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } })))
    ws.on('message', (data, isBinary) => {
      if (!isBinary) return
      binCount++
      const buf = Buffer.from(data)
      if (binCount > 20 && Date.now() - t0 > 8000) { ws.close(); resolve(); return }
      if (buf.length < 1000) return // 只看大帧（I/P）
      const nals = splitAnnexB(buf)
      console.log(`\n=== BIN#${binCount} len=${buf.length} nals=${nals.length} hexHead=${buf.slice(0, 64).toString('hex')} ===`)
      nals.forEach((n, idx) => {
        const headHex = n.data.slice(0, 24).toString('hex')
        console.log(`  NAL#${idx} sc@${n.scAt}(${n.scLen}B) type=${n.avcType} len=${n.len} head=${headHex}`)
      })
    })
    setTimeout(() => { ws.close(); resolve() }, 10000)
  })
}

main()
