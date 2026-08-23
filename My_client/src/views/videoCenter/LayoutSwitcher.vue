<template>
  <div class="layout-buttons">
    <el-tooltip
      v-for="opt in layoutOptions"
      :key="opt.count"
      :content="opt.label"
      placement="bottom"
    >
      <button
        class="layout-btn"
        :class="{ active: layout === opt.count }"
        @click="$emit('change', opt.count)"
      >
        <svg viewBox="0 0 20 20" width="20" height="20">
          <rect
            v-for="(r, i) in gridRects(opt.cols, opt.rows)"
            :key="i"
            :x="r.x"
            :y="r.y"
            :width="r.w"
            :height="r.h"
            rx="1"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
          />
        </svg>
      </button>
    </el-tooltip>
  </div>
</template>

<script setup lang="ts">
// 分屏布局切换按钮组（从 VideoCenter.vue 拆出：原 7 组手写 SVG 图标，
// 现按 rows×cols 动态生成网格 rect，视觉效果与原 SVG 一致）
defineProps<{ layout: number }>()
defineEmits<{ (e: 'change', count: number): void }>()

const layoutOptions = [
  { count: 1, cols: 1, rows: 1, label: '1路' },
  { count: 4, cols: 2, rows: 2, label: '4路（2×2）' },
  { count: 6, cols: 3, rows: 2, label: '6路（2×3）' },
  { count: 8, cols: 4, rows: 2, label: '8路（2×4）' },
  { count: 9, cols: 3, rows: 3, label: '9路（3×3）' },
  { count: 16, cols: 4, rows: 4, label: '16路（4×4）' },
  { count: 24, cols: 6, rows: 4, label: '24路（4×6）' },
  { count: 32, cols: 8, rows: 4, label: '32路（4×8）' },
]

/** 在 20×20 viewBox 内按 cols×rows 生成等分网格（单元格间距 1） */
function gridRects(cols: number, rows: number) {
  const gap = 1
  const w = (20 - gap * (cols + 1)) / cols
  const h = (20 - gap * (rows + 1)) / rows
  const rects: Array<{ x: number; y: number; w: number; h: number }> = []
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      rects.push({
        x: +(gap + c * (w + gap)).toFixed(2),
        y: +(gap + r * (h + gap)).toFixed(2),
        w: +w.toFixed(2),
        h: +h.toFixed(2),
      })
    }
  }
  return rects
}
</script>

<style scoped>
.layout-buttons {
  display: flex;
  gap: 4px;
  align-items: center;
}

.layout-btn {
  width: 32px;
  height: 28px;
  border: 1px solid #4a4d55;
  background: #2a2d35;
  color: #909399;
  border-radius: 4px;
  cursor: pointer;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 3px;
  transition: all 0.2s;
}

.layout-btn:hover {
  background: #3a3d45;
  color: #e0e0e0;
}

.layout-btn.active {
  background: #409eff;
  border-color: #409eff;
  color: #fff;
}
</style>
