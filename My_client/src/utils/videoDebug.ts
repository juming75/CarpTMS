/**
 * 视频链路调试日志开关（技术债治理：收敛散落的 v5/v9/v14 编号式 console 日志）
 *
 * 默认关闭；现场排障时在浏览器 console 执行 localStorage.setItem('videoDebug','1')
 * 并刷新页面即可开启全量视频链路诊断日志。
 */

let cached: boolean | null = null

export function isVideoDebug(): boolean {
  if (cached !== null) return cached
  try {
    cached = typeof localStorage !== 'undefined' && localStorage.getItem('videoDebug') === '1'
  } catch {
    cached = false
  }
  return cached
}

/** 调试级日志：仅 videoDebug 开启时输出 */
export function vlog(...args: unknown[]): void {
  // 日志底座：本模块即视频链路调试开关的唯一 console 出口（已在文件头注释说明用途）
  // eslint-disable-next-line no-console
  if (isVideoDebug()) console.log('[VideoDebug]', ...args)
}

/** 调试级警告：仅 videoDebug 开启时输出 */
export function vwarn(...args: unknown[]): void {
  if (isVideoDebug()) console.warn('[VideoDebug]', ...args)
}
