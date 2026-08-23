import WebSocket from 'ws'
const BASE = 'http://127.0.0.1:8082'
const SID = process.argv[2] || '78044090363_ch1'
const MAX = +(process.argv[3] || 12)

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token
if (!token) { console.log('login fail', JSON.stringify(loginJson).slice(0,200)); process.exit(1) }
const playRes = await fetch(`${BASE}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
const playText = await playRes.text()
console.log('play', playRes.status, playText.slice(0,200))

const url = `ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`
const ws = new WebSocket(url)
ws.binaryType = 'arraybuffer'
let n = 0, t0 = Date.now()
ws.onopen = () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } }))
ws.onmessage = (ev) => {
  const data = ev.data
  if (typeof data === 'string') { if (++n <= 3) console.log('TXT', data.slice(0,120)); return }
  const b = Buffer.from(data)
  if (++n <= MAX) {
    let off = 0
    if (b[0]===0&&b[1]===0&&b[2]===1) off=3
    else if (b[0]===0&&b[1]===0&&b[2]===0&&b[3]===1) off=4
    const nal = off < b.length ? (b[off] & 0x1f) : '?'
    console.log('BIN', n, 'len', b.length, 'nal', nal, 'hex', b.slice(0,24).toString('hex'))
  }
}
ws.onerror = e => console.log('ERR', e.message)
setTimeout(() => { console.log('total frames', n, 'in', Date.now()-t0, 'ms'); ws.close(); process.exit(0) }, 5000)
