<template>
  <slot v-if="!hasError" name="default" />
  <div v-else class="error-boundary">
    <slot name="error" :error="capturedError" :retry="retry" :go-home="goHome">
      <el-result
        :icon="isNetworkError ? 'warning' : 'error'"
        :title="isNetworkError ? '网络连接异常' : '页面加载出错'"
        :sub-title="isNetworkError ? '网络连接已断开，请检查网络后重试' : '组件渲染时发生错误，请刷新页面重试'"
      >
        <template #extra>
          <el-button type="primary" @click="retry">重试</el-button>
          <el-button @click="goHome">返回首页</el-button>
        </template>
      </el-result>
    </slot>
  </div>
</template>

<script setup lang="ts">
import { ref, onErrorCaptured } from 'vue';
import { useRouter } from 'vue-router';
import { logService } from '@/services/logService';
import logger from '@/utils/logger';

const props = withDefaults(defineProps<{
  reportErrors?: boolean;
}>(), {
  reportErrors: true,
});

const emit = defineEmits<{
  (e: 'error', err: Error, info: string): void;
}>();

const hasError = ref(false);
const capturedError = ref<Error | null>(null);
const retryCount = ref(0);
const router = useRouter();

const isNetworkError = ref(false);

const checkIfNetworkError = (err: Error): boolean => {
  const message = err.message?.toLowerCase() || '';
  return (
    message.includes('network') ||
    message.includes('fetch') ||
    message.includes('timeout') ||
    message.includes('err_network') ||
    message.includes('econnrefused') ||
    !navigator.onLine
  );
};

onErrorCaptured((err, instance, info) => {
  hasError.value = true;
  capturedError.value = err;
  isNetworkError.value = checkIfNetworkError(err);
  retryCount.value = 0;

  logger.error('[ErrorBoundary] Caught:', err);
  logger.error('[ErrorBoundary] Component:', instance?.$options?.name || 'Unknown');
  logger.error('[ErrorBoundary] Info:', info);

  if (props.reportErrors) {
    logService.error('[ErrorBoundary] Component error captured', {
      errorMessage: err.message,
      errorStack: err.stack,
      componentName: instance?.$options?.name || instance?.$options?.__name || 'Unknown',
      info,
    }, err);
  }

  emit('error', err, info);

  return false;
});

const retry = () => {
  retryCount.value++;
  hasError.value = false;
  capturedError.value = null;
  isNetworkError.value = false;
};

const goHome = () => {
  hasError.value = false;
  capturedError.value = null;
  isNetworkError.value = false;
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
