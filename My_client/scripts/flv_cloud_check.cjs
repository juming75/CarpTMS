// 直接从云服务器拉取 FLV 流并验证（短超时版本）
const http = require('http')

const HOST = '115.231.221.70'
const PORT = 8082
const PASSWORD = 'admin123'
const STREAM_ID = '78044090363_ch1'

function login() {
  return new Promise((resolve, reject) => {
    const body = JSON.stringify({ username: 'admin', password: PASSWORD })
    const req = http.request(
      {
        host: HOST, port: PORT, path: '/api/auth/login', method: 'POST',
        headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) },
      },
      (res) => {
        let d = ''; res.on('data', (c) => d += c)
        res.on('end', () => {
          try { const j = JSON.parse(d); resolve(j.access_token || (j.data && j.data.access_token) || j.token) }
          catch (e) { reject(e) }
        })
      },
    )
    req.on('error', reject); req.setTimeout(5000, () => req.destroy(new Error('login timeout'))); req.write(body); req.end()
  })
}

function getPlay(token) {
  return new Promise((resolve, reject) => {
    const req = http.request(
      { host: HOST, port: PORT, path: `/api/video/streams/${encodeURIComponent(STREAM_ID)}/play`, method: 'GET', headers: { Authorization: `Bearer ${token}` } },
      (res) => {
        let d = ''; res.on('data', (c) => d += c)
        res.on('end', () => {
          try { const j = JSON.parse(d); resolve(j.data || j) } catch (e) { reject(e) }
        })
      },
    )
    req.on('error', reject); req.setTimeout(5000, () => req.destroy(new Error('play timeout'))); req.end()
  })
}

// 用 short HEAD + abort 方式只取 FLV 头（避免 LIVE 流挂起）
function fetchFlvHead(flvUrl) {
  return new Promise((resolve, reject) => {
    const u = new URL(flvUrl)
    const req = http.request(
      { host: u.hostname, port: u.port, path: u.pathname + u.search, method: 'GET', headers: { Range: 'bytes=0-4095' } },
      (res) => {
        const chunks = []
        res.on('data', (c) => chunks.push(c))
        res.on('end', () => resolve(Buffer.concat(chunks)))
        res.on('error', reject)
      },
    )
    req.on('error', reject); req.setTimeout(3000, () => req.destroy(new Error('flv fetch timeout')))
    req.end()
  })
}

;(async () => {
  try {
    const token = await login()
    console.log('[1] Login OK')
    const info = await getPlay(token)
    console.log('[2] /play OK, flv_url:', info.flv_url)
    if (!info.flv_url) { console.log('[!] No flv_url'); return }
    const buf = await fetchFlvHead(info.flv_url)
    console.log('[3] FLV head fetched,', buf.length, 'bytes')

    // 解析
    console.log('\n=== FLV Header ===')
    console.log('Signature:', buf.slice(0, 3).toString('ascii'), '| Version:', buf.readUInt8(3))
    const flags = buf.readUInt8(4)
    console.log('Flags: 0x' + flags.toString(16).padStart(2, '0'), `(audio=${!!(flags & 4)}, video=${!!(flags & 1)})`)

    const pts0 = buf.readUInt32BE(9)
    console.log(`\n[Pos 9-12] PreviousTagSize0: ${pts0} (must be 0)`)

    let off = 13
    const tagType = buf.readUInt8(off)
    const dataSize = (buf.readUInt8(off + 1) << 16) | (buf.readUInt8(off + 2) << 8) | buf.readUInt8(off + 3)
    const ts = (buf.readUInt8(off + 4) << 16) | (buf.readUInt8(off + 5) << 8) | buf.readUInt8(off + 6)
    console.log(`\n[Pos ${off}] First TagHeader:`)
    console.log(`  TagType: ${tagType} (18=Script, 9=Video, 8=Audio)`)
    console.log(`  DataSize: ${dataSize} bytes, Timestamp: ${ts}`)

    if (tagType === 18) {
      const scriptBody = buf.slice(off + 11, off + 11 + dataSize)
      console.log(`  ScriptTag body hex:`, scriptBody.toString('hex').slice(0, 250), '...')
      const idx = scriptBody.indexOf('onMetaData')
      console.log(`\n  [CRITICAL] "onMetaData" at offset ${idx} (expected 3 — right after AMF0 type+length)`)
      if (idx === 3) {
        console.log('  ✓ FIX VERIFIED: ScriptTag onMetaData is at correct position')
      } else {
        console.log('  ✗ BAD: ScriptTag onMetaData position WRONG')
      }
      // AMF0 6 entries + end marker 000009
      console.log('  Looking for end marker 000009 at last 3 bytes:')
      const last3 = scriptBody.slice(scriptBody.length - 3).toString('hex')
      console.log('    last 3 bytes:', last3, `(should be 000009)`)
      if (last3 === '000009') {
        console.log('  ✓ End marker CORRECT')
      } else {
        console.log('  ✗ End marker BAD — ECMA Array will be parsed as if it has more entries')
      }
    } else {
      console.log('  ✗ BAD: First tag is NOT ScriptTag — flv.js will reject this stream')
    }

    // 第二个 tag
    const next = off + 11 + dataSize + 4
    if (next + 11 <= buf.length) {
      const t2 = buf.readUInt8(next)
      const ds2 = (buf.readUInt8(next + 1) << 16) | (buf.readUInt8(next + 2) << 8) | buf.readUInt8(next + 3)
      console.log(`\n[Pos ${next}] Second TagHeader:`)
      console.log(`  TagType: ${t2} (9=Video, 18=Script)`)
      console.log(`  DataSize: ${ds2} bytes`)
      if (t2 === 9) {
        const v1 = buf.readUInt8(next + 11)
        const ft = (v1 >> 4) & 0x0f
        const codecId = v1 & 0x0f
        const avc = buf.readUInt8(next + 12)
        console.log(`  VideoInfo: 0x${v1.toString(16).padStart(2, '0')} (frameType=${ft}, codecId=${codecId})`)
        console.log(`  AvcPacketType: ${avc} (0=SeqHeader, 1=NALU)`)
        if (avc === 0) {
          const avcC = buf.slice(next + 11 + 5, next + 11 + ds2)
          console.log(`  AVC Sequence Header (avcC): ${avcC.length}B`)
          console.log(`  avcC hex: ${avcC.toString('hex').slice(0, 100)}`)
          if (avcC.length >= 5) {
            const profile = avcC[1]?.toString(16).padStart(2, '0')
            const level = avcC[3]?.toString(16).padStart(2, '0')
            const spsLen = (avcC[14] << 8) | avcC[15]
            console.log(`  AVC profile=0x${profile} level=0x${level} spsLen=${spsLen}`)
            if (avcC[16] === 0x67) {
              console.log('  ✓ SPS NAL header 0x67 (H.264 SPS) — looks correct')
            } else {
              console.log(`  ✗ SPS first byte 0x${avcC[16]?.toString(16)}, expected 0x67`)
            }
          }
        }
      }
    } else {
      console.log('  (no more tag in buffer)')
    }
  } catch (e) {
    console.error('[ERR]', e.message)
    process.exit(1)
  }
})()
