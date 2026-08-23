<template>
  <div class="video-monitor-container">
    <!-- 顶部工具栏 -->
    <div class="monitor-toolbar">
      <!-- 左侧：设备统计 -->
      <div class="toolbar-left">
        <div class="device-stats">
          <el-tag type="info" size="small">全部 {{ totalDevices }}</el-tag>
          <el-tag type="success" size="small">在线 {{ onlineDevices }}</el-tag>
          <el-tag type="info" size="small">离线 {{ offlineDevices }}</el-tag>
          <el-tag type="warning" size="small">关注 {{ starredDevices }}</el-tag>
        </div>
      </div>

      <!-- 中间：分屏布局 -->
      <div class="toolbar-center">
        <LayoutSwitcher :layout="layout" @change="setLayout" />

        <!-- 功能按钮 -->
        <div class="function-buttons">
          <!-- 关闭/打开所有视频切换按钮 -->
          <el-tooltip
            :content="allStreamsClosed ? '打开所有视频' : '关闭所有视频'"
            placement="bottom"
          >
            <button
              class="func-btn danger"
              :class="{ active: !allStreamsClosed }"
              @click="toggleAllStreams"
            >
              <el-icon>
                <Close v-if="!allStreamsClosed" />
                <VideoCamera v-else />
              </el-icon>
              {{ allStreamsClosed ? '打开' : '关闭' }}
            </button>
          </el-tooltip>
          <!-- 视频/音频/混合模式切换按钮 -->
          <el-tooltip :content="`流媒体模式: ${streamModeLabel}`" placement="bottom">
            <button class="func-btn mode-btn" @click="toggleStreamMode">
              <el-icon>
                <VideoCamera v-if="streamMode === 'video'" />
                <Microphone v-else-if="streamMode === 'audio'" />
                <Connection v-else />
              </el-icon>
              {{ streamModeLabel }}
            </button>
          </el-tooltip>
          <el-tooltip content="语音对讲" placement="bottom">
            <button class="func-btn" :class="{ active: talkEnabled }" @click="toggleTalk">
              <el-icon><Microphone /></el-icon>
              对讲
            </button>
          </el-tooltip>
          <el-tooltip content="轮巡播放" placement="bottom">
            <button class="func-btn" :class="{ active: tourEnabled }" @click="toggleTour">
              <el-icon><RefreshRight /></el-icon>
              轮巡
            </button>
          </el-tooltip>
          <!-- ★ [4 路同时解锁] 一键播放所有 cell：HTTP 下 autoplay 被阻止时强制 user gesture 触发 -->
          <el-tooltip content="一键播放所有视频 (autoplay 被浏览器阻止时使用)" placement="bottom">
            <button class="func-btn primary" @click="playAllCells">
              <el-icon><VideoPlay /></el-icon>
              全部播放
            </button>
          </el-tooltip>
          <el-tooltip content="360度全景" placement="bottom">
            <button class="func-btn" @click="openPanorama">
              <el-icon><Aim /></el-icon>
              360
            </button>
          </el-tooltip>
          <el-tooltip content="全屏显示" placement="bottom">
            <button class="func-btn" @click="toggleFullscreen">
              <el-icon><FullScreen /></el-icon>
              全屏
            </button>
          </el-tooltip>
        </div>
      </div>

      <!-- 右侧：搜索和刷新 -->
      <div class="toolbar-right">
        <el-input
          v-model="searchText"
          placeholder="搜索车牌号/设备号/组织机构"
          clearable
          size="small"
          class="search-input"
          @keyup.enter="handleSearch"
        >
          <template #prefix>
            <el-icon><Search /></el-icon>
          </template>
        </el-input>
        <el-button size="small" :icon="Refresh" @click="refreshDevices" />
      </div>
    </div>

    <!-- 主内容区 -->
    <div class="monitor-main">
      <!-- 左侧设备树 -->
      <div class="device-tree-panel" :class="{ collapsed: treeCollapsed }">
        <div class="tree-header">
          <span>设备列表</span>
          <el-icon class="collapse-btn" @click="treeCollapsed = !treeCollapsed">
            <DArrowLeft v-if="!treeCollapsed" />
            <DArrowRight v-else />
          </el-icon>
        </div>
        <el-tree
          v-if="deviceTree.length > 0"
          :data="deviceTree"
          :props="treeProps"
          node-key="id"
          default-expand-all
          :current-node-key="currentNodeKey"
          :expand-on-click-node="true"
          :highlight-current="true"
          class="custom-tree"
          @node-click="handleTreeNodeClick"
        >
          <template #default="{ node, data }">
            <span class="tree-node-content" @click.stop="handleTreeNodeClick(data)">
              <!-- 复选框 -->
              <el-checkbox
                v-if="data.type === 'device'"
                :model-value="selectedDevices.includes(data.id)"
                @change="(val: boolean) => toggleDeviceSelect(data, val)"
                @click.stop
              />
              <!-- 图标 -->
              <el-icon v-if="data.type === 'org'" :size="14" color="#909399">
                <OfficeBuilding />
              </el-icon>
              <el-icon
                v-else-if="data.type === 'group'"
                :size="14"
                :color="data.status === 'online' ? '#67c23a' : '#909399'"
              >
                <Van />
              </el-icon>
              <el-icon v-else-if="data.status === 'online'" :size="14" color="#67c23a">
                <VideoCamera />
              </el-icon>
              <el-icon v-else :size="14" color="#909399"><VideoCamera /></el-icon>
              <!-- 名称 -->
              <span class="node-label" :title="node.label">{{ node.label }}</span>
              <!-- 状态标签 -->
              <span v-if="data.type === 'device'" class="node-status">
                <span class="status-dot" :class="data.status"></span>
                <span class="status-text">{{ data.status === 'online' ? '活跃' : '空闲' }}</span>
              </span>
              <span v-else-if="data.type === 'group'" class="node-status">
                <span class="status-dot" :class="data.status"></span>
                <span class="status-text">{{ data.status === 'online' ? '在线' : '离线' }}</span>
              </span>
              <span v-else-if="data.type === 'org'" class="node-count">
                ({{ data.count || 0 }})
              </span>
            </span>
          </template>
        </el-tree>
      </div>

      <!-- 中间视频区域 -->
      <div class="video-area">
        <!-- 视频网格 -->
        <div class="video-grid" :class="`grid-${layout}`">
          <div
            v-for="i in layout"
            :key="i"
            class="video-cell"
            :class="{
              active: videoSlots[i - 1]?.device,
              selected: selectedCell === i - 1,
              hasAlarm: videoSlots[i - 1]?.hasAlarm,
            }"
            @click="selectCell(i - 1)"
            @dblclick="toggleCellFullscreen(i - 1)"
          >
            <!-- 有视频 -->
            <div class="cell-content" :class="{ hidden: !videoSlots[i - 1]?.device }">
              <div class="cell-header">
                <span class="cell-index">{{ i }}</span>
                <span class="cell-title">{{ videoSlots[i - 1]?.device?.name }}</span>
                <span v-if="videoSlots[i - 1]?.channel != null" class="cell-channel">
                  CH{{ videoSlots[i - 1].channel }}
                </span>
                <div class="cell-actions">
                  <el-icon class="action-icon" title="截图" @click.stop="captureSnapshot(i - 1)">
                    <Camera />
                  </el-icon>
                  <el-icon
                    class="action-icon"
                    :title="videoSlots[i - 1].isRecording ? '停止录制' : '开始录制'"
                    @click.stop="toggleRecording(i - 1)"
                  >
                    <VideoCamera v-if="!videoSlots[i - 1].isRecording" />
                    <VideoPause v-else />
                  </el-icon>
                  <el-icon
                    class="action-icon"
                    :title="videoSlots[i - 1].muted ? '开启声音' : '静音'"
                    @click.stop="toggleAudio(i - 1)"
                  >
                    <Microphone v-if="!videoSlots[i - 1].muted" />
                    <Mute v-else />
                  </el-icon>
                  <el-icon
                    class="action-icon"
                    title="历史回放"
                    @click.stop="openHistoryDialog(videoSlots[i - 1].device)"
                  >
                    <Clock />
                  </el-icon>
                  <el-icon
                    class="action-icon"
                    title="移除"
                    @click.stop="(e: MouseEvent) => { e.stopPropagation(); removeFromCell(i - 1); }"
                  >
                    <Close />
                  </el-icon>
                </div>
              </div>
              <div class="cell-player">
                <canvas
                  :ref="(el) => setCanvasRef(i - 1, el)"
                  class="player-canvas"
                  :class="{ hidden: !videoSlots[i - 1].device }"
                  @click="onCellClick(i - 1)"
                ></canvas>
                <!-- ★ [HTTP autoplay 修复] MSE 视频被 autoplay 阻止时显示可见播放按钮 -->
                <div
                  v-if="videoSlots[i - 1].device && videoSlots[i - 1].needsUserPlay"
                  class="player-play-overlay"
                  @click="onCellClick(i - 1)"
                >
                  <div class="play-button-circle">
                    <svg viewBox="0 0 80 80" width="80" height="80">
                      <circle cx="40" cy="40" r="38" fill="rgba(0,0,0,0.65)" stroke="rgba(255,255,255,0.8)" stroke-width="2" />
                      <path d="M32 22 L60 40 L32 58 Z" fill="rgba(255,255,255,0.95)" />
                    </svg>
                  </div>
                  <div class="play-hint">点击播放 (autoplay 被浏览器阻止)</div>
                </div>
                <div v-if="!videoSlots[i - 1].device" class="player-placeholder">
                  <svg viewBox="0 0 80 80" width="60" height="60" class="channel-logo">
                    <circle
                      cx="40"
                      cy="40"
                      r="35"
                      fill="none"
                      stroke="rgba(255,255,255,0.6)"
                      stroke-width="2"
                    />
                    <path d="M30 25 L55 40 L30 55 Z" fill="rgba(255,255,255,0.6)" />
                    <circle
                      cx="40"
                      cy="40"
                      r="28"
                      fill="none"
                      stroke="rgba(255,255,255,0.3)"
                      stroke-width="1"
                    />
                  </svg>
                  <span v-if="videoSlots[i - 1].connecting" class="connecting-text">连接中...</span>
                  <span v-else-if="videoSlots[i - 1].signalLost" class="error-text">信号丢失</span>
                  <span v-else class="waiting-text">等待视频流</span>
                </div>
                <!-- 录制指示 -->
                <div v-if="videoSlots[i - 1].isRecording" class="recording-badge">
                  <span class="rec-dot"></span>
                  REC
                </div>
                <!-- 告警指示 -->
                <div v-if="videoSlots[i - 1].hasAlarm" class="alarm-badge">
                  <el-icon><Warning /></el-icon>
                  {{ videoSlots[i - 1].alarmCount }}
                </div>
                <!-- [黑屏诊断] 后端流状态徽标：黑屏时直接告知卡在哪一环 -->
                <div
                  v-if="
                    videoSlots[i - 1].device &&
                    videoSlots[i - 1].streamActive &&
                    videoSlots[i - 1].diagnosis &&
                    videoSlots[i - 1].diagnosis !== 'ok'
                  "
                  class="diagnosis-badge"
                >
                  {{ diagnosisText(videoSlots[i - 1]) }}
                </div>
              </div>
              <div class="cell-footer">
                <span class="cell-time">{{ currentTime }}</span>
                <span
                  v-if="videoSlots[i - 1].fps || videoSlots[i - 1].diagnosisFps"
                  class="cell-stats"
                >
                  {{ (videoSlots[i - 1].fps || videoSlots[i - 1].diagnosisFps || 0).toFixed(0)
                  }}FPS
                </span>
                <!-- [视频调试] 收到的数据统计 -->
                <span v-if="videoSlots[i - 1].rxFrames" class="cell-rx">
                  <span class="rx-nal">{{ videoSlots[i - 1].lastNalType || '-' }}</span>
                  <span class="rx-frames">{{ videoSlots[i - 1].rxFrames }}</span>帧
                  <span class="rx-fps">{{ videoSlots[i - 1].rxFps }}</span>fps
                  <span class="rx-bytes">{{ formatRxBytes(videoSlots[i - 1].rxBytes) }}</span>
                </span>
              </div>
            </div>
            <!-- 空槽位 -->
            <div
              v-if="!videoSlots[i - 1]?.device"
              class="cell-empty"
              @click="showCellPicker(i - 1)"
            >
              <svg viewBox="0 0 40 40" width="32" height="32" class="empty-icon">
                <rect
                  x="4"
                  y="4"
                  width="32"
                  height="32"
                  rx="4"
                  fill="none"
                  stroke="#555"
                  stroke-width="2"
                  stroke-dasharray="4,4"
                />
                <line x1="20" y1="14" x2="20" y2="26" stroke="#555" stroke-width="2" />
                <line x1="14" y1="20" x2="26" y2="20" stroke="#555" stroke-width="2" />
              </svg>
              <span>双击或点击添加视频</span>
            </div>
          </div>
        </div>

        <!-- 底部标签栏 -->
        <div class="bottom-tabs">
          <el-tabs v-model="activeTab" class="monitor-tabs">
            <el-tab-pane label="车辆监控" name="monitor">
              <el-table
                :data="monitoredVehicles"
                stripe
                size="small"
                class="monitor-table"
                :max-height="100"
              >
                <el-table-column type="index" label="序号" width="50" />
                <el-table-column prop="plateNumber" label="车牌" width="100" />
                <el-table-column prop="status" label="车辆状态" width="90">
                  <template #default="{ row }">
                    <el-tag :type="row.status === 'online' ? 'success' : 'info'" size="small">
                      {{ row.status === 'online' ? '在线' : '离线' }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column prop="locStatus" label="定位状态" width="90">
                  <template #default="{ row }">
                    <el-tag :type="row.locStatus === '已定位' ? 'success' : 'danger'" size="small">
                      {{ row.locStatus || '未定位' }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column label="操作" width="150">
                  <template #default="{ row }">
                    <el-button link type="primary" size="small" @click="playVehicle(row)">
                      视频
                    </el-button>
                    <el-button link type="primary" size="small" @click="locateVehicle(row)">
                      定位
                    </el-button>
                    <el-button link type="primary" size="small" @click="sendCommand(row)">
                      指令
                    </el-button>
                  </template>
                </el-table-column>
              </el-table>
            </el-tab-pane>
            <el-tab-pane label="报警信息" name="alarm">
              <el-table
                :data="alarmList"
                stripe
                size="small"
                class="monitor-table"
                :max-height="100"
              >
                <el-table-column type="index" label="序号" width="50" />
                <el-table-column prop="time" label="报警时间" width="160" />
                <el-table-column prop="plateNumber" label="车牌号" width="100" />
                <el-table-column prop="alarmType" label="报警类型" width="120">
                  <template #default="{ row }">
                    <el-tag :type="getAlarmTypeColor(row.alarmType)" size="small">
                      {{ row.alarmType }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column prop="content" label="报警内容" min-width="200" />
                <el-table-column prop="status" label="处理状态" width="80">
                  <template #default="{ row }">
                    <el-tag :type="row.status === '已处理' ? 'success' : 'danger'" size="small">
                      {{ row.status }}
                    </el-tag>
                  </template>
                </el-table-column>
              </el-table>
            </el-tab-pane>
            <el-tab-pane label="媒体文件" name="media">
              <div class="media-panel">
                <el-empty description="暂无媒体文件" />
              </div>
            </el-tab-pane>
            <!-- [视频调试] 底部调试数据面板：只显示当前选中格子的收到数据 -->
            <el-tab-pane label="视频调试" name="debug">
              <div class="debug-panel">
                <div class="debug-panel-header">
                  <span class="debug-target">
                    {{
                      debugTargetName ||
                      (selectedCell != null && selectedCell >= 0
                        ? `格子 ${selectedCell + 1}`
                        : '未选中格子（点击任意视频格子上方画面选中）')
                    }}
                  </span>
                  <div class="debug-actions">
                    <span v-if="debugSlot" class="debug-live">
                      <span class="live-dot" :class="{ active: debugSlot.streamActive }"></span>
                      {{ debugSlot.streamActive ? '收流中' : '未连接' }}
                    </span>
                    <el-button link type="primary" size="small" @click="clearDebugLogs">清空</el-button>
                  </div>
                </div>
                <div class="debug-summary" v-if="debugSlot">
                  <div class="summary-item">
                    <span class="label">帧数</span>
                    <span class="value">{{ debugSlot.rxFrames }}</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">音频帧</span>
                    <span class="value">{{ debugSlot.rxAudioFrames }}</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">字节</span>
                    <span class="value">{{ formatRxBytes(debugSlot.rxBytes) }}</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">接收fps</span>
                    <span class="value">{{ debugSlot.rxFps }}</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">最近NAL</span>
                    <span class="value">{{ debugSlot.lastNalType || '-' }}</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">最近大小</span>
                    <span class="value">{{ debugSlot.lastFrameSize }}B</span>
                  </div>
                  <div class="summary-item">
                    <span class="label">编码</span>
                    <span class="value">{{ debugSlot.videoCodec || '-' }}</span>
                  </div>
                </div>
                <div class="debug-logs" ref="debugLogsRef">
                  <div v-if="!debugLogs.length" class="debug-empty">暂无日志（视频播放后自动记录）</div>
                  <div v-for="(log, idx) in debugLogs" :key="idx" class="debug-log-line">
                    {{ log }}
                  </div>
                </div>
              </div>
            </el-tab-pane>
          </el-tabs>
        </div>
      </div>

      <!-- 右侧地图面板 -->
      <div class="map-panel" :class="{ collapsed: mapCollapsed }">
        <div class="map-header">
          <span>实时定位</span>
          <el-icon class="collapse-btn" @click="mapCollapsed = !mapCollapsed">
            <DArrowRight v-if="!mapCollapsed" />
            <DArrowLeft v-else />
          </el-icon>
        </div>
        <div class="map-container">
          <!-- 真实天地图 -->
          <div ref="videoMapContainer" class="video-map-real"></div>
          <!-- 选中的车辆信息浮窗 -->
          <div v-if="selectedVehicleInfo" class="vehicle-info-card">
            <div class="card-header">
              <el-icon :size="24" color="#409eff"><Van /></el-icon>
              <span class="card-title">{{ selectedVehicleInfo.name }}</span>
              <el-tag
                size="small"
                :type="selectedVehicleInfo.status === 'online' ? 'success' : 'info'"
              >
                {{ selectedVehicleInfo.status === 'online' ? '在线' : '离线' }}
              </el-tag>
              <el-icon class="close-btn" @click="selectedVehicleInfo = null"><Close /></el-icon>
            </div>
            <div class="card-body">
              <div class="info-row">
                <span class="info-label">从业人员</span>
                <span class="info-value">{{ selectedVehicleInfo.driver || '未绑定' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">车辆状态</span>
                <span class="info-value">{{ selectedVehicleInfo.vehicleStatus || '未知' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">通信信号</span>
                <span class="info-value">{{ selectedVehicleInfo.signal || '未获取' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">通信时间</span>
                <span class="info-value">{{ selectedVehicleInfo.commTime || '--' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">设备号</span>
                <span class="info-value">{{ selectedVehicleInfo.deviceNo || '--' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">油量</span>
                <span class="info-value">{{ selectedVehicleInfo.fuel || '--' }}</span>
              </div>
              <div class="info-row">
                <span class="info-label">组织</span>
                <span class="info-value">{{ selectedVehicleInfo.org || '--' }}</span>
              </div>
            </div>
            <div class="card-actions">
              <el-button size="small" type="primary" @click="playVehicle(selectedVehicleInfo)">
                视频
              </el-button>
              <el-button size="small" @click="sendCommand(selectedVehicleInfo)">指令</el-button>
              <el-button size="small" @click="viewHistory(selectedVehicleInfo)">轨迹</el-button>
            </div>
          </div>
        </div>
      </div>
      <!-- 地图底部工具栏 -->
      <div class="map-toolbar">
        <el-button-group size="small">
          <el-tooltip content="清空" placement="top">
            <el-button :icon="Delete" @click="clearMapMarkers" />
          </el-tooltip>
          <el-tooltip content="导出" placement="top">
            <el-button :icon="Download" @click="exportMapData" />
          </el-tooltip>
        </el-button-group>
        <el-button-group size="small">
          <el-tooltip content="消控" placement="top">
            <el-button :icon="Bell" />
          </el-tooltip>
          <el-tooltip content="导出" placement="top">
            <el-button :icon="Download" />
          </el-tooltip>
        </el-button-group>
        <el-icon class="setting-icon" @click="showMapSettings"><Setting /></el-icon>
      </div>
    </div>
  </div>

  <!-- 发送指令对话框（已抽离为独立子组件） -->
  <CommandDialog
    v-model="showCommandDialog"
    :target="commandTarget"
    :vehicle-id="commandVehicleId"
  />

  <!-- 历史回放对话框（已抽离为独立子组件） -->
  <HistoryPlaybackDialog
    ref="historyDialogRef"
    v-model="showHistoryDialog"
    :vehicle-name="historyTargetName"
    :stream-id="historyTargetStreamId"
    @play="onHistoryPlay"
  />
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import {
  Close,
  Microphone,
  Mute,
  Refresh,
  RefreshRight,
  Search,
  FullScreen,
  Aim,
  Van,
  OfficeBuilding,
  DArrowLeft,
  DArrowRight,
  Camera,
  VideoCamera,
  VideoPlay,
  VideoPause,
  Warning,
  Delete,
  Download,
  Bell,
  Setting,
  Connection,
  Link,
  Monitor,
  DataLine,
  Clock,
} from '@element-plus/icons-vue'
import { ElMessage } from 'element-plus'
import { videoApi, trackingApi } from '@/api'
import { logger } from '@/utils/logger'
import { H264DecoderPool, type VideoCodec } from '@/utils/h264Player'
import { type TreeNode, type VideoDeviceInfo } from '@/utils/videoDeviceTree'
import { vlog, vwarn } from '@/utils/videoDebug'

// VideoCenter 拆分模块（巨型文件治理第二轮）
import {
  createEmptySlot,
  detectDeviceChannel,
  rewritePlayUrl,
  appendWsToken,
  type VideoSlot,
} from './videoCenter/videoStreamHelper'
import { connectWebSocketStream } from './videoCenter/webSocketStream'
import { useVideoMap } from './videoCenter/useVideoMap'
// 巨型文件治理第三轮：对话框子组件化
import CommandDialog from './videoCenter/CommandDialog.vue'
import HistoryPlaybackDialog from './videoCenter/HistoryPlaybackDialog.vue'
// 巨型文件治理第四轮：分屏布局按钮组子组件化
import LayoutSwitcher from './videoCenter/LayoutSwitcher.vue'
// 巨型文件治理第四轮：数据加载层 composable 化
import {
  useVideoCenterData,
  findDeviceInTree,
  getAlarmTypeColor,
} from './videoCenter/useVideoCenterData'

// ====== 布局 ======
const layout = ref(4)
const activeTab = ref('monitor')
const selectedCell = ref<number | null>(null)
const currentTime = ref(new Date().toLocaleTimeString())

// ====== 面板控制 ======
const treeCollapsed = ref(false)
const mapCollapsed = ref(false)

// ====== 功能状态 ======
const tourEnabled = ref(false)
const talkEnabled = ref(false)

// ====== 搜索 ======
const searchText = ref('')

// ====== 设备树 ======
// VideoDeviceInfo / TreeNode 类型与设备树构建纯函数已迁移至 @/utils/videoDeviceTree（巨型文件治理）

interface SelectedVehicleInfo {
  id: number
  name: string
  status: string
  driver: string
  vehicleStatus: string
  signal: string
  commTime: string
  deviceNo: string
  fuel: string
  org: string
  plateNumber: string
  vehicleId?: number
}

// 设备树/监控车辆/报警数据加载与派生统计已迁移至 ./videoCenter/useVideoCenterData（巨型文件治理第四轮）
const {
  deviceTree,
  currentNodeKey,
  treeProps,
  loadDeviceTree,
  totalDevices,
  onlineDevices,
  offlineDevices,
  starredDevices,
  monitoredVehicles,
  loadMonitoredVehicles,
  alarmList,
  loadAlarmList,
} = useVideoCenterData()
// ====== 视频槽位（VideoSlot 类型与 createEmptySlot 已迁移至 ./videoCenter/videoStreamHelper）======
// 槽位上限 = LayoutSwitcher 最大选项 32（必须先声明，setLayout/decoderPool.stopAll 引用）
const MAX_SLOTS = 32
const videoSlots = ref<VideoSlot[]>(Array.from({ length: MAX_SLOTS }, () => createEmptySlot()))
/** Phase 4: 解码器池 — 按 stream_id 隔离，同一 stream 复用同一播放器实例 */
const decoderPool = new H264DecoderPool()
const canvasRefs = ref<Map<number, HTMLCanvasElement>>(new Map())
const videoRefs = ref<Map<number, HTMLVideoElement>>(new Map())
const flvPlayerRefs = ref<Map<number, unknown>>(new Map())

// ====== 设备选择 ======
const selectedDevices = ref<string[]>([])

// ====== 选中车辆信息 ======
const selectedVehicleInfo = ref<SelectedVehicleInfo | null>(null)

// ====== 地图实例（OpenLayers 逻辑已迁移至 ./videoCenter/useVideoMap）======
const videoMapContainer = ref<HTMLElement>()
const {
  initVideoMap,
  updateVideoMapMarker,
  updateVideoMapMarkerWithCoord,
  drawTrajectory,
  clearMapMarkers,
  exportMapData,
  showMapSettings,
  disposeMap,
} = useVideoMap(videoMapContainer)

// ====== 布局切换 ======
function setLayout(count: number) {
  layout.value = count
  // 重置槽位
  videoSlots.value = Array.from({ length: MAX_SLOTS }, () => createEmptySlot())
}

// ====== 功能切换 ======
function toggleTour() {
  tourEnabled.value = !tourEnabled.value
  ElMessage.info(tourEnabled.value ? '轮巡已开启' : '轮巡已停止')
}

function toggleTalk() {
  talkEnabled.value = !talkEnabled.value
  ElMessage.info(talkEnabled.value ? '对讲已开启' : '对讲已关闭')
}

// ====== 流媒体模式切换 ======
type StreamMode = 'video' | 'audio' | 'hybrid'
const streamMode = ref<StreamMode>('video')
const streamModeLabel = computed(() => {
  switch (streamMode.value) {
    case 'video':
      return '视频'
    case 'audio':
      return '音频'
    case 'hybrid':
      return '混合'
    default:
      return ''
  }
})
function toggleStreamMode() {
  const modes: StreamMode[] = ['video', 'audio', 'hybrid']
  const currentIndex = modes.indexOf(streamMode.value)
  streamMode.value = modes[(currentIndex + 1) % modes.length]
  ElMessage.success(`流媒体模式: ${streamModeLabel.value}`)
}

// ====== 播放协议 ======
// ★ [2026-08-22 架构收敛] 统一走 WebSocket + xiaoyu MSE fMP4 单一路径
//   删除 HTTP-FLV / HLS 路径，简化代码、避免 4 屏 cascade fallback 卡死。
//   WebCodecs 在 HTTP 下不可用 → xiaoyuPlayer 自动降级 MSE fMP4。
//   FLV / HLS 路径等系统稳定后再按需扩展（保持代码可独立添加）。

/** [HTTP 修复] 检测是否在安全上下文（HTTPS 或 localhost）。非安全上下文下 WebCodecs 不可用。 */
function isSecureContext(): boolean {
  try {
    if (typeof window === 'undefined') return true
    if (window.isSecureContext) return true
    const loc = window.location
    return loc.protocol === 'https:' || loc.hostname === 'localhost' || loc.hostname === '127.0.0.1'
  } catch { return true }
}
const secureContext = isSecureContext()

// ====== 关闭/打开所有视频切换 ======
const allStreamsClosed = ref(false)

function toggleAllStreams() {
  if (allStreamsClosed.value) {
    // 打开所有视频：恢复之前的视频槽位
    allStreamsClosed.value = false
    ElMessage.success('已打开所有视频')
  } else {
    // 关闭所有视频
    allStreamsClosed.value = true
    videoSlots.value.forEach((slot) => {
      if (slot.ws) slot.ws.close()
      if (slot.xhr) slot.xhr.abort()
      if (slot.videoEl) {
        slot.videoEl.pause()
        slot.videoEl.src = ''
      }
      if (slot.player) slot.player.stop()
      slot.videoUrl = null
      slot.streamUrl = null
    })
    decoderPool.stopAll()
    videoSlots.value = Array.from({ length: MAX_SLOTS }, () => createEmptySlot())
    ElMessage.info('已关闭所有视频')
  }
}

function openPanorama() {
  ElMessage.info('360度全景功能')
}

function toggleFullscreen() {
  if (!document.fullscreenElement) {
    document.documentElement.requestFullscreen()
  } else {
    document.exitFullscreen()
  }
}

function refreshDevices() {
  loadDeviceTree()
  loadMonitoredVehicles()
  loadAlarmList()
  ElMessage.success('刷新设备列表')
}

function handleSearch() {
  const keyword = searchText.value.trim()
  if (!keyword) {
    ElMessage.warning('请输入搜索关键词')
    return
  }

  vlog('[VIDEO DEBUG] Searching for:', keyword)

  const foundDevice = findDeviceInTree(deviceTree.value, keyword)
  if (foundDevice) {
    vlog('[VIDEO DEBUG] Found device:', foundDevice)
    playVehicleAction(foundDevice)
    ElMessage.success(`找到设备: ${foundDevice.name}`)
  } else {
    ElMessage.warning(`未找到匹配 "${keyword}" 的设备`)
  }
}

// ====== 树操作 ======
function handleTreeNodeClick(data: TreeNode) {
  vlog('[VIDEO DEBUG] handleTreeNodeClick called', {
    type: data.type,
    id: data.id,
    hasDevice: !!data.device,
    infoNode: data.infoNode,
    disabled: data.disabled,
  })
  // [0路支持] GPS-only提示节点：点击不发起播放，不占槽位
  if (data.infoNode || data.disabled) {
    currentNodeKey.value = data.id
    if (data.device) {
      ElMessage.info(
        String(data.device.name || '该终端为纯定位终端，不支持实时视频播放。可通过 JT808 拍照指令上传现场图片。'),
      )
    }
    return
  }
  if (data.type === 'device' && data.device) {
    currentNodeKey.value = data.id
    selectVehicleInfo(data.device)
    // 自动播放到第一个空槽位
    vlog('[VIDEO DEBUG] Calling playVehicleAction for device:', data.device)
    playVehicleAction(data.device)
  } else {
    // 组织/分组节点：切换展开/折叠
    currentNodeKey.value = data.id
  }
}

function toggleDeviceSelect(data: TreeNode, checked: boolean) {
  if (checked) {
    if (!selectedDevices.value.includes(data.id)) {
      selectedDevices.value.push(data.id)
    }
    currentNodeKey.value = data.id
    // 自动播放到第一个空槽位
    if (data.device) {
      playVehicleAction(data.device)
    }
  } else {
    const idx = selectedDevices.value.indexOf(data.id)
    if (idx >= 0) selectedDevices.value.splice(idx, 1)
    // 移除对应槽位
    const slotIdx = videoSlots.value.findIndex(
      (s) => s.device?.id === data.device?.id && s.channel === data.device?.channel,
    )
    if (slotIdx >= 0) removeFromCell(slotIdx)
  }
}

// ====== 单元格操作 ======
function selectCell(index: number) {
  selectedCell.value = index
  const slot = videoSlots.value[index]
  if (slot?.device) {
    selectVehicleInfo(slot.device)
  }
}

// ====== [视频调试] 底部"视频调试"标签面板 ======
/** 当前选中格子的槽位（用于底部视频调试面板展示） */
const debugSlot = computed(() =>
  selectedCell.value != null && selectedCell.value >= 0
    ? videoSlots.value[selectedCell.value]
    : null,
)
/** 调试面板显示名称：设备名 > 格子号 > 提示 */
const debugTargetName = computed(() => {
  const slot = debugSlot.value
  if (slot?.device?.name) return slot.device.name
  if (selectedCell.value != null && selectedCell.value >= 0) {
    return `格子 ${selectedCell.value + 1}`
  }
  return ''
})
/** 调试日志列表（引用当前选中格子的日志缓冲） */
const debugLogs = computed(() => debugSlot.value?.debugLogs ?? [])
const debugLogsRef = ref<HTMLElement | null>(null)

/** 清空当前选中格子的调试日志 */
function clearDebugLogs() {
  const slot = debugSlot.value
  if (slot) {
    slot.debugLogs = []
    slot.rxFrames = 0
    slot.rxAudioFrames = 0
    slot.rxBytes = 0
    slot.rxFps = 0
  }
}

/** 格式化字节数为可读文本（B/KB/MB） */
function formatRxBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0B'
  if (bytes < 1024) return `${bytes}B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)}KB`
  return `${(bytes / 1024 / 1024).toFixed(2)}MB`
}

/** 切换到视频调试标签时自动滚动到最新日志 */
watch(
  () => [activeTab.value, debugLogs.value.length] as const,
  () => {
    if (activeTab.value !== 'debug') return
    nextTick(() => {
      if (debugLogsRef.value) {
        debugLogsRef.value.scrollTop = debugLogsRef.value.scrollHeight
      }
    })
  },
)

function toggleCellFullscreen(index: number) {
  const slot = videoSlots.value[index]
  if (slot?.device) {
    selectVehicleInfo(slot.device)
  }
}

// 自动探测设备实际使用的通道号
async function playToDevice(device: VideoDeviceInfo, cellIndex: number) {
  // [P0-8路] SourceBuffer 配额预警：Chrome 实际可用 SourceBuffer 数 ≤ 8-12
  //        超过会触发 QuotaExceededError，导致前面 N-1 路画面花屏
  const activeCount = videoSlots.value.filter((s) => s.device && s.streamActive).length
  if (activeCount >= 8) {
    vwarn(`[8路阈值] 已激活 ${activeCount} 路，Chrome SourceBuffer 配额可能不足，建议先关掉旧路`)
    ElMessage.warning(`已激活 ${activeCount} 路 MSE，超过 8 路阈值可能花屏`)
  }
  vlog('[VIDEO DEBUG] playToDevice called', {
    deviceId: device.id,
    deviceName: device.name,
    deviceNo: device.deviceNo,
    channel: device.channel,
    channelType: typeof device.channel,
    cellIndex,
  })

  // 自动探测设备实际使用的通道号
  const detectedChannel = await detectDeviceChannel(device)
  vlog('[VIDEO DEBUG] Detected channel:', detectedChannel, 'type:', typeof detectedChannel)

  const slot = videoSlots.value[cellIndex]
  slot.device = device
  // [P0终极修复] 强制确保channel是数字，彻底杜绝对象污染
  const finalChannel = Number(detectedChannel)
  slot.channel = isNaN(finalChannel) || finalChannel <= 0 ? 1 : finalChannel
  vlog('[VIDEO DEBUG] slot.channel set to:', slot.channel, 'type:', typeof slot.channel)
  slot.connecting = true
  slot.signalLost = false

  // ★ [HTTP 修复 v6] 注册 isCanvasBlack 检测方法：基于 rAF 抓 canvas 像素
  //   用于时间型 fallback（WS 收帧但 canvas 无渲染时切 FLV）
  let lastNonBlackAt = 0
  const checkCanvasBlack = (): boolean => {
    const canvas = canvasRefs.value.get(cellIndex)
    if (!canvas || !slot.streamActive || slot.rxFrames < 30) return false
    try {
      // 仅在 canvas 已挂载时采样
      const ctx = canvas.getContext('2d', { willReadFrequently: true })
      if (!ctx || canvas.width < 4 || canvas.height < 4) return false
      // 采样 3 个点（左上/中心/右下）任一非黑则视为有内容
      const w = canvas.width, h = canvas.height
      const samples = [
        ctx.getImageData(2, 2, 1, 1).data,
        ctx.getImageData(w >> 1, h >> 1, 1, 1).data,
        ctx.getImageData(w - 3, h - 3, 1, 1).data,
      ]
      const isBlack = samples.every((d) => d[0] < 4 && d[1] < 4 && d[2] < 4)
      if (!isBlack) lastNonBlackAt = performance.now()
      // 黑屏持续 >= 4 秒才视为真黑屏（避免关键帧间隙误判）
      return isBlack && (performance.now() - lastNonBlackAt) > 4000
    } catch (_) {
      return false
    }
  }
  ;(slot as { isCanvasBlack?: () => boolean }).isCanvasBlack = checkCanvasBlack
  ;(slot as { setFlvFallbackTimer?: boolean }).setFlvFallbackTimer = true

  // [关键修复] 等待 DOM 更新完成，确保 canvas ref 已就绪
  await nextTick()
  await new Promise((resolve) => setTimeout(resolve, 100)) // 额外等待确保 Vue 完全渲染
  vlog('[VIDEO DEBUG] DOM updated, checking canvas ref for cellIndex:', cellIndex)
  const canvasBefore = canvasRefs.value.get(cellIndex)
  vlog('[VIDEO DEBUG] Canvas ref status before connectWebSocket:', {
    cellIndex,
    exists: !!canvasBefore,
    allIndexes: Array.from(canvasRefs.value.keys()),
  })

  try {
    // [P0 修复] 使用 deviceNo（设备号）而非 id（为 0），因为后端 StreamInfo.id 为空
    const deviceId = device.deviceNo || String(device.id)
    const token = localStorage.getItem('access_token') || sessionStorage.getItem('access_token') || ''

    // ★ [串行流程] 先 await play_stream（后端会完成 0x9101 下发、等待终端推流、返回真实 stream_id）
    // 关键：后端用 SIM 号创建 stream_id（如 13800138000_ch1），前端仅用车牌号预测（沪A88888_ch1），
    // 两者不一致！必须 await play_stream 拿到后端解析后的真实 stream_id
    const streamInfo = (await videoApi.playStream(deviceId, slot.channel)) as Record<string, unknown>
    const actualStreamId = String(streamInfo.stream_id || streamInfo.actual_stream_id || '')
    const videoCodec = String(streamInfo.video_codec || 'H264').toUpperCase()
    const playUrlRaw = String(streamInfo.play_url || streamInfo.ws_url || streamInfo.wss_url || '')

    if (!actualStreamId) {
      throw new Error('未获取到有效的 stream_id')
    }

    slot.streamId = actualStreamId
    slot.videoCodec = videoCodec as VideoCodec
    vlog('[VIDEO] play_stream OK:', { actualStreamId, videoCodec })

    // 构造 WebSocket 连接 URL（统一 WebSocket 路径）
    const loc = window.location
    const wsScheme = loc.protocol === 'https:' ? 'wss' : 'ws'
    const baseWsUrl = `${wsScheme}://${loc.host}/ws/video`
    const playUrl = rewritePlayUrl(baseWsUrl, 'websocket')

    if (!playUrl) {
      throw new Error('未获取到有效的播放 URL')
    }

    const finalWsUrl = appendWsToken(playUrl, token)
    slot.streamUrl = finalWsUrl
    vlog('[VIDEO DEBUG] Stream info parsed:', { streamId: slot.streamId, videoCodec, finalWsUrl })

    // ★ [2026-08-22 架构收敛] 统一走 connectWebSocketStream 单路径
    //   WebCodecs 不可用时 xiaoyuPlayer 自动降级 MSE fMP4
    connectWebSocketStream({
      slot,
      cellIndex,
      url: finalWsUrl,
      streamId: slot.streamId,
      canvasRefs,
      decoderPool,
      videoCodec: slot.videoCodec as VideoCodec,
      isSecureContext: secureContext,
    })
  } catch (error) {
    logger.error('播放视频流失败:', error)
    slot.signalLost = true
    slot.connecting = false
    ElMessage.error(`播放 ${device.name} 视频失败`)
    return
  }

  ElMessage.success(
    `已播放 ${device.name || device.plateNumber || '未知'} CH${device.channel || 1}`,
  )
}

function showCellPicker(_index: number) {
  ElMessage.info('请从左侧设备树选择设备')
}

function removeFromCell(index: number) {
  // 历史回放槽位：通知后端停止 HLS 流（stopHistoryPlayback 内部会重置槽位）
  if (index === historyPlayingSlot.value) {
    void stopHistoryPlayback()
    return
  }
  const slot = videoSlots.value[index]
  if (!slot) {
    vwarn(`[removeFromCell] index=${index} 槽位不存在，跳过`)
    return
  }
  // [修复] 显式日志：方便诊断"想关 ch1 关到 ch2"这类索引错位问题
  vlog(`[removeFromCell] closing cell index=${index}`, {
    device: slot.device?.name,
    channel: slot.channel,
    streamId: slot.streamId,
    hasWs: !!slot.ws,
    selectedCell: selectedCell.value,
  })
  if (slot.ws) slot.ws.close()
  if (slot.xhr) slot.xhr.abort()
  if (slot.videoEl) {
    slot.videoEl.pause()
    slot.videoEl.src = ''
  }
  if (slot.player) slot.player.stop()
  // 清理 video URL 以停止播放
  slot.videoUrl = null
  slot.streamUrl = null
  videoSlots.value[index] = createEmptySlot()
  // [修复] 按 (device_id + channel) 精确匹配删除（不只按 vehicle id 模糊匹配）
  // 之前只按 String(slot.device?.id) 模糊匹配，4 通道共享 vehicle id 时会删错
  const targetKey = `${slot.device?.id}_ch${slot.channel}`
  let selIdx = selectedDevices.value.findIndex((id) => id === targetKey)
  if (selIdx < 0) {
    selIdx = selectedDevices.value.findIndex((id) => id === String(slot.device?.id))
  }
  if (selIdx >= 0) selectedDevices.value.splice(selIdx, 1)
  // [修复] 重置 selectedCell 防止误选中（之前点 X 会触发 selectCell 父 click 改 selectedCell）
  if (selectedCell.value === index) selectedCell.value = null
}

function captureSnapshot(index: number) {
  // 优先从 video 元素截图
  const video = videoRefs.value.get(index)
  if (video && video.videoWidth > 0) {
    const canvas = document.createElement('canvas')
    canvas.width = video.videoWidth
    canvas.height = video.videoHeight
    const ctx = canvas.getContext('2d')
    if (ctx) {
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height)
      const link = document.createElement('a')
      link.download = `snapshot_${Date.now()}.png`
      link.href = canvas.toDataURL('image/png')
      link.click()
      ElMessage.success('截图已保存')
      return
    }
  }
  // 回退到 canvas 元素截图
  const canvas = canvasRefs.value.get(index)
  if (canvas && canvas.width > 0) {
    const link = document.createElement('a')
    link.download = `snapshot_${Date.now()}.png`
    link.href = canvas.toDataURL('image/png')
    link.click()
    ElMessage.success('截图已保存')
  } else {
    ElMessage.warning('当前无视频画面')
  }
}

function toggleRecording(index: number) {
  const slot = videoSlots.value[index]
  slot.isRecording = !slot.isRecording
  ElMessage.success(slot.isRecording ? '开始录制' : '停止录制')
}

function toggleAudio(index: number) {
  const slot = videoSlots.value[index]
  slot.muted = !slot.muted
  if (slot.player) {
    slot.player.setAudioEnabled(!slot.muted)
  }
  // 同步播放器音量（静音时归零，恢复时拉满）
  setVolume(index, slot.muted ? 0 : 1)
  ElMessage.success(slot.muted ? '已静音' : '已开启声音')
}

function setVolume(index: number, volume: number) {
  const slot = videoSlots.value[index]
  if (slot.player) {
    slot.player.setVolume(volume)
  }
}

function setCanvasRef(index: number, el: unknown) {
  if (el instanceof HTMLCanvasElement) {
    canvasRefs.value.set(index, el)
    vlog('[VIDEO DEBUG] Canvas ref set successfully', {
      index,
      width: el.width,
      height: el.height,
      totalRefs: canvasRefs.value.size,
    })
  } else if (el === null) {
    // [修复] 不要立即删除 ref，因为这可能是 Vue 重新渲染的中间状态
    // 只有当确实需要清理时才删除（通过 onUnmounted 或显式调用 clearCanvasRefs）
    // 这里使用延迟删除，给 Vue 一个重新设置 ref 的机会
    vlog('[VIDEO DEBUG] setCanvasRef received null for index:', index, '(deferring deletion)')
    setTimeout(() => {
      // 检查是否已经被新的元素覆盖
      const current = canvasRefs.value.get(index)
      if (!current || current === null) {
        canvasRefs.value.delete(index)
        vlog('[VIDEO DEBUG] Canvas ref confirmed deleted for index:', index)
      } else {
        vlog('[VIDEO DEBUG] Canvas ref was reset by Vue, keeping new element for index:', index)
      }
    }, 500) // 延迟500ms，等待 Vue 完成重新渲染
  } else {
    vwarn('[VIDEO DEBUG] setCanvasRef unexpected el type:', {
      index,
      elType: el ? (el as { constructor?: { name?: string } }).constructor?.name : 'undefined',
    })
  }
}

function setFlvPlayerRef(index: number, el: unknown) {
  if (el) {
    flvPlayerRefs.value.set(index, el)
  } else {
    flvPlayerRefs.value.delete(index)
  }
}

function setVideoRef(index: number, el: unknown) {
  if (el instanceof HTMLVideoElement) {
    videoRefs.value.set(index, el)
  }
}

/** [HTTP autoplay 修复] 用户点击视频区域时触发播放
 *  HTTP 环境下浏览器会阻止自动播放，需要用户交互来解锁
 *  [4 路同时解锁] 任何一个 cell 被点击时，同时触发所有 paused cell 的 play()
 *   - Chrome user gesture 一旦产生就允许本次所有 video.play() 通过
 *   - 解决"用户只点了 CH1，CH2/CH3/CH4 仍卡在首帧"问题 */
function onCellClick(index: number) {
  const slot = videoSlots.value[index]
  if (!slot?.player) return
  let unlocked = 0
  for (let i = 0; i < videoSlots.value.length; i++) {
    const s = videoSlots.value[i]
    if (!s?.player) continue
    if (s.player.play && s.player.isMsePaused && s.player.isMsePaused()) {
      try {
        const ok = s.player.play()
        if (ok) {
          s.needsUserPlay = false
          unlocked++
        }
      } catch (e) {
        vwarn(`[HTTP autoplay] cell ${i} play() 抛异常:`, e)
      }
    } else if (s.player.isMsePaused && !s.player.isMsePaused()) {
      // 已经播放中，清掉 overlay
      s.needsUserPlay = false
    }
  }
  if (unlocked > 0) {
    vlog(`[HTTP autoplay] 用户点击 cell ${index} → 解锁 ${unlocked} 个 paused cell`)
  }
}

/** [工具栏] 一键播放所有 cell（解决"用户找不到点击播放按钮" + "CH4 全黑"问题） */
function playAllCells() {
  let unlocked = 0
  let reconnected = 0
  for (let i = 0; i < videoSlots.value.length; i++) {
    const s = videoSlots.value[i]
    if (!s || !s.device) continue
    // [P0 修复] 单元格无 player（WS 断过/未建流/异常）时，重新建立播放链路
    // 这是 CH4 全黑根因：原版只解 isMsePaused()，CH4 是 player==null 直接跳过
    if (!s.player || typeof s.player.play !== 'function') {
      vlog(`[playAll] cell ${i} 无 player/black，触发 playToDevice 重连`, {
        device: s.device.name,
        channel: s.channel,
        hasWs: !!s.ws,
        wsState: s.ws?.readyState,
        signalLost: s.signalLost,
      })
      try {
        void playToDevice(s.device, i)
        reconnected++
      } catch (e) {
        vwarn(`[playAll] cell ${i} playToDevice 抛异常:`, e)
      }
      continue
    }
    // 已有 player 但 paused（autoplay policy 触发）→ 解锁
    if (s.player.isMsePaused && s.player.isMsePaused()) {
      try {
        const ok = s.player.play()
        if (ok) {
          s.needsUserPlay = false
          unlocked++
        }
      } catch (e) {
        vwarn(`[playAll] cell ${i} play() 抛异常:`, e)
      }
    }
  }
  vlog(`[playAll] 解锁 ${unlocked} 个 paused cell + 重建 ${reconnected} 个无 player/black cell`)
}

/** 轮询检查 MSE 视频暂停状态，控制播放按钮的显示 */
let msePlayPoller: number | null = null
function startMsePlayPoller() {
  if (msePlayPoller != null) return
  msePlayPoller = window.setInterval(() => {
    let needAny = false
    for (const slot of videoSlots.value) {
      if (!slot?.player) {
        if (slot) slot.needsUserPlay = false
        continue
      }
      const paused = slot.player.isMsePaused?.() ?? false
      // 只在已有设备但 MSE 视频 paused 时显示播放按钮
      if (slot.device && paused) {
        slot.needsUserPlay = true
        needAny = true
      } else {
        slot.needsUserPlay = false
      }
    }
  }, 600)
}

function onVideoError(index: number, _e: Event | Error) {
  const slot = videoSlots.value[index]
  slot.signalLost = true
  slot.streamActive = false
  logger.warn(`视频槽位 ${index} 加载错误`)
}

function onVideoLoaded(index: number) {
  const slot = videoSlots.value[index]
  slot.connecting = false
  slot.streamActive = true
  slot.signalLost = false
}

// ====== 车辆信息 ======
function selectVehicleInfo(info: VideoDeviceInfo | SelectedVehicleInfo) {
  const rawId =
    (info as VideoDeviceInfo).id ||
    (info as SelectedVehicleInfo).id ||
    (info as SelectedVehicleInfo).vehicleId ||
    0
  selectedVehicleInfo.value = {
    id: Number(rawId),
    name: info.name || info.plateNumber || '未知',
    status: info.status || 'online',
    driver: info.driver || '未绑定',
    vehicleStatus: info.vehicleStatus || '未知',
    signal: info.signal || '未获取',
    commTime: info.commTime || '--',
    deviceNo:
      info.deviceNo ||
      (info as VideoDeviceInfo & { device_no?: string }).device_no ||
      String(info.id || ''),
    fuel: info.fuel || '--',
    org: info.org || '--',
    plateNumber: info.plateNumber || '',
    vehicleId: Number(rawId),
  }
  // 更新地图标记
  updateVideoMapMarker(selectedVehicleInfo.value)
}

// ====== 车辆操作 ======
function playVehicleAction(info: VideoDeviceInfo) {
  vlog('[VIDEO DEBUG] playVehicleAction called', {
    id: info.id,
    name: info.name,
    plateNumber: info.plateNumber,
    deviceNo: info.deviceNo,
    channel: info.channel,
  })
  const emptyIdx = videoSlots.value.findIndex((s) => !s.device)
  vlog('[VIDEO DEBUG] Empty slot index:', emptyIdx)
  if (emptyIdx >= 0) {
    playToDevice(info, emptyIdx)
  } else {
    ElMessage.warning('所有视频槽位已满，请先移除一个再播放')
  }
}

function playVehicle(info: VideoDeviceInfo | SelectedVehicleInfo) {
  vlog('[VIDEO DEBUG] playVehicle called', {
    rawInfo: info,
    infoId: info.id,
    infoType: typeof info.id,
  })
  const deviceInfo: VideoDeviceInfo = {
    id: Number(info.id),
    name: info.name || info.plateNumber || '未知',
    channel: (info as VideoDeviceInfo).channel || 1,
    plateNumber: info.plateNumber,
    deviceNo: info.deviceNo,
    status: info.status,
  }
  vlog('[VIDEO DEBUG] Converted deviceInfo:', deviceInfo)
  playVehicleAction(deviceInfo)
}

async function locateVehicle(info: VideoDeviceInfo | SelectedVehicleInfo) {
  selectVehicleInfo(info)
  const vehicleId = 'id' in info ? info.id : null

  if (vehicleId) {
    try {
      // axios 拦截器已解开 ApiResponse.data，返回的是 {positions:[...], total:...}
      const response = (await trackingApi.getGpsRealtime()) as Record<string, unknown>
      const positions = (response.positions as Array<Record<string, unknown>>) || []

      const targetPos = positions.find((pos) => pos.vehicle_id === vehicleId)
      if (targetPos && targetPos.latitude && targetPos.longitude) {
        const lng = Number(targetPos.longitude)
        const lat = Number(targetPos.latitude)
        updateVideoMapMarkerWithCoord(info, lng, lat)
        ElMessage.success(`定位 ${info.name || info.plateNumber} 成功`)
      } else {
        updateVideoMapMarkerWithCoord(info, 120.1551, 30.2741)
        ElMessage.warning(`未找到车辆 ${info.name || info.plateNumber} 的实时位置，显示默认位置`)
      }
    } catch (error) {
      logger.error('定位失败:', error)
      updateVideoMapMarkerWithCoord(info, 120.1551, 30.2741)
      ElMessage.warning('定位失败，显示默认位置')
    }
  } else {
    ElMessage.info(`定位 ${info.name || info.plateNumber}`)
  }
}

const showCommandDialog = ref(false)
const commandTarget = ref('')
const commandVehicleId = ref<number | null>(null)

const showHistoryDialog = ref(false)
const historyTargetName = ref('')
const historyTargetStreamId = ref('')
const historyDialogRef = ref<InstanceType<typeof HistoryPlaybackDialog> | null>(null)
const historyPlayingSlot = ref(-1)

function openHistoryDialog(info: VideoDeviceInfo | SelectedVehicleInfo | null) {
  if (!info) return
  historyTargetName.value = info.name || info.plateNumber || '未知车辆'
  // 录像归属流 ID：后端按 stream_id 精确过滤，无匹配时对话框退化为时间过滤
  historyTargetStreamId.value = info.deviceNo || ''
  historyDialogRef.value?.reset()
  showHistoryDialog.value = true
}

/** 历史回放对话框请求播放：在空闲槽位创建 HLS 播放槽 */
function onHistoryPlay(payload: { playlistUrl: string; streamId: string; name: string }) {
  const emptyIdx = videoSlots.value.findIndex((s) => !s.device)
  if (emptyIdx < 0) {
    ElMessage.warning('所有视频槽位已满，请先移除一个再播放')
    return
  }
  videoSlots.value[emptyIdx] = {
    ...createEmptySlot(),
    device: {
      id: 0,
      name: `${payload.name} - 历史回放`,
      channel: 1,
      plateNumber: '',
      deviceNo: '',
      status: 'online',
    },
    streamId: payload.streamId,
    videoUrl: payload.playlistUrl,
    connecting: true,
    streamActive: true,
  }
  historyPlayingSlot.value = emptyIdx
  ElMessage.success('开始播放历史录像')
}

async function stopHistoryPlayback() {
  if (historyPlayingSlot.value >= 0) {
    const streamId = videoSlots.value[historyPlayingSlot.value]?.streamId
    try {
      if (streamId) {
        await videoApi.stopHistoryPlayback(streamId)
      }
      videoSlots.value[historyPlayingSlot.value] = createEmptySlot()
      historyPlayingSlot.value = -1
      ElMessage.success('已停止历史回放')
    } catch (error) {
      logger.error('停止回放失败:', error)
      ElMessage.error('停止回放失败')
    }
  }
}

function sendCommand(info: VideoDeviceInfo | SelectedVehicleInfo) {
  // [P0修复] 优先使用 vehicleId，确保与后端 play_stream 参数一致
  const vehicleId = (info as SelectedVehicleInfo).vehicleId || info.id
  commandVehicleId.value = vehicleId ? Number(vehicleId) : null
  commandTarget.value = vehicleId ? String(vehicleId) : info.deviceNo || String(info.id || '')
  showCommandDialog.value = true
}

async function viewHistory(info: SelectedVehicleInfo) {
  const params: Record<string, string | number> = {}
  if (info.vehicleId) {
    params.vehicle_id = info.vehicleId
  }
  if (info.plateNumber) {
    params.plate_number = info.plateNumber
  }

  try {
    // apiClient 拦截器已自动解包 {code, data, message}；数组响应会被包成 { list }，此处两种形态都兼容
    const response = await trackingApi.getPlayback(params)
    let data: Array<Record<string, unknown>> = []
    if (Array.isArray(response)) {
      data = response as Array<Record<string, unknown>>
    } else if (
      response &&
      typeof response === 'object' &&
      Array.isArray((response as { list?: unknown[] }).list)
    ) {
      data = (response as { list: Array<Record<string, unknown>> }).list
    }

    if (data.length > 0) {
      drawTrajectory(data)
      ElMessage.success(
        `已加载 ${info.name || info.plateNumber} 历史轨迹，共 ${data.length} 个轨迹点`,
      )
    } else {
      ElMessage.info(`暂无 ${info.name || info.plateNumber} 的历史轨迹数据`)
    }
  } catch (error) {
    logger.error('获取轨迹失败:', error)
    ElMessage.error('获取轨迹失败')
  }
}

// ====== 地图功能（已迁移至 ./videoCenter/useVideoMap）======
// ====== 定时刷新时间 ======
let timeInterval: number | null = null

// ====== [黑屏诊断] 定时轮询后端流统计，把"黑屏卡在哪一环"直接显示在画面上 ======
let diagInterval: number | null = null

async function pollSlotDiagnostics() {
  for (const slot of videoSlots.value) {
    if (!slot.streamActive || !slot.streamId || slot.signalLost) continue

    // [P2修复] 优先从播放器获取实际绘制 FPS（区别于 hub ingest FPS）
    if (slot.player) {
      try {
        const paintedFps = slot.player.getPaintedFps()
        const paintedFrames = slot.player.getPaintedFrameCount()
        if (paintedFps > 0) {
          slot.fps = paintedFps
        }
        // 如果播放器已绘制帧但 hub fps=0，说明 hub 有流但前端解码失败
        if (paintedFrames === 0 && (slot.diagnosisFrames ?? 0) > 0) {
          slot.diagnosis = 'decode_failed'
        }
      } catch {
        // 播放器可能已停止
      }
    }

    try {
      const res = (await videoApi.getStreamStats(slot.streamId)) as Record<string, unknown>
      const data = (res?.data || res) as Record<string, unknown>
      slot.diagnosis = String(data.diagnosis || 'ok')
      slot.diagnosisFps = Number(data.fps || 0)
      const hub = (data.hub || {}) as Record<string, unknown>
      slot.diagnosisFrames = Number(hub.total_frames || 0)
      slot.diagnosisKeyframes = Number(hub.keyframe_count || 0)
    } catch {
      // 404（流未注册）也视为无帧到达，保留诊断信息供用户排查
      slot.diagnosis = 'no_frames'
      slot.diagnosisFrames = 0
      slot.diagnosisKeyframes = 0
    }
  }
}

function diagnosisText(slot: VideoSlot): string {
  switch (slot.diagnosis) {
    case 'no_frames':
      return '未收到帧：终端未推流或指令未送达'
    case 'waiting_keyframe':
      return `等待关键帧（已收 ${slot.diagnosisFrames ?? 0} 帧 / 0 关键帧）`
    case 'stream_stalled':
      return '流已中断：终端停止推流'
    default:
      return ''
  }
}

// ====== [解码能力检测] WebCodecs 不可用时静默降级 ======
function checkDecodeCapability() {
  const hasWebCodecs = typeof VideoDecoder !== 'undefined'
  const isSecureContext = window.isSecureContext
  const isLocalhost = /^(https?:\/\/)?(localhost|127\.0\.0\.1)(:\d+)?$/i.test(window.location.origin)
  
  if (!hasWebCodecs) {
    if (!isSecureContext && !isLocalhost) {
      console.info('[VideoCenter] 非安全上下文(HTTP)，浏览器已禁用 WebCodecs。视频将自动回退到 MSE 兼容模式')
      console.info('[VideoCenter] 解决方案：通过 HTTPS 或 localhost 访问以启用 WebCodecs')
    } else {
      console.info('[VideoCenter] 当前浏览器不支持 WebCodecs 硬解，视频将使用 MSE 兼容模式')
    }
  } else {
    console.info('[VideoCenter] WebCodecs 硬解可用')
  }
}

onMounted(() => {
  timeInterval = window.setInterval(() => {
    currentTime.value = new Date().toLocaleTimeString()
  }, 1000)
  loadDeviceTree()
  loadMonitoredVehicles()
  loadAlarmList()
  // [黑屏诊断] 每 3s 轮询播放中槽位的后端流状态
  diagInterval = window.setInterval(() => pollSlotDiagnostics(), 3000)
  checkDecodeCapability()
  // 初始化天地图（等 DOM 渲染后）
  setTimeout(() => initVideoMap(), 100)
  // ★ [HTTP autoplay 修复] 轮询 MSE 暂停状态，控制可见播放按钮
  startMsePlayPoller()
})

onUnmounted(() => {
  if (timeInterval) clearInterval(timeInterval)
  if (diagInterval) clearInterval(diagInterval)
  if (msePlayPoller != null) {
    clearInterval(msePlayPoller)
    msePlayPoller = null
  }
  // 清理地图实例
  disposeMap()
  videoSlots.value.forEach((slot) => {
    if (slot.ws) slot.ws.close()
    if (slot.xhr) slot.xhr.abort()
    if (slot.videoEl) {
      slot.videoEl.pause()
      slot.videoEl.src = ''
    }
    if (slot.player) slot.player.stop()
    slot.videoUrl = null
    slot.streamUrl = null
  })
  canvasRefs.value.clear()
  videoRefs.value.clear()
})
</script>

<style scoped lang="scss" src="./videoCenter/videoCenter.scss"></style>
