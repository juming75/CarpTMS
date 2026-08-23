// 临时测试：将双重 start code 合并后看 NAL 结构
import fs from 'fs'
const f = process.argv[2] || 'd:/studying/Codecargo/carptms/My_client/scripts/78044090363_ch1_iframe.bin'
let b = Buffer.from(fs.readFileSync(f))
console.log('original len', b.length)

// 合并连续的 00 00 00 01
let out = Buffer.alloc(0)
let i = 0
while (i < b.length) {
  if (i + 7 < b.length && b[i]===0 && b[i+1]===0 && b[i+2]===0 && b[i+3]===1 &&
      b[i+4]===0 && b[i+5]===0 && b[i+6]===0 && b[i+7]===1) {
    out = Buffer.concat([out, b.slice(i, i+4)])
    i += 8
  } else {
    out = Buffer.concat([out, b.slice(i, i+1)])
    i += 1
  }
}
console.log('merged len', out.length)
console.log('first 40 hex:', out.slice(0,40).toString('hex'))

// 解析 NAL
let nals = []
i = 0
while (i + 3 < out.length) {
  let sc_len = 0
  if (out[i]===0 && out[i+1]===0) {
    if (out[i+2]===0 && out[i+3]===1) sc_len=4
    else if (out[i+2]===1) sc_len=3
  }
  if (!sc_len) { i++; continue }
  const nal_start = i + sc_len
  let end = out.length
  for (let j = nal_start + 1; j + 3 <= out.length; j++) {
    if (out[j]===0 && out[j+1]===0) {
      if (out[j+2]===0 && out[j+3]===1) { end=j; break }
      else if (out[j+2]===1) { end=j; break }
    }
  }
  const nal = out.slice(nal_start, end)
  nals.push({type: nal.length ? (nal[0] & 0x1f) : -1, len: nal.length, hex: nal.slice(0,24).toString('hex')})
  i = end
}
nals.forEach((n, idx) => console.log(`NAL#${idx} type=${n.type} len=${n.len} hex=${n.hex}`))
