#!/usr/bin/env node
/**
 * flv_probe_cloud_v2.mjs — 改进版：等数据积累 + 正确解析 FLV tag
 */
const BASE = 'http://115.231.221.70:8082'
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
const flvUrl = playJson.flv_url || playJson.data?.flv_url
console.log('flv_url:', flvUrl)

const ctrl = new AbortController()
setTimeout(() => ctrl.abort(), 15000)
const resp = await fetch(flvUrl, { headers: { Authorization: 'Bearer ' + token }, signal: ctrl.signal })
console.log('flv status', resp.status, 'ct', resp.headers.get('content-type'))

const reader = resp.body.getReader()
const chunks = []
try {
  while (true) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) chunks.push(Buffer.from(value))
    if (chunks.reduce((a, b) => a + b.length, 0) > 30000) break
  }
} catch (e) {}
const buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)
if (buf.length < 13) { console.log('too short'); process.exit(0) }

console.log('FLV header:', buf.subarray(0, 9).toString('hex'))
let pos = 9
let tagCount = 0
while (pos + 11 < buf.length && tagCount < 8) {
  const tagType = buf[pos]
  const dataSize = (buf[pos+1] << 16) | (buf[pos+2] << 8) | buf[pos+3]
  const ts = ((buf[pos+4] << 16) | (buf[pos+5] << 8) | buf[pos+6]) | (buf[pos+7] << 24)
  const bodyStart = pos + 11
  if (bodyStart + dataSize + 4 > buf.length) {
    console.log(`[incomplete tag] pos=${pos} tagType=${tagType} dataSize=${dataSize} - need more data`)
    break
  }
  const name = tagType===9?'video':tagType===8?'audio':tagType===18?'script':`tag${tagType}`
  if (tagType === 9) {
    const videoInfo = buf[bodyStart]
    const frameType = (videoInfo >> 4) & 0x0f
    const codecId = videoInfo & 0x0f
    const avcType = dataSize > 1 ? buf[bodyStart+1] : -1
    const codecName = codecId===7?'H264':codecId===12?'H265':codecId===1?'H263/Enhanced-RTMP':'unknown'
    const frameName = frameType===1?'Key(I)':frameType===2?'P':frameType===3?'B':`?${frameType}`
    console.log(`[video #${tagCount}] size=${dataSize} ts=${ts} ${frameName} codec=${codecName}(id=${codecId}) avcPacketType=${avcType}`)
    if (avcType === 0 && dataSize > 5) {
      // AVC sequence header: print SPS/PPS hex preview
      console.log('  AVCSequenceHeader preview:', buf.subarray(bodyStart, bodyStart + Math.min(20, dataSize)).toString('hex'))
    }
  } else if (tagType === 8) {
    const audioInfo = buf[bodyStart]
    const acodec = (audioInfo >> 4) & 0x0f
    console.log(`[audio #${tagCount}] size=${dataSize} ts=${ts} acodec=${acodec}`)
  } else if (tagType === 18) {
    console.log(`[script #${tagCount}] size=${dataSize} ts=${ts}`)
  } else {
    console.log(`[tag${tagType} #${tagCount}] size=${dataSize} ts=${ts}`)
  }
  pos = bodyStart + dataSize + 4
  tagCount++
}
