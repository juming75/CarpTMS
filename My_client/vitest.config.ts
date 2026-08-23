/// <reference types="vitest" />
import { defineConfig } from 'vite'

/**
 * vitest 配置 —— 单元测试 + golden test
 *
 * 【2026-08-22 建立】锁定今天 MSE 修复的 byte-exact 格式：
 *   - mp4Muxer 输出 ftyp/avc1/avcC/mvhd/tkhd/stbl 全字节
 *   - 这些 box 偏移任何 1 字节改动都会让 Chrome 报
 *     CHUNK_DEMUXER_ERROR_APPEND_FAILED 导致 HTTP 黑屏
 *
 * 跑测命令：npm test (单次) / npm run test:watch (监听) / npm run coverage
 */
export default defineConfig({
  test: {
    globals: true,
    environment: 'node',
    include: ['src/**/*.test.ts', 'src/**/__tests__/**/*.test.ts'],
    coverage: {
      provider: 'v8',
      reporter: ['text', 'html', 'json'],
      include: ['src/utils/mp4Muxer.ts', 'src/utils/h264Player.ts', 'src/utils/xiaoyuPlayer.ts'],
      exclude: ['src/**/*.d.ts', 'src/utils/__tests__/**'],
      thresholds: {
        lines: 60,
        functions: 60,
        statements: 60,
        branches: 50,
      },
    },
  },
})
