import fs from 'fs'
const f = process.argv[2] || 'd:/studying/Codecargo/carptms/My_client/scripts/78044090363_ch1_iframe.bin'
const b = fs.readFileSync(f)
console.log('file:', f, 'len:', b.length)
console.log('hex:', b.slice(0, 64).toString('hex'))

let nals = []
let i = 0
while (i + 3 < b.length) {
  if (b[i] === 0 && b[i+1] === 0 && ((b[i+2] === 0 && b[i+3] === 1) || b[i+2] === 1)) {
    const sc_len = (b[i+2] === 0) ? 4 : 3
    let end = b.length
    for (let j = i + sc_len + 1; j + 3 <= b.length; j++) {
      if (b[j] === 0 && b[j+1] === 0 && ((b[j+2] === 0 && b[j+3] === 1) || b[j+2] === 1)) {
        end = j
        break
      }
    }
    const nal = b.slice(i + sc_len, end)
    nals.push({ sc_off: i, sc_len, type: nal[0] & 0x1f, len: nal.length, hex: nal.slice(0, 20).toString('hex') })
    i = end
  } else {
    i++
  }
}
console.log('nal count:', nals.length)
nals.slice(0, 12).forEach((n, idx) => console.log(`NAL#${idx} type=${n.type} len=${n.len} off=${n.sc_off} sc=${n.sc_len} hex=${n.hex}`))
