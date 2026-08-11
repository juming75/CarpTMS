<template>
  <el-config-provider :locale="zhCn">
    <div id="app">
      <transition name="offline-slide">
        <div v-if="!isOnline" class="offline-banner">
          <el-icon><WarningFilled /></el-icon>
          <span>网络连接已断开，部分功能可能不可用</span>
        </div>
      </transition>
      <ErrorBoundary>
        <Suspense>
          <router-view />
          <template #fallback>
            <div class="loading-skeleton">
              <el-skeleton :rows="8" animated />
            </div>
          </template>
        </Suspense>
      </ErrorBoundary>
    </div>
  </el-config-provider>
</template>

<script setup lang="ts">
import { onMounted, watch } from 'vue'
import { ElNotification } from 'element-plus'
import { WarningFilled } from '@element-plus/icons-vue'
import zhCn from 'element-plus/dist/locale/zh-cn.mjs'
import ErrorBoundary from './components/ErrorBoundary.vue'
import { useNetworkStatus } from './composables/useNetworkStatus'
import { logger } from './utils/logger'

const { isOnline } = useNetworkStatus()

let offlineNotification: ReturnType<typeof ElNotification> | null = null

watch(isOnline, (online, wasOnline) => {
  if (!online && wasOnline) {
    offlineNotification = ElNotification({
      title: '网络断开',
      message: '网络连接已断开，部分功能可能不可用',
      type: 'warning',
      duration: 0,
    })
  } else if (online && !wasOnline) {
    if (offlineNotification) {
      offlineNotification.close()
      offlineNotification = null
    }
    ElNotification({
      title: '网络恢复',
      message: '网络连接已恢复',
      type: 'success',
      duration: 3000,
    })
  }
})

onMounted(() => {
  logger.debug('CarpTMS Client started')
})
</script>

<style>
* {
  margin: 0;
  padding: 0;
  box-sizing: border-box;
}

html,
body,
#app {
  width: 100%;
  height: 100%;
  font-family: 'Microsoft YaHei', 'Segoe UI', sans-serif;
}

#app {
  background: #f0f2f5;
}

.offline-banner {
  position: fixed;
  top: 0;
  left: 0;
  right: 0;
  z-index: 9999;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 8px 16px;
  background: #e6a23c;
  color: #fff;
  font-size: 14px;
  font-weight: 500;
}

.offline-slide-enter-active,
.offline-slide-leave-active {
  transition:
    transform 0.3s ease,
    opacity 0.3s ease;
}

.offline-slide-enter-from,
.offline-slide-leave-to {
  transform: translateY(-100%);
  opacity: 0;
}

.loading-skeleton {
  padding: 40px;
  max-width: 800px;
  margin: 0 auto;
}
</style>
