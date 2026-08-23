#!/usr/bin/env node
/**
 * ws_stats.mjs — 抓取 WS 处理后数据，统计格式分布（后端处理后侧）。
 * 用法: node scripts/ws_stats.mjs <stream_id> <时长秒>
 */
import WebSocket from 'ws'
import fs from 'node:fs'

const STREAM = process.argv[2] || '78044090363_ch1'
const DURATION = Number(process.argv[3] || 15)
const BASE = 'http://127.0.0.1:8082'

// 登录拿 token（与 ws_quick.mjs 一致）
const loginRes = await fetch(BASE + '/api/auth/login', {
  method: 'POST', headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin123' }),
})
const loginJson = await loginRes.json()
const token = loginJson.access_token || loginJson.token || loginJson.data?.access_token
if (!token) { console.log('[WS] login fail:', JSON.stringify(loginJson).slice(0, 200)); process.exit(1) }

// 触发播放
try {
  const playRes = await fetch(`${BASE}/api/video/streams/${STREAM}/play`, {
    headers: { Authorization: 'Bearer ' + token }, method: 'POST',
  })
  console.log('[WS] play', playRes.status)
} catch (e) { console.log('[WS] play err', e.message) }

const stat = {
  stream: STREAM,
  duration_sec: DURATION,
  total_messages: 0,
  text_messages: 0,
  binary_messages: 0,
  bytes: 0,
  codec_msgs: [],
  frame_meta: {},
  bin_frame_types: {},
  bin_nal_types: {},
  bin_samples: [],
}

const ws = new WebSocket(`ws://127.0.0.1:8082/ws/video?token=${encodeURIComponent(token)}&stream_id=${encodeURIComponent(STREAM)}`)
ws.binaryType = 'arraybuffer'

ws.on('open', () => {
  ws.send(JSON.stringify({ type: 'subscribe', data: { stream_id: STREAM } }))
})

ws.on('message', (data, isBinary) => {
  stat.total_messages++
  if (isBinary) {
    const buf = Buffer.from(data)
    stat.binary_messages++
    stat.bytes += buf.length
    // 判断音频（0xAA 前缀）或视频（Annex-B start code）
    if (buf[0] === 0xaa && buf[1] === 0xaa) {
      stat.bin_frame_types['audio_0xAA'] = (stat.bin_frame_types['audio_0xAA'] || 0) + 1
    } else {
      stat.bin_frame_types['video_annexb'] = (stat.bin_frame_types['video_annexb'] || 0) + 1
      // NAL 类型分布
      let i = 0
      const seen = {}
      while (i + 3 < buf.length && i < 4096) {
        if (buf[i] === 0 && buf[i + 1] === 0 && buf[i + 2] === 1) i += 3
        else if (buf[i] === 0 && buf[i + 1] === 0 && buf[i + 2] === 0 && buf[i + 3] === 1) i += 4
        else { i++; continue }
        if (i < buf.length) {
          const t = buf[i] & 0x1f
          seen[t] = (seen[t] || 0) + 1
          stat.bin_nal_types[t] = (stat.bin_nal_types[t] || 0) + 1
        }
        break
      }
      if (stat.bin_samples.length < 5) {
        stat.bin_samples.push({ len: buf.length, first32: buf.subarray(0, Math.min(32, buf.length)).toString('hex'), nals: seen })
      }
    }
  } else {
    stat.text_messages++
    const txt = data.toString()
    try {
      const j = JSON.parse(txt)
      if (j.type === 'codec') stat.codec_msgs.push(j.data)
      if (j.type === 'frame') stat.frame_meta[j.data?.frame_type] = (stat.frame_meta[j.data?.frame_type] || 0) + 1
    } catch {}
  }
})

ws.on('error', (e) => console.error('[WS] error:', e.message))

setTimeout(() => {
  try { ws.close() } catch {}
  console.log('[WS] ============ 后端处理后数据统计 ============')
  console.log(JSON.stringify(stat, null, 2))
  fs.writeFileSync('scripts/ws_stats.json', JSON.stringify(stat, null, 2))
  process.exit(0)
}, DURATION * 1000)
