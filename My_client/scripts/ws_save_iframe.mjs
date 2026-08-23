import WebSocket from 'ws'
import fs from 'fs'
const BASE = 'http://127.0.0.1:8082'
const SID = process.argv[2] || '78044090363_ch1'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token

const playRes = await fetch(`${BASE}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
console.log('play', playRes.status, (await playRes.text()).slice(0,80))

const url = `ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`
const ws = new WebSocket(url)
ws.binaryType = 'arraybuffer'
let saved = false
ws.onopen = () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } }))
ws.onmessage = (ev) => {
  if (typeof ev.data === 'string') return
  if (saved) return
  const b = Buffer.from(ev.data)
  const out = `d:/studying/Codecargo/carptms/My_client/scripts/${SID.replace(/[^a-z0-9]/gi,'_')}_iframe.bin`
  fs.writeFileSync(out, b)
  console.log('saved', out, b.length, b.slice(0,32).toString('hex'))
  saved = true
  ws.close()
}
setTimeout(() => ws.close(), 8000)
