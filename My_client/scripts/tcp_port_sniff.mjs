#!/usr/bin/env node
/**
 * tcp_port_sniff.mjs — 临时监听 TCP 8988（替代后端），抓取终端推流的原始字节流，
 * 按 JT1078 帧头切割并统计格式分布（端口原始数据侧）。
 *
 * 用法:
 *   1) 停掉 carptms_server
 *   2) node scripts/tcp_port_sniff.mjs <时长秒>
 *   3) 分析完成后重启 carptms_server（终端会自动重连）
 */
import net from 'node:net'
import fs from 'node:fs'

const DURATION = Number(process.argv[2] || 15)
const OUT_DIR = 'scripts/port_raw'
fs.mkdirSync(OUT_DIR, { recursive: true })

const MAGIC = [0x30, 0x31, 0x63, 0x64] // "01cd"

// 全局统计
const stat = {
  duration_sec: DURATION,
  connections: 0,
  total_bytes: 0,
  total_frames: 0,
  jt1078_frames: 0,
  jt808_frames: 0,
  unknown_chunks: 0,
  unknown_bytes: 0,
  by_conn: {},
  by_type: { 0: 0, 1: 0, 2: 0, 3: 0, 4: 0, other: 0 },
  by_header_len: {},
  by_sim: {},
  by_channel: {},
  body_format: { h264: 0, h265: 0, g711a: 0, g711u: 0, aac: 0, unknown: 0, empty: 0 },
  first_nal_types: {},
  samples: [],
}

function bcdToString(b) {
  let s = ''
  for (const x of b) {
    const hi = (x >> 4) & 0x0f, lo = x & 0x0f
    if (hi <= 9) s += hi
    if (lo <= 9) s += lo
  }
  return s
}

/** 嗅探 JT1078 数据体内容格式 */
function sniffBody(body) {
  if (!body || body.length === 0) return 'empty'
  const n = body.length
  // 找 Annex-B start code
  let sc = -1
  for (let i = 0; i + 3 < n && i < 64; i++) {
    if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) { sc = i; break }
    if (i + 3 < n && body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) { sc = i; break }
  }
  if (sc >= 0) {
    let nalIdx = sc
    while (nalIdx + 2 < n && body[nalIdx] === 0 && body[nalIdx + 1] === 0) nalIdx++
    if (nalIdx < n && body[nalIdx] === 1) nalIdx++
    if (nalIdx < n) {
      const type = body[nalIdx] & 0x1f
      return type >= 0 && type <= 23 ? 'h264' : (type >= 32 && type <= 34 ? 'h265' : 'nalu?' + type)
    }
  }
  // AAC ADTS 头: 0xFF F1/F9...
  if (body[0] === 0xff && (body[1] & 0xf0) === 0xf0) return 'aac'
  // G.711 A-law 特征: 高4位多为 0xD/0x5/0x8/0x1
  let a = 0, u = 0
  for (let i = 0; i < n && i < 64; i += 2) {
    const b = body[i]
    if ((b >> 4) === 0xd || (b >> 4) === 0x9) a++
    else if ((b >> 4) === 0xf || (b >> 4) === 0x7) u++
  }
  if (a >= 8) return 'g711a'
  if (u >= 8) return 'g711u'
  return 'unknown'
}

/** 尝试从 buffer 头部切出一帧 JT1078。返回 {frame, headerLen, bodyLen, dataType, sim, ch} 或 null */
function tryCutJt1078(buf, connKey) {
  const n = buf.length
  if (n < 4) return null
  // 必须是 magic
  if (!(buf[0] === 0x30 && buf[1] === 0x31 && buf[2] === 0x63 && buf[3] === 0x64)) return null
  if (n < 17) return null

  // 尝试候选帧头长度（国标 30/26/18、厂商 20/17），取 body_len 在帧头末尾 2 字节
  const candidates = [30, 26, 20, 18, 17]
  for (const h of candidates) {
    if (n < h) continue
    const bodyLen = (buf[h - 2] << 8) | buf[h - 1]
    // 合理性校验
    if (bodyLen === 0 && h !== 17 && h !== 20) continue
    if (bodyLen > 200000) continue
    const total = h + bodyLen
    if (total > n) continue // 数据还没收齐，等更多
    // 国标判定：data[4] 高4位==8 且 data[5]&0x3F==0x11
    const isStd = (buf[4] & 0x80) !== 0 && (buf[5] & 0x3f) === 0x11
    let dataType, sim, ch
    if (isStd) {
      dataType = buf[15] >> 4
      ch = buf[14]
      sim = bcdToString(buf.slice(8, 14))
    } else {
      dataType = buf[4] & 0x0f
      ch = buf[5]
      sim = bcdToString(buf.slice(8, 14))
    }
    return { frame: buf.subarray(0, total), headerLen: h, bodyLen, dataType, sim, ch }
  }
  // 找不到匹配的帧头：可能正在传输中，返回 "wait"
  return 'wait'
}

const server = net.createServer((sock) => {
  const connKey = `conn${stat.connections}`
  stat.connections++
  stat.by_conn[connKey] = { remote: `${sock.remoteAddress}:${sock.remotePort}`, bytes: 0, frames: 0, jt1078: 0, jt808: 0, unknown: 0 }
  const conn = stat.by_conn[connKey]
  let buffer = Buffer.alloc(0)
  const rawFd = fs.openSync(`${OUT_DIR}/raw_${connKey}.bin`, 'w')
  const meta = []

  sock.on('data', (chunk) => {
    conn.bytes += chunk.length
    stat.total_bytes += chunk.length
    buffer = Buffer.concat([buffer, chunk])

    // 边切割边统计
    while (buffer.length > 0) {
      // JT808 帧: 0x7E 起始
      if (buffer[0] === 0x7e) {
        const end = buffer.indexOf(0x7e, 1)
        if (end < 0) {
          if (buffer.length > 4096) { buffer = Buffer.alloc(0); conn.unknown += buffer.length }
          break
        }
        const frame = buffer.subarray(0, end + 1)
        buffer = buffer.subarray(end + 1)
        fs.writeSync(rawFd, frame)
        conn.frames++; conn.jt808++; stat.jt808_frames++
        continue
      }
      // JT1078 帧
      const cut = tryCutJt1078(buffer, connKey)
      if (cut === null) {
        // 既不是 0x7E 也不是 magic：找下一个同步点
        let idx = -1
        for (let i = 0; i + 3 < buffer.length; i++) {
          if (buffer[i] === 0x7e || (buffer[i] === 0x30 && buffer[i + 1] === 0x31 && buffer[i + 2] === 0x63 && buffer[i + 3] === 0x64)) { idx = i; break }
        }
        if (idx > 0) {
          stat.unknown_chunks++; stat.unknown_bytes += idx; conn.unknown += idx
          fs.writeSync(rawFd, buffer.subarray(0, idx))
          buffer = buffer.subarray(idx)
        } else if (buffer.length > 4096) {
          stat.unknown_chunks++; stat.unknown_bytes += buffer.length; conn.unknown += buffer.length
          fs.writeSync(rawFd, buffer)
          buffer = Buffer.alloc(0)
        } else break
        continue
      }
      if (cut === 'wait') break

      const { frame, headerLen, bodyLen, dataType, sim, ch } = cut
      buffer = buffer.subarray(frame.length)
      fs.writeSync(rawFd, frame)
      conn.frames++; conn.jt1078++; stat.jt1078_frames++
      stat.by_type[dataType > 4 ? 'other' : dataType] = (stat.by_type[dataType > 4 ? 'other' : dataType] || 0) + 1
      stat.by_header_len[headerLen] = (stat.by_header_len[headerLen] || 0) + 1
      const sk = sim || '?'
      stat.by_sim[sk] = (stat.by_sim[sk] || 0) + 1
      stat.by_channel[String(ch)] = (stat.by_channel[String(ch)] || 0) + 1

      const body = frame.subarray(headerLen, headerLen + Math.min(bodyLen, frame.length - headerLen))
      const fmt = sniffBody(body)
      stat.body_format[fmt] = (stat.body_format[fmt] || 0) + 1
      // NAL 类型分布（第一个 NAL）
      if (body && body.length > 2) {
        let i = 0
        while (i + 3 < body.length) {
          if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 1) i += 3
          else if (body[i] === 0 && body[i + 1] === 0 && body[i + 2] === 0 && body[i + 3] === 1) i += 4
          else { i++; continue }
          if (i < body.length) {
            const t = body[i] & 0x1f
            stat.first_nal_types[t] = (stat.first_nal_types[t] || 0) + 1
          }
          break
        }
      }
      if (stat.samples.length < 8) {
        stat.samples.push({
          conn: connKey, headerLen, dataType, sim, ch, bodyLen,
          bodyFmt: fmt,
          first32: frame.subarray(0, Math.min(32, frame.length)).toString('hex'),
        })
      }
      meta.push({ len: frame.length, h: headerLen, b: bodyLen, t: dataType })
    }
  })

  sock.on('close', () => { fs.closeSync(rawFd) })
  sock.on('error', () => { try { fs.closeSync(rawFd) } catch {} })
})

server.listen(8988, '0.0.0.0', () => {
  console.log(`[SNIFF] 已监听 TCP 8988，等待终端推流... 抓取 ${DURATION}s`)
})

setTimeout(() => {
  server.close()
  fs.writeFileSync('scripts/port_raw/stats.json', JSON.stringify(stat, null, 2))
  console.log('[SNIFF] ============ 端口原始数据统计 ============')
  console.log(JSON.stringify(stat, null, 2))
  console.log('[SNIFF] 原始字节流已保存到', OUT_DIR)
  process.exit(0)
}, DURATION * 1000)
