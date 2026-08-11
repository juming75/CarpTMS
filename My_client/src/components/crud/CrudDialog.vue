<template>
  <el-dialog
    :model-value="visible"
    :title="title"
    :width="width"
    @update:model-value="$emit('update:visible', $event)"
  >
    <slot></slot>
    <template #footer>
      <span class="dialog-footer">
        <el-button @click="$emit('cancel')">取消</el-button>
        <el-button v-if="showConfirmButton" type="primary" @click="$emit('confirm')">
          {{ confirmButtonText }}
        </el-button>
      </span>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
defineProps<{
  // 对话框可见性
  visible: boolean
  // 对话框标题
  title: string
  // 对话框宽度
  width?: string
  // 是否显示确认按钮
  showConfirmButton?: boolean
  // 确认按钮文本
  confirmButtonText?: string
}>()

defineEmits<{
  (e: 'cancel'): void
  (e: 'confirm'): void
  (e: 'update:visible', val: boolean): void
}>()
</script>

<style scoped>
.dialog-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
</style>
