#!/usr/bin/env node
/**
 * flv_probe_cloud.mjs — 直接探测云端 FLV 流的 codec id。
 */
const BASE = 'http://115.231.221.70:8082'
const STREAM = '78044090363_ch1'

const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
console.log('login status', loginRes.status)
const j = await loginRes.json()
const token = j.access_token || j.token || j.data?.access_token
if (!token) { console.log('login fail', JSON.stringify(j)); process.exit(1) }
console.log('token len', token.length)

const playRes = await fetch(`${BASE}/api/video/streams/${STREAM}/play`, {
  method: 'POST', headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
  body: '{}',
})
const playJson = await playRes.json()
let flvUrl = playJson.flv_url || playJson.data?.flv_url
console.log('flv_url:', flvUrl)
console.log('ws_url :', playJson.ws_url || playJson.play_url || playJson.wss_url)

const ctrl = new AbortController()
const timeout = setTimeout(() => ctrl.abort(), 8000)
const resp = await fetch(flvUrl, { headers: { Authorization: 'Bearer ' + token }, signal: ctrl.signal })
  .catch(e => { console.log('fetch err', e.message); process.exit(1) })
console.log('flv status', resp.status, 'content-length', resp.headers.get('content-length'))
console.log('content-type', resp.headers.get('content-type'))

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

console.log('FLV header:', buf.subarray(0, 9).toString('hex'), 'first flag byte:', buf[0])
let pos = 9
let tagCount = 0
while (pos + 15 < buf.length && tagCount < 12) {
  if (pos + 11 > buf.length) break
  const tagType = buf[pos]
  const dataSize = (buf[pos+1] << 16) | (buf[pos+2] << 8) | buf[pos+3]
  const ts = ((buf[pos+4] << 16) | (buf[pos+5] << 8) | buf[pos+6]) | (buf[pos+7] << 24)
  const bodyStart = pos + 11
  if (tagType === 9) {
    const videoInfo = buf[bodyStart]
    const frameType = (videoInfo >> 4) & 0x0f
    const codecId = videoInfo & 0x0f
    const avcType = buf[bodyStart+1]
    const codecName = codecId===7?'H264':codecId===12?'H265':codecId===1?'H263/Enhanced-RTMP':'other'
    console.log(`[video #${tagCount}] pos=${pos} size=${dataSize} ts=${ts} videoInfo=0x${videoInfo.toString(16)} frameType=${frameType} codecId=${codecId}(${codecName}) avcType=${avcType}(0=seq,1=nalu)`)
  } else if (tagType === 8) {
    const audioInfo = buf[bodyStart]
    const acodec = (audioInfo >> 4) & 0x0f
    console.log(`[audio #${tagCount}] pos=${pos} size=${dataSize} ts=${ts} acodec=${acodec}(0=LPcm,2=MP3,10=AAC,11=Speex)`)
  } else if (tagType === 18) {
    console.log(`[script #${tagCount}] pos=${pos} size=${dataSize}`)
  } else {
    console.log(`[tag${tagType} #${tagCount}] pos=${pos} size=${dataSize}`)
  }
  pos = bodyStart + dataSize + 4
  tagCount++
}
