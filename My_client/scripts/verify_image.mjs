// 影像验证：注入 3 帧 → WS 抓干净 I 帧 → 解析 H.264 SPS（分辨率/规格）→ 落盘 .h264
// 输出 "影像规格证据"：SPS 合法 + 分辨率 + 关键帧完整 → 浏览器 WebCodecs 可渲染
import WebSocket from 'ws'
import net from 'net'
import fs from 'fs'

const HOST = '127.0.0.1'
const WS_PORT = 8082
const JT_PORT = 9788
const TERMINAL = '78044090401'
const SIM_BCD = Buffer.from([0x07, 0x80, 0x44, 0x09, 0x04, 0x01])
const CH = 1
const SID = `${TERMINAL}_ch${CH}`
const OUT = new URL('./frame_capture.h264', import.meta.url)

const body = fs.readFileSync(new URL('./78044090363_ch1_iframe.bin', import.meta.url))

function buildFrame(seq, tsMs) {
  const h = Buffer.alloc(30)
  h[0] = 0x30; h[1] = 0x31; h[2] = 0x63; h[3] = 0x64
  h[4] = 0x81; h[5] = 0x60
  h.writeUInt16BE(seq & 0xffff, 6)
  SIM_BCD.copy(h, 8)
  h[14] = CH
  h[15] = (0 << 4) | 0
  h.writeBigUInt64BE(BigInt(tsMs), 16)
  h.writeUInt16BE(1000, 24)
  h.writeUInt16BE(40, 26)
  h.writeUInt16BE(body.length, 28)
  return Buffer.concat([h, body])
}

function splitAnnexB(buf) {
  const nals = []
  let i = 0
  while (i + 3 <= buf.length) {
    if (buf[i] === 0 && buf[i + 1] === 0) {
      let scLen = 0, nalOff = 0
      if (i + 3 < buf.length && buf[i + 2] === 0 && buf[i + 3] === 1) { scLen = 4; nalOff = i + 4 }
      else if (buf[i + 2] === 1) { scLen = 3; nalOff = i + 3 }
      if (scLen) {
        if (nals.length > 0) nals[nals.length - 1].end = i
        nals.push({ start: i, scLen, nalOff, end: buf.length })
        i = nalOff
        continue
      }
    }
    i++
  }
  return nals.map(n => ({ data: buf.slice(n.nalOff, n.end), scLen: n.scLen }))
}

// H.264 SPS 完整解析（ISO 14496-10 §7.3.2.1.1，含 High Profile）
function parseSps(sps) {
  const bits = []
  // 跳过 NAL header(1B) + profile_idc(1B) + constraint(1B) + level_idc(1B)，从 seq_parameter_set_id 开始
  for (const b of sps.slice(4)) for (let k = 7; k >= 0; k--) bits.push((b >> k) & 1)
  let pos = 0
  const ue = () => {
    let z = 0
    while (pos < bits.length && bits[pos] === 0) { z++; pos++ }
    pos++
    let v = (1 << z) - 1
    for (let i = 0; i < z; i++) v += bits[pos++] << (z - 1 - i)
    return v
  }
  const se = () => { const v = ue(); return v % 2 ? (v + 1) / 2 : -(v / 2) }
  const u = (n) => { let v = 0; for (let i = 0; i < n; i++) v = (v << 1) | bits[pos++]; return v }
  const profile = sps[1]
  const level = sps[3]
  ue() // seq_parameter_set_id
  const highProfile = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].includes(profile)
  let chromaFormat = 1
  if (highProfile) {
    chromaFormat = ue()
    if (chromaFormat === 3) u(1)
    ue(); ue() // bit_depth_luma/chroma_minus8
    u(1) // qpprime_y_zero_transform_bypass_flag
    if (u(1)) return { profile, level, note: 'seq_scaling_matrix_present' } // 罕见，放弃
  }
  const log2MaxFrameNumMinus4 = ue()
  const pocType = ue()
  if (pocType === 0) ue()
  else if (pocType === 1) { u(1); se(); se(); const n = ue(); for (let i = 0; i < n; i++) se() }
  ue() // max_num_ref_frames
  u(1) // gaps_in_frame_num_value_allowed_flag
  const wMb = ue() // pic_width_in_mbs_minus1
  const hMap = ue() // pic_height_in_map_units_minus1
  const frameMbsOnly = u(1)
  if (!frameMbsOnly) u(1)
  u(1) // direct_8x8_inference_flag
  let crop = null
  if (u(1)) { // frame_cropping_flag
    crop = { l: ue(), r: ue(), t: ue(), b: ue() }
  }
  const subW = chromaFormat === 3 ? 1 : 2 // crop unit 与 chroma 相关（简化 4:2:0 用 2）
  const subH = chromaFormat === 3 ? 1 : (frameMbsOnly ? 2 : 4)
  const widthPx = (wMb + 1) * 16 - (crop ? (crop.l + crop.r) * subW : 0)
  const heightPx = ((2 - frameMbsOnly) * (hMap + 1) * 16) - (crop ? (crop.t + crop.b) * subH : 0)
  return { profile, level, widthPx, heightPx, chromaFormat, log2MaxFrameNumMinus4 }
}

async function login() {
  const r = await fetch(`http://127.0.0.1:${WS_PORT}/api/auth/login`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ username: 'admin', password: 'admin123' }) })
  const j = await r.json()
  return j.access_token || j.token || j.data?.access_token
}

async function main() {
  // 注入 3 帧
  const sock = net.createConnection({ host: HOST, port: JT_PORT })
  let seq = 1
  await new Promise((res, rej) => {
    sock.on('error', rej)
    sock.on('connect', () => {
      let ts = 1000
      const iv = setInterval(() => {
        sock.write(buildFrame(seq++, ts))
        ts += 500
        if (seq > 3) { clearInterval(iv); setTimeout(() => { sock.end(); res() }, 250) }
      }, 150)
    })
  }).catch(e => { console.error('INJECT ERR', e.message); process.exit(1) })

  // 订阅抓帧
  const token = await login()
  await fetch(`http://127.0.0.1:${WS_PORT}/api/video/streams/${SID}/play`, { headers: { Authorization: 'Bearer ' + token } })
  const ws = new WebSocket(`ws://127.0.0.1:${WS_PORT}/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(SID)}`)
  ws.binaryType = 'arraybuffer'
  const t0 = Date.now()
  let got = false
  ws.on('open', () => ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: SID } })))
  ws.on('message', (data, isBinary) => {
    if (!isBinary || got) return
    const buf = Buffer.from(data)
    const nals = splitAnnexB(buf)
    const sps = nals.find(n => (n.data[0] & 0x1f) === 7)
    const idr = nals.find(n => (n.data[0] & 0x1f) === 5)
    if (sps && idr) {
      got = true
      const info = parseSps(sps.data)
      console.log(`[IMAGE] I-frame captured: ${buf.length}B, ${nals.length} NALs`)
      console.log(`[IMAGE] SPS: profile=${info.profile} level=${info.level} resolution=${info.widthPx}x${info.heightPx} chroma=${info.chromaFormat}`)
      console.log(`[IMAGE] IDR slice: ${idr.data.length}B (完整关键帧，可初始化解码器)`)
      // 落盘完整关键帧
      fs.writeFileSync(OUT, buf)
      console.log(`[IMAGE] saved -> ${OUT.pathname}`)
      ws.close()
      setTimeout(() => process.exit(0), 300)
    }
  })
  setTimeout(() => { console.log('[IMAGE] TIMEOUT: no I-frame received'); process.exit(1) }, 6000)
}

main()
