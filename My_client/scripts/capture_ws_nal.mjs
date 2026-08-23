// capture_ws_nal.mjs — 订阅 8082/ws/video，抓前 150 条二进制帧做诊断
import { WebSocket } from 'ws'
import * as fs from 'fs'

const STREAM_ID = process.env.STREAM_ID || '78044090364_ch1'
const URL       = process.env.WS_URL    || `ws://127.0.0.1:8082/ws/video?stream_id=${encodeURIComponent(STREAM_ID)}`
const MAX_BIN   = parseInt(process.env.MAX_BIN || '150', 10)
const OUTFILE   = process.env.OUTFILE   || `D:/studying/Codecargo/carptms/logs/ws_capture_${Date.now()}.json`

console.log(`[CAP] connecting ${URL}`)
console.log(`[CAP] capturing up to ${MAX_BIN} binary messages -> ${OUTFILE}`)

const frames = []
let binCount = 0
let textCount = 0
let startTs = 0
let totalBytes = 0

const ws = new WebSocket(URL, { perMessageDeflate: false, maxPayload: 64 * 1024 * 1024 })
ws.binaryType = 'nodebuffer'

function findStartCodes(buf) {
  const positions = []
  for (let i = 0; i < buf.length - 2; i++) {
    if (buf[i] === 0 && buf[i+1] === 0) {
      if (i + 3 < buf.length && buf[i+2] === 0 && buf[i+3] === 1) { positions.push({ pos:i, len:4 }); i += 3; continue }
      if (buf[i+2] === 1) { positions.push({ pos:i, len:3 }); i += 2 }
    }
  }
  return positions
}

function nalTypeName(t) {
  switch (t) {
    case 0: return 'UNSPEC(0)'
    case 1: return 'P/SLICE(1)'
    case 5: return 'IDR(5)'
    case 6: return 'SEI(6)'
    case 7: return 'SPS(7)'
    case 8: return 'PPS(8)'
    case 9: return 'AUD(9)'
    default: return `T${t}`
  }
}

ws.on('open', () => { startTs = Date.now(); console.log(`[CAP] open t=0ms`) })
ws.on('upgrade', (req) => { console.log(`[CAP] upgrade HTTP ${req.statusCode}`) })

ws.on('message', (data, isBinary) => {
  const t = startTs ? (Date.now() - startTs) : 0
  if (!isBinary) {
    textCount++
    const s = data.toString('utf8')
    if (textCount <= 10) console.log(`[CAP] TEXT#${textCount} t=${t}ms ${s.slice(0, 500)}`)
    return
  }
  binCount++
  totalBytes += data.length
  const buf = Buffer.isBuffer(data) ? data : Buffer.from(data)
  const scs = findStartCodes(buf)
  const segments = []
  for (let i = 0; i < scs.length; i++) {
    const start = scs[i].pos + scs[i].len
    const end   = (i + 1 < scs.length) ? scs[i+1].pos : buf.length
    if (end > start) {
      const body = buf.subarray(start, end)
      const t264 = body.length >= 1 ? (body[0] & 0x1f) : -1
      segments.push({
        start, end, length: body.length,
        head: body.slice(0, Math.min(12, body.length)).toString('hex'),
        nalTypeH264: t264, nalTypeNameH264: nalTypeName(t264),
      })
    }
  }
  let doubleSC = 0
  for (let i = 0; i < scs.length - 1; i++) {
    const gap = scs[i+1].pos - (scs[i].pos + scs[i].len)
    if (gap === 0) doubleSC++
  }
  const f = { idx: binCount, tMs: t, bytes: buf.length, scCount: scs.length, doubleSC, merged: scs.length >= 2, segments }
  frames.push(f)
  if (binCount <= 30) {
    const segsStr = segments.map(s => `${s.nalTypeNameH264}/${s.length}B`).join(' | ')
    console.log(`[CAP] BIN#${binCount} t=${t}ms ${buf.length}B sc=${scs.length} dblSC=${doubleSC} merged=${f.merged?'YES':'-'} segs=[${segsStr}]`)
  } else if (binCount % 25 === 0) {
    console.log(`[CAP] captured ${binCount} binary msgs (total=${totalBytes}B)`)
  }
  if (binCount >= MAX_BIN) finish()
})
ws.on('error', (e) => { console.error(`[CAP] WS ERROR:`, e.message || e); finish(1) })
ws.on('close', (c, r) => { console.log(`[CAP] close code=${c} reason="${r}" after ${binCount}BIN/${textCount}TXT/${totalBytes}B`); finish() })
setTimeout(() => { console.log(`[CAP] 20s timeout captured ${binCount} binary`); finish() }, 20000)

let finished = false
function finish(code=0) {
  if (finished) return
  finished = true
  try { ws.close() } catch (_) {}
  const mergedMsg   = frames.filter(f => f.scCount >= 2).length
  const hasDoubleSC = frames.filter(f => f.doubleSC >  0).length
  let minIdr = Infinity, minP = Infinity
  const nalCounts = {}
  frames.forEach(f => f.segments.forEach(s => {
    const k = s.nalTypeNameH264
    nalCounts[k] = (nalCounts[k] || 0) + 1
    if (s.nalTypeH264 === 5 && s.length < minIdr) minIdr = s.length
    if (s.nalTypeH264 === 1 && s.length < minP)   minP  = s.length
  }))
  const summary = {
    url: URL, capturedAt: new Date().toISOString(),
    durationMs: frames.length ? (frames[frames.length-1].tMs - frames[0].tMs) : 0,
    binaryMessages: binCount, textMessages: textCount, totalBytes,
    messagesWithMultiSC: mergedMsg, messagesWithDoubleSC: hasDoubleSC,
    minIdrSegmentBytes: isFinite(minIdr) ? minIdr : null,
    minPSegmentBytes:  isFinite(minP)  ? minP  : null,
    nalSegmentHistogram: nalCounts,
    first30: frames.slice(0, 30).map(f => ({
      idx:f.idx, tMs:f.tMs, bytes:f.bytes, sc:f.scCount, dblSC:f.doubleSC,
      segs: f.segments.map(s=>`${s.nalTypeNameH264}/${s.length}B`)
    })),
  }
  fs.writeFileSync(OUTFILE, JSON.stringify({ summary, frames }, null, 0), 'utf8')
  console.log(`\n==== SUMMARY captured ${binCount} BIN msgs -> ${OUTFILE} ====`)
  console.log(JSON.stringify(summary, null, 2))
  process.exitCode = code | 0
}
