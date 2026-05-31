<template>
  <slot v-if="!hasError" />
  <div v-else class="error-boundary">
    <el-result icon="error" title="页面加载出错" sub-title="组件渲染时发生错误，请刷新页面重试">
      <template #extra>
        <el-button type="primary" @click="reset">刷新页面</el-button>
        <el-button @click="goHome">返回首页</el-button>
      </template>
    </el-result>
  </div>
</template>

<script setup lang="ts">
import { ref, onErrorCaptured } from 'vue';
import { useRouter } from 'vue-router';
import logger from '../utils/logger';

const hasError = ref(false);
const router = useRouter();

onErrorCaptured((err, instance, info) => {
  hasError.value = true;
  logger.error('[ErrorBoundary] Caught:', err);
  logger.error('[ErrorBoundary] Component:', instance?.$options?.name || 'Unknown');
  logger.error('[ErrorBoundary] Info:', info);
  return false;
});

const reset = () => {
  hasError.value = false;
  window.location.reload();
};

const goHome = () => {
  hasError.value = false;
  router.push('/');
};
</script>

<style scoped>
.error-boundary {
  display: flex;
  justify-content: center;
  align-items: center;
  min-height: 400px;
  padding: 40px;
}
</style>
