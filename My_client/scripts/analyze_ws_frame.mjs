#!/usr/bin/env node
/**
 * analyze_ws_frame.mjs — 解析保存的 WS 帧，显示 NAL 序列、每个 NAL 的类型/长度/前16字节。
 */
import fs from 'node:fs'

function nalsIn(buf) {
  const nals = []
  let i = 0
  const n = buf.length
  while (i + 3 < n) {
    let scLen = 0
    if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===0 && buf[i+3]===1) scLen=4
    else if (buf[i]===0 && buf[i+1]===0 && buf[i+2]===1) scLen=3
    if (scLen) {
      const start = i+scLen
      let j=start, next=n
      while (j+3 < n) {
        if (buf[j]===0 && buf[j+1]===0 && (buf[j+2]===1 || (buf[j+2]===0 && buf[j+3]===1))) { next=j; break }
        j++
      }
      nals.push({ type: buf[start]&0x1f, len: next-start, sc: scLen, start, first16: buf.subarray(start, Math.min(start+16, n)).toString('hex') })
      i = next
    } else {
      // 未对齐字节（可能是 00 填充或残缺）
      const bad = i
      while (i+3 < n && !(buf[i]===0 && buf[i+1]===0 && (buf[i+2]===1||(buf[i+2]===0&&buf[i+3]===1)))) i++
      nals.push({ type: 'RAW?', len: i-bad, sc: 0, start: bad, first16: buf.subarray(bad, Math.min(bad+16, n)).toString('hex') })
    }
  }
  return nals
}

const dir = 'scripts/ws_frames'
const files = fs.readdirSync(dir).filter(f=>f.endsWith('.bin'))
for (const f of files.slice(0, 8)) {
  const buf = fs.readFileSync(`${dir}/${f}`)
  const nals = nalsIn(buf)
  const types = nals.map(n=>n.type)
  console.log(`\n=== ${f} (${buf.length}B) NAL数=${nals.length} ===`)
  console.log(`类型序列: ${types.join(',')}`)
  // 显示前 6 个 NAL 详情
  nals.slice(0, 6).forEach(n => {
    console.log(`  [${n.type}] len=${n.len} sc=${n.sc} head=${n.first16}`)
  })
  // start code 分布
  const sc4 = nals.filter(n=>n.sc===4).length
  const sc3 = nals.filter(n=>n.sc===3).length
  console.log(`  startcode: 4B=${sc4} 3B=${sc3}`)
}
