#!/usr/bin/env node
/** dump_hex.mjs — 打印 WS 帧 hex 检查双重 start code */
import fs from 'node:fs'

const buf = fs.readFileSync('scripts/ws_frames/frame_0_5712.bin')
console.log(`len=${buf.length}`)
for (let row = 0; row < Math.min(10, Math.ceil(buf.length/32)); row++) {
  const start = row*32
  const hex = buf.subarray(start, start+32).toString('hex').match(/.{2}/g).join(' ')
  console.log(`${String(start).padStart(4)}  ${hex}`)
}
