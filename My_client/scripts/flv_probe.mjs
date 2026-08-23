#!/usr/bin/env node
/**
 * flv_probe.mjs — 抓取后端 FLV 流，检查 video tag 的 codec id 字节。
 * FLV 视频 tag 第 12 字节 = FrameType(高4位) | CodecID(低4位)。
 * H.264 应为 7，H.263 为 1。
 */
const BASE = 'http://127.0.0.1:8082'
const STREAM = '78044090363_ch1'

// 登录
const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
console.log('login status', loginRes.status)
const j = await loginRes.json()
const token = j.access_token || j.token || j.data?.access_token
if (!token) { console.log('login fail'); process.exit(1) }

// play 拿 flv url
const playRes = await fetch(`${BASE}/api/video/streams/${STREAM}/play`, {
  method: 'POST', headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
  body: '{}',
})
const playJson = await playRes.json()
let flvUrl = playJson.flv_url || playJson.data?.flv_url
console.log('flv_url:', flvUrl)

// 抓 FLV 流（带 key）
const ctrl = new AbortController()
const timeout = setTimeout(() => ctrl.abort(), 5000)
const resp = await fetch(flvUrl, { headers: { Authorization: 'Bearer ' + token }, signal: ctrl.signal })
  .catch(e => { console.log('fetch err', e.message); process.exit(1) })

const reader = resp.body.getReader()
let buf = Buffer.alloc(0)
const chunks = []
try {
  for (let i = 0; i < 30; i++) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) chunks.push(Buffer.from(value))
  }
} catch (e) { /* abort */ }
clearTimeout(timeout)
buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)
if (buf.length < 13) { console.log('too short'); process.exit(0) }

console.log('FLV header:', buf.subarray(0, 9).toString('hex'))
let pos = 9
let tagCount = 0
// 遍历 tag
while (pos + 15 < buf.length && tagCount < 12) {
  // PreviousTagSize(4) at pos-4..pos, then TagType at pos
  if (pos + 11 > buf.length) break
  const tagType = buf[pos]
  const dataSize = (buf[pos+1] << 16) | (buf[pos+2] << 8) | buf[pos+3]
  const ts = ((buf[pos+4] << 16) | (buf[pos+5] << 8) | buf[pos+6]) | (buf[pos+7] << 24)
  const bodyStart = pos + 11
  if (tagType === 9) { // video
    const videoInfo = buf[bodyStart]
    const frameType = (videoInfo >> 4) & 0x0f
    const codecId = videoInfo & 0x0f
    const avcType = buf[bodyStart+1]
    console.log(`[video tag] pos=${pos} size=${dataSize} ts=${ts} videoInfo=0x${videoInfo.toString(16)} frameType=${frameType} codecId=${codecId}${codecId===7?'(H264)':codecId===1?'(H263!)':''} avcType=${avcType}(0=seq,1=nalu)`)
  } else if (tagType === 8) {
    console.log(`[audio tag] pos=${pos} size=${dataSize} ts=${ts}`)
  } else {
    console.log(`[tag ${tagType}] pos=${pos} size=${dataSize}`)
  }
  pos = bodyStart + dataSize + 4 // skip body + PreviousTagSize
  tagCount++
}
