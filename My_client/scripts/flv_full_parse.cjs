// 拉 FLV 流前 N 字节后立即 abort
const http = require('http')
const fs = require('fs')

function login() {
  return new Promise((resolve, reject) => {
    const body = JSON.stringify({ username: 'admin', password: 'admin123' })
    const req = http.request(
      { host: '115.231.221.70', port: 8082, path: '/api/auth/login', method: 'POST', headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) } },
      (res) => { let d = ''; res.on('data', (c) => d += c); res.on('end', () => { try { resolve(JSON.parse(d).access_token) } catch (e) { reject(e) } }) },
    )
    req.on('error', reject); req.setTimeout(5000, () => req.destroy()); req.write(body); req.end()
  })
}

function getPlay(token) {
  return new Promise((resolve, reject) => {
    const req = http.request(
      { host: '115.231.221.70', port: 8082, path: '/api/video/streams/78044090363_ch1/play', method: 'GET', headers: { Authorization: `Bearer ${token}` } },
      (res) => { let d = ''; res.on('data', (c) => d += c); res.on('end', () => { try { resolve(JSON.parse(d).data || JSON.parse(d)) } catch (e) { reject(e) } }) },
    )
    req.on('error', reject); req.setTimeout(5000, () => req.destroy()); req.end()
  })
}

// 拉 FLV 流前 N 字节后立即 destroy
function fetchFirstN(flvUrl, n) {
  return new Promise((resolve, reject) => {
    const u = new URL(flvUrl)
    const req = http.request(
      { host: u.hostname, port: u.port, path: u.pathname + u.search, method: 'GET' },
      (res) => {
        const chunks = []
        let total = 0
        res.on('data', (c) => {
          chunks.push(c)
          total += c.length
          if (total >= n) {
            // 立即 abort
            const buf = Buffer.concat(chunks).slice(0, n)
            res.destroy()
            resolve(buf)
          }
        })
        res.on('error', (e) => {
          if (total > 0) {
            const buf = Buffer.concat(chunks)
            resolve(buf.slice(0, Math.min(n, total)))
          } else reject(e)
        })
      },
    )
    req.on('error', reject)
    req.setTimeout(2000, () => req.destroy())
    req.end()
  })
}

;(async () => {
  const token = await login()
  const info = await getPlay(token)
  console.log('flv_url:', info.flv_url)
  const buf = await fetchFirstN(info.flv_url, 16384)
  fs.writeFileSync('d:/flv_head.bin', buf)
  console.log('Saved', buf.length, 'bytes to d:/flv_head.bin\n')

  console.log('=== FLV Header ===')
  console.log('  Sig:', buf.slice(0, 3).toString('ascii'))
  console.log('  Ver:', buf.readUInt8(3))
  console.log('  Flags:', '0x' + buf.readUInt8(4).toString(16))
  console.log('  HeaderSize:', buf.readUInt32BE(5))
  console.log('  [Pos 9-12] PreviousTagSize0:', buf.readUInt32BE(9))

  function parseTag(off) {
    if (off + 11 > buf.length) return null
    return {
      off,
      tagType: buf.readUInt8(off),
      dataSize: (buf.readUInt8(off + 1) << 16) | (buf.readUInt8(off + 2) << 8) | buf.readUInt8(off + 3),
      ts: (buf.readUInt8(off + 4) << 16) | (buf.readUInt8(off + 5) << 8) | buf.readUInt8(off + 6),
      tsExt: buf.readUInt8(off + 7),
      dataOff: off + 11,
      get totalEnd() { return this.dataOff + this.dataSize + 4 }
    }
  }

  let off = 13
  let n = 0
  while (off < buf.length && n < 5) {
    const t = parseTag(off)
    if (!t) break
    n++
    console.log(`\n=== Tag #${n} @ pos ${off} ===`)
    console.log(`  Type: ${t.tagType} (18=Script, 9=Video, 8=Audio)`)
    console.log(`  DataSize: ${t.dataSize}, Timestamp: ${t.ts}.${t.tsExt}`)

    if (t.tagType === 18) {
      const body = buf.slice(t.dataOff, t.dataOff + t.dataSize)
      console.log(`  ScriptTag body: ${body.toString('hex').slice(0, 300)} ...`)
      const idx = body.indexOf('onMetaData')
      console.log(`  onMetaData at offset ${idx} (should be 3)`)
      const last3 = body.slice(body.length - 3).toString('hex')
      console.log(`  End marker: ${last3} (should be 000009)`)
    } else if (t.tagType === 9) {
      const v1 = buf.readUInt8(t.dataOff)
      const ft = (v1 >> 4) & 0x0f
      const codecId = v1 & 0x0f
      const avc = buf.readUInt8(t.dataOff + 1)
      console.log(`  VideoInfo: 0x${v1.toString(16).padStart(2, '0')} (FrameType=${ft}, CodecID=${codecId})`)
      console.log(`  AvcPacketType: ${avc} (0=SeqHeader, 1=NALU)`)
      if (avc === 0) {
        const avcC = buf.slice(t.dataOff + 5, t.dataOff + t.dataSize)
        console.log(`  avcC (${avcC.length}B): ${avcC.toString('hex')}`)
        if (avcC.length >= 16) {
          console.log(`  cfgVer: ${avcC[0]}, profile: 0x${avcC[1]?.toString(16)}, compat: 0x${avcC[2]?.toString(16)}, level: 0x${avcC[3]?.toString(16)}`)
          console.log(`  lengthSizeMinusOne+flags: 0x${avcC[4]?.toString(16)}`)
          const spsLen = (avcC[14] << 8) | avcC[15]
          const ppsLen = (avcC[16 + spsLen + 1] << 8) | avcC[16 + spsLen + 2]
          console.log(`  SPS: len=${spsLen}, first byte=0x${avcC[16]?.toString(16)} (expect 0x67)`)
          console.log(`  PPS: len=${ppsLen}, first byte=0x${avcC[16 + spsLen + 3]?.toString(16)} (expect 0x68)`)
        }
      } else if (avc === 1) {
        const ct = (buf.readUInt8(t.dataOff + 2) << 16) | (buf.readUInt8(t.dataOff + 3) << 8) | buf.readUInt8(t.dataOff + 4)
        const nalLen = (buf.readUInt8(t.dataOff + 5) << 24) | (buf.readUInt8(t.dataOff + 6) << 16) | (buf.readUInt8(t.dataOff + 7) << 8) | buf.readUInt8(t.dataOff + 8)
        const nalFirst = buf.readUInt8(t.dataOff + 9)
        const nalType = nalFirst & 0x1f
        console.log(`  CompTime: ${ct}, NALLen: ${nalLen}, NAL[0]: 0x${nalFirst.toString(16)}, type: ${nalType}`)
      }
    } else if (t.tagType === 8) {
      const soundHdr = buf.readUInt8(t.dataOff)
      console.log(`  Audio Header: 0x${soundHdr.toString(16)} (Format=${(soundHdr >> 4) & 0x0f})`)
    }

    off = t.totalEnd
  }
})().catch((e) => { console.error('ERR:', e.message); process.exit(1) })
