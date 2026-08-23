#!/usr/bin/env node
/** check_exe.mjs — 检查 exe 中是否包含关键函数/字符串 */
import fs from 'node:fs'

const path = 'D:/studying/Codecargo/carptms/My_server/target/debug/carptms_server.exe'
const buf = fs.readFileSync(path)
const utf8 = buf.toString('utf8')
const utf16 = buf.toString('utf16le')

const targets = [
  'merge_consecutive_start_codes',
  'CARPTMS_RAW_DUMP_DIR',
  'VSM-xiaoyu-KEY',
  'VSM-xiaoyu-PARAM',
  'consecutive start code',
  'merge_consecutive',
]
for (const t of targets) {
  const inUtf8 = utf8.includes(t)
  const inUtf16 = utf16.includes(t)
  console.log(`${inUtf8 || inUtf16 ? 'FOUND' : 'MISSING'}: "${t}" (utf8=${inUtf8}, utf16=${inUtf16})`)
}
console.log(`exe size: ${buf.length}`)
