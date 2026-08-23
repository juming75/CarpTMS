// 临时 CDP 浏览器验证脚本：登录 → video-center → 点击设备播放 → 截图
import WebSocket from 'ws'
import { spawn } from 'child_process'
import { writeFileSync } from 'fs'

const CDP_PORT = 9333
const BASE = 'http://127.0.0.1:8082'
const PROFILE = 'd:/studying/Codecargo/.chrome-profile-vc'
const SHOT = 'd:/studying/Codecargo/video_center_shot.png'
const chromePath = 'C:/Users/lenovo/AppData/Local/Google/Chrome/Application/chrome.exe'

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))

async function login() {
  const res = await fetch(BASE + '/api/auth/login', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'admin', password: 'admin123' }),
  })
  const j = await res.json()
  const token = j.access_token || j.token || j.data?.access_token
  if (!token) throw new Error('login failed: ' + JSON.stringify(j).slice(0, 200))
  return token
}

// 简单的 CDP 客户端
class CDP {
  constructor(url) { this.ws = new WebSocket(url); this.id = 0; this.pending = new Map() }
  async open() {
    await new Promise((res, rej) => { this.ws.on('open', res); this.ws.on('error', rej) })
    this.ws.on('message', (d) => {
      const m = JSON.parse(d.toString())
      if (m.id && this.pending.has(m.id)) { this.pending.get(m.id)(m); this.pending.delete(m.id) }
    })
  }
  send(method, params = {}) {
    const id = ++this.id
    this.ws.send(JSON.stringify({ id, method, params }))
    return new Promise((res) => this.pending.set(id, res))
  }
  async evalExpr(expr) {
    const r = await this.send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true })
    if (r.result?.exceptionDetails) throw new Error('eval error: ' + JSON.stringify(r.result.exceptionDetails).slice(0, 300))
    return r.result?.result?.value
  }
  close() { this.ws.close() }
}

async function main() {
  const token = await login()
  console.log('login OK, token len =', token.length)

  // 启动 headless Chrome
  const chrome = spawn(chromePath, [
    '--headless=new', `--remote-debugging-port=${CDP_PORT}`, `--user-data-dir=${PROFILE}`,
    '--no-first-run', '--autoplay-policy=no-user-gesture-required',
    '--window-size=1600,900', 'about:blank',
  ], { stdio: 'ignore' })
  await sleep(3000)

  // 创建 target（about:blank）
  const res = await fetch(`http://127.0.0.1:${CDP_PORT}/json/new?url=about:blank`, { method: 'PUT' })
  const target = await res.json()
  console.log('target:', target.id)

  const cdp = new CDP(target.webSocketDebuggerUrl)
  await cdp.open()
  await cdp.send('Page.enable')
  await cdp.send('Runtime.enable')

  // 先导航到登录页建立同源
  await cdp.send('Page.navigate', { url: BASE + '/#/login' })
  await cdp.evalExpr(`new Promise(r => { if (document.readyState === 'complete') r('ready'); else window.addEventListener('load', () => r('loaded'), { once: true }) })`)
  await sleep(3000)

  // 注入 token 到 localStorage（模拟已登录）
  await cdp.evalExpr(`localStorage.setItem('token', ${JSON.stringify(token)}); localStorage.setItem('access_token', ${JSON.stringify(token)}); localStorage.setItem('accessToken', ${JSON.stringify(token)}); 'ok'`)

  // 导航到 video-center
  await cdp.send('Page.navigate', { url: BASE + '/#/supervision/video-center' })
  await sleep(9000)

  const title = await cdp.evalExpr('document.title')
  console.log('page title:', title)

  // 检查设备树节点
  const treeInfo = await cdp.evalExpr(`(() => {
    const nodes = [...document.querySelectorAll('.el-tree-node__content')]
    return nodes.map(n => n.textContent.trim().slice(0, 60))
  })()`)
  console.log('tree nodes:', JSON.stringify(treeInfo).slice(0, 500))

  // 点击底部车辆表格中的"视频"按钮（最可靠触发 playVehicle）
  const clicked = await cdp.evalExpr(`(() => {
    const btns = [...document.querySelectorAll('.el-button span')]
    const target = btns.find(n => n.textContent.trim() === '视频')
    if (!target) return 'no-video-btn'
    target.closest('button').dispatchEvent(new MouseEvent('click', { bubbles: true }))
    return 'clicked video btn'
  })()`)
  console.log('click result:', clicked)

  // 等待播放（含 WS 连接 + keyframe + 解码 + 出画面）
  await sleep(18000)

  // 检查视频格状态
  const cellState = await cdp.evalExpr(`(() => {
    const cells = [...document.querySelectorAll('.video-cell')]
    return cells.map(c => ({
      hasVideo: !!c.querySelector('video'),
      hasCanvas: !!c.querySelector('canvas'),
      text: c.textContent.trim().slice(0, 50),
    }))
  })()`)
  console.log('cell states:', JSON.stringify(cellState).slice(0, 600))

  // 截图
  const shot = await cdp.send('Page.captureScreenshot', { format: 'png' })
  writeFileSync(SHOT, Buffer.from(shot.result.data, 'base64'))
  console.log('screenshot saved:', SHOT)

  cdp.close()
  chrome.kill()
}

main().then(() => process.exit(0)).catch((e) => { console.error('FATAL:', e.message); process.exit(1) })
