#!/usr/bin/env node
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
    if (chunks.reduce((a, b) => a + b.length, 0) > 10000) break
  }
} catch (e) {}
const buf = Buffer.concat(chunks)
console.log(`got ${buf.length} bytes`)

const onMetaData = Buffer.from('onMetaData')
const onMetaStr = buf.indexOf(onMetaData)
console.log('onMetaData at:', onMetaStr)
console.log('bytes before onMetaData (16):', Array.from(buf.subarray(Math.max(0, onMetaStr - 16), onMetaStr)).map(x => x.toString(16).padStart(2, '0')).join(' '))
