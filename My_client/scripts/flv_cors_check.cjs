// 完整检查 FLV 端点的 CORS 头
const http = require('http')

const tests = [
  { name: 'OPTIONS (CORS preflight)', opts: { method: 'OPTIONS', headers: { 'Origin': 'http://115.231.221.70:8082', 'Access-Control-Request-Method': 'GET', 'Access-Control-Request-Headers': 'range' } } },
  { name: 'GET with Origin', opts: { method: 'GET', headers: { 'Origin': 'http://115.231.221.70:8082', 'Range': 'bytes=0-1023' } } },
  { name: 'GET without Origin', opts: { method: 'GET', headers: { 'Range': 'bytes=0-1023' } } },
]

let i = 0
function next() {
  if (i >= tests.length) { process.exit(0) }
  const t = tests[i++]
  console.log('\n=== ' + t.name + ' ===')
  const req = http.request(
    { host: '115.231.221.70', port: 8082, path: '/live/test.flv?key=invalid', ...t.opts },
    (res) => {
      console.log('Status:', res.statusCode)
      console.log('CORS Headers:')
      for (const k in res.headers) {
        if (k.toLowerCase().includes('access-control') || k.toLowerCase().includes('origin')) {
          console.log(`  ${k}: ${res.headers[k]}`)
        }
      }
      console.log('All response headers:')
      for (const k in res.headers) {
        console.log(`  ${k}: ${res.headers[k]}`)
      }
      let total = 0
      res.on('data', (c) => { total += c.length; if (total > 200) { res.destroy() } })
      res.on('end', () => { console.log(`Total: ${total}B`); next() })
      res.on('close', () => next())
    },
  )
  req.on('error', (e) => { console.error('ERR:', e.message); next() })
  req.setTimeout(2000, () => { req.destroy(); console.log('timeout'); next() })
  req.end()
}
next()
