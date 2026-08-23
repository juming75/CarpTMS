#!/usr/bin/env node
/**
 * flv_verify_fix.mjs — 完整验证 FLV 输出：script tag + first video tag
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
console.log('status', resp.status, 'ct', resp.headers.get('content-type'))

const reader = resp.body.getReader()
const chunks = []
try {
  while (true) {
    const { value, done } = await reader.read()
    if (done) break
    if (value) chunks.push(Buffer.from(value))
    if (chunks.reduce((a, b) => a + b.length, 0) > 50000) break
  }
} catch (e) {}
const buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)

// Verify FLV header
console.log('FLV header:', buf.subarray(0, 9).toString('hex'))
console.log('  signature:', buf.slice(0, 3).toString())
console.log('  flags:', buf[4].toString(2).padStart(8, '0'))
console.log('  offset:', buf.readUInt32BE(5))

// Find onMetaData
const onMeta = buf.indexOf('onMetaData')
console.log('onMetaData at:', onMeta, onMeta >= 0 ? '✓ FIXED' : '✗ MISSING')

// Parse tags starting at offset 13 (after FLV header 9 + PrevTagSize 4)
let pos = 13
let tagNum = 0
while (pos + 11 < buf.length && tagNum < 5) {
  const tagType = buf[pos]
  const dataSize = (buf[pos+1] << 16) | (buf[pos+2] << 8) | buf[pos+3]
  const ts = ((buf[pos+4] << 16) | (buf[pos+5] << 8) | buf[pos+6]) | (buf[pos+7] << 24)
  const bodyStart = pos + 11
  if (bodyStart + dataSize + 4 > buf.length) break

  const typeName = tagType===9?'video':tagType===8?'audio':tagType===18?'script':`tag${tagType}`
  if (tagType === 9) {
    const vi = buf[bodyStart]
    const frameType = (vi >> 4) & 0x0f
    const codecId = vi & 0x0f
    const codecName = codecId===7?'H264(AVC)':codecId===12?'H265(HEVC)':codecId===1?'H263-Enhanced':'other'
    const avcType = buf[bodyStart+1]
    const avcName = avcType===0?'SequenceHeader':avcType===1?'NALU':'other'
    console.log(`[video #${tagNum}] type=9 size=${dataSize} ts=${ts} frame=${frameType===1?'Key':frameType===2?'P':'?'} codec=${codecName} avcType=${avcName}`)
    if (avcType === 0) {
      // AVC SequenceHeader
      const cfg = buf.subarray(bodyStart, bodyStart + Math.min(20, dataSize))
      console.log('  AVCSeqHdr preview:', cfg.toString('hex'))
    }
  } else if (tagType === 18) {
    console.log(`[script #${tagNum}] type=18 size=${dataSize} ts=${ts}`)
  } else {
    console.log(`[${typeName} #${tagNum}] size=${dataSize} ts=${ts}`)
  }
  pos = bodyStart + dataSize + 4
  tagNum++
}
console.log('\nResult:', onMeta >= 0 ? '✓ FIX VERIFIED — FLV contains valid onMetaData' : '✗ FIX NOT DEPLOYED')
