#!/usr/bin/env node
/**
 * flv_hex_dump.mjs — 抓取 FLV 前 512 字节原始十六进制
 */
const BASE = 'http://115.231.221.70:8082'
const STREAM = '78044090363_ch1'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const j = await loginRes.json()
const token = j.access_token || j.token || j.data?.access_token

const playRes = await fetch(`${BASE}/api/video/streams/${STREAM}/play`, {
  method: 'POST', headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
  body: '{}',
})
const playJson = await playRes.json()
const flvUrl = playJson.flv_url || playJson.data?.flv_url

const ctrl = new AbortController()
setTimeout(() => ctrl.abort(), 10000)
const resp = await fetch(flvUrl, { headers: { Authorization: 'Bearer ' + token }, signal: ctrl.signal })

const reader = resp.body.getReader()
const chunks = []
try {
  while (true) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) chunks.push(Buffer.from(value))
    if (chunks.reduce((a, b) => a + b.length, 0) > 4096) break
  }
} catch (e) {}
const buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)

function hexdump(b, off, len) {
  const end = Math.min(b.length, off + len)
  for (let i = off; i < end; i += 16) {
    const slice = b.subarray(i, Math.min(i + 16, end))
    const hex = Array.from(slice).map(x => x.toString(16).padStart(2, '0')).join(' ')
    const asc = Array.from(slice).map(x => x >= 32 && x < 127 ? String.fromCharCode(x) : '.').join('')
    console.log(`${i.toString(16).padStart(6, '0')}: ${hex.padEnd(48)} |${asc}|`)
  }
}

hexdump(buf, 0, 256)

// 现在以不同 offset 重新解析，看是否能匹配 Script(18) → Video(9) 序列
console.log('\n--- Try different tag start offsets ---')
for (let start = 9; start <= 24; start += 1) {
  if (start + 11 > buf.length) break
  const t1 = buf[start]
  const s1 = (buf[start+1] << 16) | (buf[start+2] << 8) | buf[start+3]
  const t2Type = (start + 11 + s1 + 4 <= buf.length) ? buf[start + 11 + s1 + 4] : -1
  const t2Size = (start + 11 + s1 + 4 + 4 <= buf.length) ?
    ((buf[start + 11 + s1 + 5] << 16) | (buf[start + 11 + s1 + 6] << 8) | buf[start + 11 + s1 + 7]) : -1
  console.log(`offset=${start}: tag1Type=${t1} tag1Size=${s1} -> next: tag2Type=${t2Type} tag2Size=${t2Size}`)
}
