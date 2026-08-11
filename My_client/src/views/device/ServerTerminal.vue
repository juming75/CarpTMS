<template>
  <div class="server-terminal-page">
    <el-card class="info-card" shadow="never">
      <div class="info-row">
        <el-icon class="info-icon"><Monitor /></el-icon>
        <span class="info-title">服务器运维终端</span>
        <el-tag type="success" size="small">Next Terminal</el-tag>
        <span class="info-desc">支持 Linux / Windows / 麒麟系统 | SSH · RDP · SFTP</span>
        <el-alert class="usage-tip" title="使用要点" type="info" :closable="false" show-icon>
          <template #default>
            <ul class="tip-list">
              <li>
                <strong>代码传输：</strong>
                使用 SFTP 文件管理上传代码文件，
                <b>不要直接粘贴大段代码</b>
              </li>
              <li>
                <strong>断线恢复：</strong>
                服务器端执行
                <code>tmux attach -t carptms</code>
                恢复断开会话
              </li>
              <li>
                <strong>大文件：</strong>
                超过 4KB 的内容请用 SFTP 传输，确保代码完整性
              </li>
            </ul>
          </template>
        </el-alert>
      </div>
    </el-card>

    <div class="terminal-wrapper">
      <iframe
        ref="terminalFrame"
        :src="terminalUrl"
        class="terminal-iframe"
        allow="clipboard-read; clipboard-write; fullscreen"
        @load="onIframeLoad"
        @error="onIframeError"
      />
    </div>

    <!-- 连接状态 -->
    <div class="bottom-bar">
      <el-tag :type="connected ? 'success' : 'danger'" size="small">
        {{ connected ? '● 终端已连接' : '○ 连接中...' }}
      </el-tag>
      <el-button size="small" link @click="reloadTerminal">
        <el-icon><Refresh /></el-icon>
        重载终端
      </el-button>
      <el-button size="small" link @click="openFullscreen">
        <el-icon><FullScreen /></el-icon>
        全屏
      </el-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { Monitor, Refresh, FullScreen } from '@element-plus/icons-vue'

const terminalFrame = ref<HTMLIFrameElement | null>(null)
const terminalUrl = ref('/terminal/')
const connected = ref(false)

// 自动拼接当前域名，同域部署无跨域问题
onMounted(() => {
  const base = window.location.origin
  terminalUrl.value = `${base}/terminal/`
})

function onIframeLoad() {
  connected.value = true
}

function onIframeError() {
  connected.value = false
}

function reloadTerminal() {
  connected.value = false
  if (terminalFrame.value) {
    terminalFrame.value.src = terminalUrl.value
  }
}

function openFullscreen() {
  if (terminalFrame.value) {
    if (terminalFrame.value.requestFullscreen) {
      terminalFrame.value.requestFullscreen()
    }
  }
}
</script>

<style scoped>
.server-terminal-page {
  display: flex;
  flex-direction: column;
  height: calc(100vh - 280px);
  gap: 12px;
  padding: 4px;
}

.info-card {
  flex-shrink: 0;
}

.info-card :deep(.el-card__body) {
  padding: 12px 16px;
}

.info-row {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.info-icon {
  font-size: 20px;
  color: #409eff;
}

.info-title {
  font-size: 16px;
  font-weight: 600;
  color: #303133;
}

.info-desc {
  color: #909399;
  font-size: 13px;
  margin-left: 8px;
}

.usage-tip {
  margin-top: 10px;
  width: 100%;
}

.usage-tip :deep(.el-alert__content) {
  width: 100%;
}

.tip-list {
  margin: 4px 0 0 0;
  padding-left: 18px;
  font-size: 13px;
  line-height: 1.8;
}

.tip-list code {
  background: #ecf5ff;
  color: #409eff;
  padding: 1px 6px;
  border-radius: 3px;
  font-size: 12px;
}

.terminal-wrapper {
  flex: 1;
  border: 1px solid #dcdfe6;
  border-radius: 6px;
  overflow: hidden;
  background: #1e1e1e;
}

.terminal-iframe {
  width: 100%;
  height: 100%;
  border: none;
}

.bottom-bar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 6px 0;
}
</style>
