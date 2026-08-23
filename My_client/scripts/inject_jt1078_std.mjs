// 第三刀验证：构造国标 JT/T 1078-2016 30B 帧头，向本地 9788 TCP 注入真实终端 I 帧
// 用法: node inject_jt1078_std.mjs [帧数] [间隔ms] [通道] [终端号数字串]
// 说明: SIM BCD 编码（前导补0到12位）→ 服务端 strip_leading_zeros → 前端订阅 SID
import net from 'net'
import fs from 'fs'

const N = parseInt(process.argv[2] || '8', 10)
const INTERVAL = parseInt(process.argv[3] || '150', 10)
const CH = parseInt(process.argv[4] || '1', 10)
const TERMINAL = process.argv[5] || '78044090363'
const HOST = '127.0.0.1'
const PORT = 9788

function terminalToBcd(term) {
  const s = term.padStart(12, '0')
  const bytes = []
  for (let i = 0; i < 12; i += 2) {
    const high = parseInt(s[i], 10)
    const low = parseInt(s[i + 1], 10)
    bytes.push((high << 4) | low)
  }
  return Buffer.from(bytes)
}
const SIM_BCD = terminalToBcd(TERMINAL)

// 真实终端 I 帧（Annex-B，含 SPS+PPS+IDR + 空 NAL 残留，正好验证服务端清洗）
const body = fs.readFileSync(new URL('./78044090363_ch1_iframe.bin', import.meta.url))

function buildFrame(seq, tsMs) {
  const h = Buffer.alloc(30)
  h[0] = 0x30; h[1] = 0x31; h[2] = 0x63; h[3] = 0x64 // "01cd"
  h[4] = 0x81 // V=2 P=0 X=0 CC=1
  h[5] = 0x60 // M=0 PT=96
  h.writeUInt16BE(seq & 0xffff, 6) // 包序号
  SIM_BCD.copy(h, 8) // SIM BCD[6]
  h[14] = CH // 逻辑通道号
  h[15] = (0 << 4) | 0 // 数据类型=0(I帧), 分包标记=0(原子包)
  h.writeBigUInt64BE(BigInt(tsMs), 16) // 时间戳(ms)
  h.writeUInt16BE(1000, 24) // Last I Frame Interval
  h.writeUInt16BE(40, 26) // Last Frame Interval
  h.writeUInt16BE(body.length, 28) // 数据体长度 WORD (16位, 4762 < 65535 无需分包)
  return Buffer.concat([h, body])
}

let sent = 0
const sock = net.createConnection({ host: HOST, port: PORT })

sock.on('connect', () => {
  console.log(`[INJECT] connected ${HOST}:${PORT}, frames=${N} interval=${INTERVAL}ms ch=${CH} bodyLen=${body.length}`)
  let seq = 1
  let ts = 1000
  const iv = setInterval(() => {
    const f = buildFrame(seq, ts)
    sock.write(f)
    sent++
    console.log(`[INJECT] #${sent} frame=${f.length}B seq=${seq} ts=${ts}`)
    seq++
    ts += 500
    if (sent >= N) {
      clearInterval(iv)
      setTimeout(() => { sock.end(); }, 200)
    }
  }, INTERVAL)
})

sock.on('error', (e) => {
  console.error(`[INJECT] ERROR: ${e.message}`)
  process.exit(1)
})
sock.on('close', () => {
  console.log(`[INJECT] closed, sent=${sent}`)
  process.exit(0)
})
