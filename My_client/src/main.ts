import { createApp } from 'vue'
import { createPinia } from 'pinia'
import ElementPlus from 'element-plus'
import 'element-plus/dist/index.css'
import zhCn from 'element-plus/dist/locale/zh-cn.mjs'

import App from './App.vue'
import router from './router'
import { syncService } from './services/syncService'
import { initializeApp } from './services/appInitializer'
import { initPerformanceMonitoring } from './utils/performanceMonitor'
import logger from '@/utils/logger'

/**
 * 修复 Lodash _getRawTag 对 DataView 设置 Symbol.toStringTag 时抛出 TypeError 的问题。
 *
 * 根因：Lodash _getRawTag 执行 value[Symbol.toStringTag] = undefined，
 *       但 Firefox 中 DataView 原型链上 Symbol.toStringTag 是只读的，赋值抛出 TypeError。
 *       虽然 Lodash 内部 try-catch 捕获了异常，但 Firefox 调试器仍会在此处中断。
 *
 * 方案：在 DataView.prototype 上重新定义 Symbol.toStringTag 为可写属性，
 *       这样所有 DataView 实例（无论由谁创建）都不会再抛出异常。
 */
function patchLodashDataViewIssue() {
  const symToStringTag = Symbol.toStringTag
  // 测试当前环境是否需要修复
  try {
    // 故意向 DataView 实例写入只读 Symbol 属性以探测环境：类型系统无法表达此 hack，
    // 预期行为就是 Firefox 招出 TypeError 后进入 catch 分支修补原型
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    ;(new DataView(new ArrayBuffer(1)) as any)[symToStringTag] = undefined
    return // 不报错则无需处理
  } catch {
    // 需要修复
  }

  // 在原型上定义可写的 Symbol.toStringTag，覆盖只读限制
  try {
    Object.defineProperty(DataView.prototype, symToStringTag, {
      value: 'DataView',
      writable: true,
      configurable: true,
      enumerable: false,
    })
  } catch {
    // 定义失败时忽略
  }
}

// 应用启动前立即执行补丁
patchLodashDataViewIssue()

const app = createApp(App)

// 判断是否为无害的第三方库内部错误
function isHarmlessLibraryError(err: unknown): boolean {
  if (err instanceof Error) {
    const msg = err.message?.toLowerCase() || ''
    const stack = err.stack?.toLowerCase() || ''
    return (
      // ResizeObserver 循环错误
      (msg.includes('resizeobserver') && msg.includes('loop completed')) ||
      // Lodash _getRawTag 内部错误（Element Plus 触发）
      msg.includes('symtostringtag') ||
      stack.includes('_getrawtag') ||
      (stack.includes('lodash') &&
        (msg.includes('cannot set properties') || msg.includes('undefined')))
    )
  }
  if (typeof err === 'string') {
    const lower = err.toLowerCase()
    return lower.includes('symtostringtag') || lower.includes('_getrawtag')
  }
  return false
}

app.config.errorHandler = (err, instance, info) => {
  if (isHarmlessLibraryError(err)) return
  logger.error('Vue Runtime Error:', err)
  logger.error(
    'Component Name:',
    instance?.$options?.name || instance?.$options?.__name || 'Unknown',
  )
  logger.error('Current Route:', window.location.hash || router.currentRoute.value.path)
  logger.error('Error Info:', info)
}

app.config.warnHandler = (msg, _instance, trace) => {
  if (import.meta.env.DEV) {
    console.warn('[Vue Warn]', msg, trace)
  }
}

window.addEventListener('unhandledrejection', (event) => {
  if (isHarmlessLibraryError(event.reason)) {
    event.preventDefault()
    return
  }
  logger.error('Unhandled Promise Rejection:', event.reason)
  showErrorToast('应用遇到意外错误，请刷新页面')
})

window.addEventListener('error', (event) => {
  if (isHarmlessLibraryError(event.error || event.message)) {
    event.preventDefault()
    return
  }
  logger.error('Global JavaScript Error:', event.error || event.message)
  logger.error('Location:', event.filename, 'Line:', event.lineno, 'Col:', event.colno)
  showErrorToast('页面脚本错误，请刷新页面重试')
})

/** P1: 轻量错误提示，不依赖 Element Plus（Element Plus 可能未加载） */
function showErrorToast(msg: string) {
  try {
    const el = document.createElement('div')
    el.style.cssText =
      'position:fixed;top:16px;left:50%;transform:translateX(-50%);background:#f56c6c;color:#fff;padding:10px 24px;border-radius:8px;z-index:99999;font-size:14px;box-shadow:0 4px 12px rgba(0,0,0,.3)'
    el.textContent = msg
    document.body.appendChild(el)
    setTimeout(() => el.remove(), 5000)
  } catch {
    /* 忽略 */
  }
}

app.use(createPinia())
app.use(router)
app.use(ElementPlus, {
  locale: zhCn,
})

// P1: 确保应用始终挂载，即使初始化部分失败
initializeApp(app)
  .then(() => {
    initPerformanceMonitoring()
  })
  .catch((error) => {
    logger.error('应用初始化失败:', error)
    // 降级：直接挂载，用户看到基础 UI
    try {
      app.mount('#app')
    } catch {
      /* 已挂载则跳过 */
    }
  })

export { syncService }
