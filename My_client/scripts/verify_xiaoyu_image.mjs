import { chromium } from 'playwright'
import { setTimeout } from 'timers/promises'

const BASE = 'http://127.0.0.1:8082'
const STREAM_ID = process.env.STREAM_ID || '99900000001_ch1'

async function login(page) {
  await page.goto(`${BASE}/#/login`, { waitUntil: 'networkidle', timeout: 30000 })
  await page.fill('input[placeholder*="用户名"]', 'admin')
  await page.fill('input[placeholder*="密码"]', 'admin123')
  await page.click('button:has-text("登录")')
  await setTimeout(4000)
}

async function main() {
  const browser = await chromium.launch({ headless: false })
  const context = await browser.newContext({ viewport: { width: 1600, height: 900 } })
  const page = await context.newPage()

  const logs = []
  page.on('console', msg => {
    const text = msg.text()
    if (text.includes('drop fake-IDR') || text.includes('VideoDecoder') || text.includes('configured') || text.includes('Decoding') || text.includes('pending')) {
      logs.push(text)
      console.log('[CONSOLE]', text)
    }
  })

  await login(page)
  await page.goto(`${BASE}/xiaoyu.html`, { waitUntil: 'networkidle', timeout: 30000 })
  await page.fill('#streamId', STREAM_ID)
  await page.click('#btnPlayWs')

  // Wait long enough for first decoded frame
  await setTimeout(12000)

  const screenshotPath = `d:/studying/Codecargo/carptms/My_client/scripts/xy_image_${Date.now()}.png`
  await page.screenshot({ path: screenshotPath, fullPage: false })
  console.log('screenshot saved:', screenshotPath)

  // Evaluate decoder state
  const state = await page.evaluate(() => ({
    framesOut: window.framesOut ?? 'N/A',
    configured: window.configured ?? 'N/A',
    spsLen: window.sps?.length ?? 0,
    ppsLen: window.pps?.length ?? 0,
  }))
  console.log('page state:', state)
  console.log('drop fake-IDR count:', logs.filter(x => x.includes('drop fake-IDR')).length)

  await setTimeout(5000)
  await browser.close()
}

main().catch(e => { console.error(e); process.exit(1) })
