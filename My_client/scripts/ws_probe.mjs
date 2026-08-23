// 临时诊断脚本：登录 → play → WS 订阅 → 分析二进制帧格式（用 ws 库，Node20 兼容）
import WebSocket from 'ws'
const BASE = 'http://127.0.0.1:8082'
const SID = process.argv[2] || '78044090363_ch1'

async function main() {
  const loginRes = await fetch(BASE + '/api/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'admin', password: 'admin123' }),
  })
  const loginJson = await loginRes.json()
  const token = loginJson.access_token || loginJson.token || (loginJson.data && loginJson.data.access_token)
  console.log('login:', loginRes.status, token ? 'token OK' : JSON.stringify(loginJson).slice(0, 300))
  if (!token) { process.exit(1) }

  const playRes = await fetch(`${BASE}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
  const playText = await playRes.text()
  console.log('play:', playRes.status, playText.slice(0, 300))

  const url = `ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`
  console.log('connecting:', url.slice(0, 150))
  const ws = new WebSocket(url)
  ws.binaryType = 'arraybuffer'

  let binaryCount = 0, textCount = 0
  const firstBytes = {}, lens = []
  const nalTypes = {}
  const t0 = Date.now()

  ws.on('open', () => {
    console.log('WS OPEN → subscribe', SID)
    ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } }))
  })
  ws.on('error', (e) => console.log('WS ERROR:', e.message || e.type || 'unknown'))
  ws.on('close', (code, reason) => { console.log('WS CLOSED code=' + code + ' reason=' + (reason?.toString() || '')); process.exit(0) })

  ws.on('message', (data, isBinary) => {
    if (!isBinary) {
      textCount++
      if (textCount <= 8) console.log('TEXT#' + textCount + ':', data.toString().slice(0, 250))
      return
    }
    binaryCount++
    const buf = Buffer.from(data)
    if (buf.length === 0) return
    const b0 = buf[0]
    const key = b0.toString(16).padStart(2, '0')
    firstBytes[key] = (firstBytes[key] || 0) + 1
    if (lens.length < 15) lens.push(buf.length)
    if (binaryCount <= 15) {
      // 解析 Annex-B 起始码与 NAL type
      let nalType = '?'
      let off = 0
      if (buf[0] === 0 && buf[1] === 0 && buf[2] === 1) off = 3
      else if (buf[0] === 0 && buf[1] === 0 && buf[2] === 0 && buf[3] === 1) off = 4
      if (buf.length > off) nalType = (buf[off] & 0x1f).toString()
      nalTypes[nalType] = (nalTypes[nalType] || 0) + 1
      console.log('BIN#' + binaryCount, 'len=' + buf.length, 'nalType=' + nalType, 'hex=' + buf.slice(0, 32).toString('hex'))
    }
    const elapsed = ((Date.now() - t0) / 1000).toFixed(1)
    if (binaryCount % 50 === 0) {
      console.log(`... 已收 ${binaryCount} 个二进制帧 @ ${elapsed}s`)
    }
    if (Date.now() - t0 > 12000) {
      console.log('=== 12s 统计 ===')
      console.log('binary:', binaryCount, 'text:', textCount)
      console.log('首字节分布:', JSON.stringify(firstBytes))
      console.log('NAL type 分布:', JSON.stringify(nalTypes))
      console.log('帧长样本:', JSON.stringify(lens))
      ws.close(); process.exit(0)
    }
  })

  setTimeout(() => {
    if (binaryCount === 0) {
      console.log('!!! 12s 内未收到任何二进制帧，textCount=' + textCount)
      console.log('=== 统计 === binary:', binaryCount, 'text:', textCount, 'firstBytes:', JSON.stringify(firstBytes))
      ws.close(); process.exit(0)
    }
  }, 12500)
}

main().catch((e) => { console.error('FATAL:', e.message); process.exit(1) })
