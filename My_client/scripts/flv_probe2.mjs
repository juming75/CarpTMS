#!/usr/bin/env node
/** flv_probe2.mjs — 正确解析 FLV tag，提取每个 video tag 的 codec id */
const BASE = 'http://127.0.0.1:8082'
const STREAM = '78044090363_ch1'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const j = await loginRes.json()
const token = j.access_token || j.token || j.data?.access_token
if (!token) { console.log('login fail'); process.exit(1) }

const playRes = await fetch(`${BASE}/api/video/streams/${STREAM}/play`, {
  method: 'POST', headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
  body: '{}',
})
const playJson = await playRes.json()
let flvUrl = playJson.flv_url || playJson.data?.flv_url
console.log('flv_url:', flvUrl)

const ctrl = new AbortController()
const timeout = setTimeout(() => ctrl.abort(), 5000)
const resp = await fetch(flvUrl, { headers: { Authorization: 'Bearer ' + token }, signal: ctrl.signal })
  .catch(e => { console.log('fetch err', e.message); process.exit(1) })
const reader = resp.body.getReader()
const chunks = []
try {
  for (let i = 0; i < 40; i++) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) chunks.push(Buffer.from(value))
  }
} catch (e) {}
clearTimeout(timeout)
const buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)
if (buf.length < 13) { console.log('too short'); process.exit(0) }

console.log('FLV header:', buf.subarray(0, 9).toString('hex'))
// 跳过 9B header + 4B PreviousTagSize(0)
let pos = 13
let tagCount = 0
let videoTags = 0, audioTags = 0
while (pos + 15 <= buf.length && tagCount < 30) {
  const tagType = buf[pos]
  const dataSize = (buf[pos+1] << 16) | (buf[pos+2] << 8) | buf[pos+3]
  const ts = ((buf[pos+4] << 16) | (buf[pos+5] << 8) | buf[pos+6]) | (buf[pos+7] << 24)
  if (dataSize < 0 || dataSize > 200000 || pos + 11 + dataSize > buf.length) {
    console.log(`[BREAK] pos=${pos} type=${tagType} size=${dataSize} (invalid, buf=${buf.length})`)
    break
  }
  const bodyStart = pos + 11
  if (tagType === 9) {
    const videoInfo = buf[bodyStart]
    const frameType = (videoInfo >> 4) & 0x0f
    const codecId = videoInfo & 0x0f
    const avcType = bodyStart+1 < buf.length ? buf[bodyStart+1] : -1
    console.log(`[video] size=${dataSize} ts=${ts} info=0x${videoInfo.toString(16)} frame=${frameType} codec=${codecId}${codecId===7?'(H264)':codecId===1?'(H263!)':codecId===12?'(H265)':''} avc=${avcType}`)
    videoTags++
  } else if (tagType === 8) {
    const ai = buf[bodyStart]
    console.log(`[audio] size=${dataSize} ts=${ts} audioInfo=0x${ai.toString(16)}`)
    audioTags++
  } else if (tagType === 18) {
    // script data — 解析 videocodecid
    // AMF: 0x02 name len name 0x08 ECMAarray...
    const scriptStr = buf.subarray(bodyStart, bodyStart + Math.min(dataSize, 400)).toString('latin1')
    const vcc = scriptStr.indexOf('videocodecid')
    if (vcc >= 0) {
      const after = scriptStr.slice(vcc + 12)
      // AMF number: 0x00 + 8 bytes big-endian double
      console.log(`[script] videocodecid found, after="0x${buf.subarray(bodyStart+vcc, bodyStart+vcc+20).toString('hex')}"`)
    } else {
      console.log(`[script] size=${dataSize}`)
    }
  } else {
    console.log(`[tag ${tagType}] size=${dataSize} ts=${ts}`)
  }
  pos = bodyStart + dataSize + 4
  tagCount++
}
console.log(`\nTotal: tags=${tagCount} video=${videoTags} audio=${audioTags}`)
