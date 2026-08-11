/**
 * 契约漂移检测（CI contract-drift job 使用）
 *
 * 对比后端 utoipa 实时导出的 OpenAPI 与前端基线 My_client/openapi.json：
 * - paths（端点集合 + 每端点的方法集合）
 * - components.schemas（schema 名称集合 + 各 schema 的字段集合）
 *
 * 任一侧漂移即失败；修复方式：
 *   cd My_server && cargo run --bin export_openapi -- ../My_client/openapi.json
 *   cd My_client && npm run generate:api
 * 然后将更新后的 My_client/openapi.json 与 src/types/generated/api.d.ts 一并提交。
 */
const fs = require('fs')

const exported = JSON.parse(
  fs.readFileSync('My_server/target/openapi_exported.json', 'utf8'),
)
const baseline = JSON.parse(fs.readFileSync('My_client/openapi.json', 'utf8'))

const errors = []

// ---- paths 对比 ----
const exportedPaths = Object.keys(exported.paths || {}).sort()
const baselinePaths = Object.keys(baseline.paths || {}).sort()

for (const p of exportedPaths) {
  if (!baselinePaths.includes(p)) errors.push(`新增端点未同步到前端基线: ${p}`)
}
for (const p of baselinePaths) {
  if (!exportedPaths.includes(p)) errors.push(`基线端点已在后端消失: ${p}`)
}
for (const p of exportedPaths) {
  if (!baseline.paths?.[p]) continue
  const a = Object.keys(exported.paths[p]).sort().join(',')
  const b = Object.keys(baseline.paths[p]).sort().join(',')
  if (a !== b) errors.push(`端点方法集漂移 ${p}: 后端[${a}] vs 基线[${b}]`)
}

// ---- schemas 对比（名称 + 字段集合）----
const exportedSchemas = exported.components?.schemas || {}
const baselineSchemas = baseline.components?.schemas || {}

for (const name of Object.keys(exportedSchemas)) {
  if (!(name in baselineSchemas)) {
    errors.push(`新增 schema 未同步到前端基线: ${name}`)
  }
}
for (const name of Object.keys(baselineSchemas)) {
  if (!(name in exportedSchemas)) {
    errors.push(`基线 schema 已在后端消失: ${name}`)
  }
}
for (const name of Object.keys(exportedSchemas)) {
  if (!(name in baselineSchemas)) continue
  const fieldOf = (s) =>
    JSON.stringify(Object.keys(s?.properties || {}).sort())
  const a = fieldOf(exportedSchemas[name])
  const b = fieldOf(baselineSchemas[name])
  if (a !== b) {
    errors.push(`schema 字段漂移 ${name}: 后端${a} vs 基线${b}`)
  }
}

if (errors.length > 0) {
  console.error(`✗ 契约漂移检测失败（${errors.length} 项）:`)
  for (const e of errors) console.error('  - ' + e)
  console.error(
    '\n修复: cd My_server && cargo run --bin export_openapi -- ../My_client/openapi.json',
  )
  console.error('      cd My_client && npm run generate:api，并提交变更。')
  process.exit(1)
}
console.log(
  `✓ 契约一致: ${exportedPaths.length} paths / ${Object.keys(exportedSchemas).length} schemas`,
)
