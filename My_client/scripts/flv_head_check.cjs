// 用 curl 方式快速检查 FLV 流的 HTTP 响应头
const http = require('http')
const url = 'http://115.231.221.70:8082/live/78044090363_ch1.flv?key=tk_test'

const req = http.request(
  { host: '115.231.221.70', port: 8082, path: '/live/78044090363_ch1.flv?key=tk_invalid_test', method: 'GET', headers: { Range: 'bytes=0-1023' } },
  (res) => {
    console.log('Status:', res.statusCode)
    console.log('Headers:')
    for (const k in res.headers) {
      console.log(`  ${k}: ${res.headers[k]}`)
    }
    let total = 0
    res.on('data', (c) => {
      total += c.length
      if (total <= 200) {
        process.stdout.write(c.toString('hex') + ' ')
      }
    })
    res.on('end', () => {
      console.log('\n\nTotal bytes:', total)
      res.destroy()
      process.exit(0)
    })
  },
)
req.on('error', (e) => { console.error('ERR:', e.message); process.exit(1) })
req.setTimeout(3000, () => { req.destroy(); console.log('Timeout'); process.exit(1) })
req.end()
