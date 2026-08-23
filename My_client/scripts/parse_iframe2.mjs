import fs from 'fs'
const f = process.argv[2] || 'd:/studying/Codecargo/carptms/My_client/scripts/78044090363_ch1_iframe.bin'
const b = fs.readFileSync(f)
console.log('file:', f, 'len:', b.length)
console.log('first 80 hex:', b.slice(0, 80).toString('hex'))

let nals = []
let i = 0
while (i + 3 < b.length) {
  let sc_len = 0
  if (b[i] === 0 && b[i+1] === 0) {
    if (i + 3 < b.length && b[i+2] === 0 && b[i+3] === 1) sc_len = 4
    else if (i + 2 < b.length && b[i+2] === 1) sc_len = 3
  }
  if (sc_len === 0) { i++; continue }
  const nal_start = i + sc_len
  let end = b.length
  for (let j = nal_start + 1; j + 3 <= b.length; j++) {
    if (b[j] === 0 && b[j+1] === 0) {
      if (j + 3 < b.length && b[j+2] === 0 && b[j+3] === 1) { end = j; break }
      else if (j + 2 < b.length && b[j+2] === 1) { end = j; break }
    }
  }
  const nal = b.slice(nal_start, end)
  nals.push({ sc_off: i, sc_len, type: nal.length ? (nal[0] & 0x1f) : -1, len: nal.length, hex: nal.slice(0, 24).toString('hex') })
  i = end
}
console.log('nal count:', nals.length)
nals.forEach((n, idx) => console.log(`NAL#${idx} type=${n.type} len=${n.len} off=${n.sc_off} sc=${n.sc_len} hex=${n.hex}`))
