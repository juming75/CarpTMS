#!/usr/bin/env node
/**
 * check_frame_sc.mjs — 检查 WS 帧 start code 分布真实性。
 */
import fs from 'node:fs'

const dir = 'scripts/ws_frames'
for (const f of fs.readdirSync(dir).filter(f=>f.endsWith('.bin')).slice(0, 6)) {
  const buf = fs.readFileSync(`${dir}/${f}`)
  const positions = []
  for (let i = 0; i + 3 < buf.length; i++) {
    if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1) positions.push([i, 4])
    else if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===1) positions.push([i, 3])
  }
  const gaps = []
  for (let i = 1; i < positions.length; i++) gaps.push(positions[i][0] - positions[i-1][0])
  const smallGaps = gaps.filter(g => g < 50).length
  const types = positions.map(p => buf[p[0]+p[1]] & 0x1f)
  const typeDist = {}
  types.forEach(t => typeDist[t] = (typeDist[t]||0)+1)
  console.log(`\n${f}: len=${buf.length} startcode=${positions.length} 间距<50B=${smallGaps}`)
  console.log(`  startcode后type分布: ${JSON.stringify(typeDist)}`)
  console.log(`  前20 type: ${types.slice(0,20).join(',')}`)
}
