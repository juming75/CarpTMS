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
          <!-- 播放协议切换按钮 -->
          <el-tooltip :content="`播放协议: ${playProtocolLabel}`" placement="bottom">
            <button class="func-btn protocol-btn" @click="togglePlayProtocol">
              <el-icon>
                <Link v-if="playProtocol === 'websocket'" />
                <Monitor v-else-if="playProtocol === 'flv'" />
                <DataLine v-else />
              </el-icon>
              {{ playProtocolLabel }}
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
          ref="treeRef"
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
                  <el-icon class="action-icon" title="移除" @click.stop="removeFromCell(i - 1)">
                    <Close />
                  </el-icon>
                </div>
              </div>
              <div class="cell-player">
                <FlvPlayer
                  v-if="videoSlots[i - 1].videoUrl && videoSlots[i - 1].isFlv"
                  :ref="(el) => setFlvPlayerRef(i - 1, el)"
                  :src="videoSlots[i - 1].videoUrl ?? ''"
                  :autoplay="true"
                  :muted="videoSlots[i - 1].muted"
                  :video-codec="videoSlots[i - 1].videoCodec ?? 'H264'"
                  class="flv-player"
                  @ready="() => onVideoLoaded(i - 1)"
                  @error="(e) => onVideoError(i - 1, e)"
                  @waiting="
                    () => {
                      videoSlots[i - 1].connecting = true
                    }
                  "
                  @playing="
                    () => {
                      videoSlots[i - 1].connecting = false
                    }
                  "
                />
                <HlsPlayer
                  v-else-if="videoSlots[i - 1].videoUrl && videoSlots[i - 1].isHls"
                  :src="videoSlots[i - 1].videoUrl ?? ''"
                  :autoplay="true"
                  :muted="videoSlots[i - 1].muted"
                  :video-codec="videoSlots[i - 1].videoCodec ?? 'H264'"
                  class="hls-player"
                  @error="(e) => onVideoError(i - 1, e)"
                  @loaded="() => onVideoLoaded(i - 1)"
                />
                <video
                  v-else-if="videoSlots[i - 1].videoUrl"
                  :ref="(el) => setVideoRef(i - 1, el)"
                  :src="videoSlots[i - 1].videoUrl ?? ''"
                  class="player-video"
                  autoplay
                  muted
                  playsinline
                  @error="(e) => onVideoError(i - 1, e)"
                  @loadeddata="() => onVideoLoaded(i - 1)"
                  @waiting="
                    () => {
                      videoSlots[i - 1].connecting = true
                    }
                  "
                  @playing="
                    () => {
                      videoSlots[i - 1].connecting = false
                    }
                  "
                ></video>
                <canvas
                  :ref="(el) => setCanvasRef(i - 1, el)"
                  class="player-canvas"
                  :class="{ hidden: !videoSlots[i - 1].device || videoSlots[i - 1].isFlv }"
                ></canvas>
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
import { ref, computed, onMounted, onUnmounted, nextTick } from 'vue'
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
import type { ElTree } from 'element-plus'
import { videoApi, trackingApi } from '@/api'
import { logger } from '@/utils/logger'
import { H264DecoderPool, type VideoCodec } from '@/utils/h264Player'
import { type TreeNode, type VideoDeviceInfo } from '@/utils/videoDeviceTree'
import { vlog, vwarn } from '@/utils/videoDebug'
import HlsPlayer from '@/components/HlsPlayer.vue'
import FlvPlayer from '@/components/FlvPlayer.vue'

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
const treeRef = ref<InstanceType<typeof ElTree>>()

// ====== 视频槽位（VideoSlot 类型与 createEmptySlot 已迁移至 ./videoCenter/videoStreamHelper）======
const videoSlots = ref<VideoSlot[]>(Array.from({ length: 36 }, () => createEmptySlot()))
/** Phase 4: 解码器池 — 按 stream_id 隔离，同一 stream 复用同一播放器实例 */
const decoderPool = new H264DecoderPool()
const canvasRefs = ref<Map<number, HTMLCanvasElement>>(new Map())
const videoRefs = ref<Map<number, HTMLVideoElement>>(new Map())
const flvPlayerRefs = ref<Map<number, InstanceType<typeof FlvPlayer>>>(new Map())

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
  videoSlots.value = Array.from({ length: 36 }, () => createEmptySlot())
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

// ====== 播放协议切换 ======
type PlayProtocol = 'websocket' | 'flv' | 'hls'
const playProtocol = ref<PlayProtocol>('websocket')
const playProtocolLabel = computed(() => {
  switch (playProtocol.value) {
    case 'websocket':
      return 'WebSocket'
    case 'flv':
      return 'HTTP-FLV'
    case 'hls':
      return 'HLS'
    default:
      return ''
  }
})
function togglePlayProtocol() {
  const protocols: PlayProtocol[] = ['websocket', 'flv', 'hls']
  const currentIndex = protocols.indexOf(playProtocol.value)
  playProtocol.value = protocols[(currentIndex + 1) % protocols.length]
  ElMessage.success(`播放协议: ${playProtocolLabel.value}`)
}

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
      if (slot.flvPlayerRef && typeof slot.flvPlayerRef.destroy === 'function') {
        slot.flvPlayerRef.destroy()
      }
      slot.videoUrl = null
      slot.streamUrl = null
    })
    decoderPool.stopAll()
    videoSlots.value = Array.from({ length: 36 }, () => createEmptySlot())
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
  })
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

function toggleCellFullscreen(index: number) {
  const slot = videoSlots.value[index]
  if (slot?.device) {
    selectVehicleInfo(slot.device)
  }
}

// 自动探测设备实际使用的通道号
async function playToDevice(device: VideoDeviceInfo, cellIndex: number) {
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
    vlog(
      '[VIDEO DEBUG] Calling videoApi.playStream with deviceId:',
      deviceId,
      'channel:',
      slot.channel,
    )
    // 1. 调用后端 play API 注册流 + 获取播放 URL（传递检测到的通道号，确保 0x9101 指令发送到正确通道）
    const streamInfo = (await videoApi.playStream(deviceId, slot.channel)) as Record<
      string,
      unknown
    >
    vlog('[VIDEO DEBUG] videoApi.playStream response:', streamInfo)

    const streamId = String(streamInfo.stream_id || `${device.deviceNo}_ch${detectedChannel}`)
    // [黑屏诊断] 记录流标识到槽位，供诊断轮询使用
    slot.streamId = streamId
    // 视频编码类型检测：后端 play API 返回 video_codec（H264/H265/AV1），
    // 传递给播放器决定 NALU/OBU 解析与解码器配置路径（avcC/hvcC/av1C）
    const rawCodec = String(streamInfo.video_codec || '').toUpperCase()
    const detectedCodec: VideoCodec =
      rawCodec === 'H265' ? 'H265' : rawCodec === 'AV1' ? 'AV1' : 'H264'
    slot.videoCodec = detectedCodec
    const token =
      localStorage.getItem('access_token') || sessionStorage.getItem('access_token') || ''

    vlog('[VIDEO DEBUG] Stream info parsed', { streamId, protocol: playProtocol.value })

    // 2. 根据选择的播放协议获取对应的 URL
    let playUrl = ''
    switch (playProtocol.value) {
      case 'flv':
        playUrl = String(streamInfo.flv_url || '')
        break
      case 'hls':
        playUrl = String(streamInfo.hls_url || '')
        break
      case 'websocket':
      default:
        playUrl = String(streamInfo.play_url || streamInfo.ws_url || streamInfo.wss_url || '')
        break
    }

    // 3. 替换 URL 中的主机地址为当前页面地址（支持所有IP地址和域名）
    playUrl = rewritePlayUrl(playUrl, playProtocol.value)
    vlog('[VIDEO DEBUG] Play URL after replacement:', playUrl)

    // 4. 根据协议类型连接
    if (!playUrl) {
      throw new Error('未获取到有效的播放 URL')
    }

    switch (playProtocol.value) {
      case 'flv':
        connectFlvStream(slot, cellIndex, playUrl, streamId)
        break
      case 'hls':
        connectHlsStream(slot, cellIndex, playUrl, streamId)
        break
      case 'websocket':
      default:
        const finalWsUrl = appendWsToken(playUrl, token)
        slot.streamUrl = finalWsUrl
        connectWebSocketStream({
          slot,
          cellIndex,
          url: finalWsUrl,
          streamId,
          canvasRefs,
          decoderPool,
          videoCodec: slot.videoCodec,
        })
        break
    }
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

function connectFlvStream(slot: VideoSlot, cellIndex: number, url: string, streamId: string) {
  vlog('[VIDEO DEBUG] connectFlvStream called', { url, streamId, cellIndex })

  if (slot.ws) {
    slot.ws.close()
    slot.ws = null
  }
  if (slot.player) {
    slot.player.stop()
    slot.player = null
  }
  if (streamId) decoderPool.stop(streamId)

  slot.isFlv = true
  slot.isHls = false
  slot.videoUrl = url
  slot.streamUrl = url
  slot.streamActive = true
  slot.connecting = true
  slot.signalLost = false

  vlog('[VIDEO DEBUG] FLV stream configured', { cellIndex, url, isFlv: slot.isFlv })
}

function connectHlsStream(slot: VideoSlot, cellIndex: number, url: string, streamId: string) {
  vlog('[VIDEO DEBUG] connectHlsStream called', { url, streamId, cellIndex })

  if (slot.ws) {
    slot.ws.close()
    slot.ws = null
  }
  if (slot.player) {
    slot.player.stop()
    slot.player = null
  }

  setTimeout(() => {
    const videoEl = document.createElement('video')
    videoEl.src = url
    videoEl.muted = true
    videoEl.playsInline = true
    videoEl.crossOrigin = 'anonymous'

    const canvas = canvasRefs.value.get(cellIndex)
    vlog('[VIDEO DEBUG] Initializing HLS player', { cellIndex, canvasExists: !!canvas })

    if (canvas) {
      const ctx = canvas.getContext('2d')
      let animId: number | null = null

      videoEl.onloadedmetadata = () => {
        vlog('[VIDEO DEBUG] HLS metadata loaded')
        slot.streamActive = true
        videoEl.play().catch((e) => vwarn('[VIDEO DEBUG] HLS play failed:', e))

        const render = () => {
          if (videoEl.readyState >= 2 && ctx) {
            const w = canvas.width || canvas.clientWidth || 640
            const h = canvas.height || canvas.clientHeight || 360
            ctx.drawImage(videoEl, 0, 0, w, h)
          }
          animId = requestAnimationFrame(render)
        }
        render()
      }

      videoEl.onerror = () => {
        vwarn('[VIDEO DEBUG] HLS stream error')
        slot.signalLost = true
        slot.streamActive = false
        if (animId) cancelAnimationFrame(animId)
      }

      videoEl.onended = () => {
        vlog('[VIDEO DEBUG] HLS stream ended')
        slot.streamActive = false
        if (animId) cancelAnimationFrame(animId)
      }

      slot.videoEl = videoEl
      slot.streamUrl = url
    }
  }, 100)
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
  if (slot.ws) slot.ws.close()
  if (slot.xhr) slot.xhr.abort()
  if (slot.videoEl) {
    slot.videoEl.pause()
    slot.videoEl.src = ''
  }
  if (slot.player) slot.player.stop()
  if (slot.flvPlayerRef && typeof slot.flvPlayerRef.destroy === 'function') {
    slot.flvPlayerRef.destroy()
  }
  flvPlayerRefs.value.delete(index)
  // 清理 video URL 以停止播放
  slot.videoUrl = null
  slot.streamUrl = null
  videoSlots.value[index] = createEmptySlot()
  // 移除选中状态
  const selIdx = selectedDevices.value.findIndex((id) => id.includes(String(slot.device?.id)))
  if (selIdx >= 0) selectedDevices.value.splice(selIdx, 1)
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
    const player = el as InstanceType<typeof FlvPlayer>
    flvPlayerRefs.value.set(index, player)
    const slot = videoSlots.value[index]
    if (slot) {
      slot.flvPlayerRef = player
    }
  } else {
    flvPlayerRefs.value.delete(index)
  }
}

function setVideoRef(index: number, el: unknown) {
  if (el instanceof HTMLVideoElement) {
    videoRefs.value.set(index, el)
  }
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
    isHls: true,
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

// ====== [解码能力检测] WebCodecs 不可用时提示用户将走兼容路径 ======
function checkDecodeCapability() {
  if (typeof window.VideoDecoder === 'undefined') {
    ElMessage.warning('当前浏览器不支持 WebCodecs 硬解，视频将使用兼容模式（延迟可能增大）')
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
})

onUnmounted(() => {
  if (timeInterval) clearInterval(timeInterval)
  if (diagInterval) clearInterval(diagInterval)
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
