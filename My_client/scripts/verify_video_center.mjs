import { createRequire } from 'module'
import { setTimeout } from 'timers/promises'
const require = createRequire(import.meta.url)
const { chromium } = require('../node_modules/playwright')

const BASE = process.env.BASE || 'http://127.0.0.1:8082'
const STREAM_ID = process.env.STREAM_ID || 'TEST_AUTO_ch1'

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'admin', password: 'admin123' })
  })
  const j = await res.json()
  return j.access_token
}

async function main() {
  const browser = await chromium.launch({ headless: false })
  const context = await browser.newContext({ viewport: { width: 1600, height: 900 } })
  const page = await context.newPage()

  const warnings = []
  page.on('console', msg => {
    const text = msg.text()
    if (text.includes('drop fake-IDR') || text.includes('drop H265 fake-IDR') || text.includes('WebCodecs')) {
      warnings.push(text)
      console.log('[CONSOLE]', text)
    }
  })
  page.on('pageerror', err => console.log('[PAGEERROR]', err.message))

  // Login via UI
  await page.goto(`${BASE}/#/login`, { waitUntil: 'networkidle', timeout: 30000 })
  await page.fill('input[placeholder*="用户名"]', 'admin')
  await page.fill('input[placeholder*="密码"]', 'admin123')
  await page.click('button:has-text("登录")')
  await setTimeout(4000)

  await page.goto(`${BASE}/#/supervision/video-center`, { waitUntil: 'networkidle', timeout: 30000 })
  await setTimeout(6000)

  // Try to select the stream if not auto-playing
  // Just screenshot whatever is rendered
  const screenshotPath = `d:/studying/Codecargo/carptms/My_client/scripts/vc_screenshot_${Date.now()}.png`
  await page.screenshot({ path: screenshotPath, fullPage: false })
  console.log('screenshot saved:', screenshotPath)

  // Also open xiaoyu debug page
  const page2 = await context.newPage()
  const warnings2 = []
  page2.on('console', msg => {
    const text = msg.text()
    if (text.includes('drop fake-IDR') || text.includes('drop H265 fake-IDR') || text.includes('WebCodecs')) {
      warnings2.push(text)
      console.log('[XY CONSOLE]', text)
    }
  })
  await page2.goto(`${BASE}/xiaoyu.html`, { waitUntil: 'networkidle', timeout: 30000 })
  await page2.fill('#streamId', STREAM_ID)
  await page2.click('#btnPlayWs')
  await setTimeout(8000)
  const screenshotPath2 = `d:/studying/Codecargo/carptms/My_client/scripts/xy_screenshot_${Date.now()}.png`
  await page2.screenshot({ path: screenshotPath2, fullPage: false })
  console.log('xiaoyu screenshot saved:', screenshotPath2)

  console.log('\n=== SUMMARY ===')
  console.log('video-center fake-IDR drops:', warnings.filter(x => x.includes('drop fake-IDR')).length)
  console.log('xiaoyu fake-IDR drops:', warnings2.filter(x => x.includes('drop fake-IDR')).length)

  await browser.close()
}

main().catch(e => { console.error(e); process.exit(1) })
