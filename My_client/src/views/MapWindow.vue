<template>
  <div class="map-window">
    <!-- 顶部标题栏 -->
    <div class="top-header">
      <h1>{{ settingsStore.home_page_name }}</h1>
      <div class="header-actions">
        <el-button type="primary" size="small" :loading="isRefreshing" @click="handleRefresh">
          <el-icon><Refresh /></el-icon>
          刷新
        </el-button>
      </div>
    </div>

    <!-- 主内容区 -->
    <div class="main-content">
      <!-- 左侧车辆列表（企业-车队-车辆层级） -->
      <VehicleSidebar
        :vehicle-tree-data="vehicleTreeData"
        :vehicle-count="vehicleCount"
        @node-click="handleNodeClick"
      />

      <!-- 调整手柄 -->
      <div ref="resizeHandle" class="resize-handle"></div>

      <!-- 右侧地图区域 -->
      <div ref="mapContainer" class="map-container">
        <!-- 地图类型切换 -->
        <MapToolbar v-model="mapType" @change="handleMapTypeChange" />

        <!-- 地图容器（单容器，由 initializeMap 根据 mapType 渲染不同底图） -->
        <div class="map-wrapper">
          <div ref="mapRef" class="map">
            <!-- 浮动车辆信息弹窗（OpenLayers Overlay） -->
            <div v-show="selectedVehicle" ref="popupRef" class="vehicle-popup">
              <div class="popup-close" @click="selectedVehicle = null">✕</div>
              <div class="popup-title">{{ selectedVehicle?.license_plate }}</div>
              <div class="popup-row">
                状态:
                <span :class="selectedVehicle?.status">
                  {{ selectedVehicle?.status === 'online' ? '在线' : '离线' }}
                </span>
              </div>
              <div class="popup-row">速度: {{ selectedVehicle?.speed || '0' }} km/h</div>
              <div class="popup-row">方向: {{ selectedVehicle?.direction || '静止' }}</div>
              <div class="popup-row">纬度: {{ selectedVehicle?.latitude?.toFixed(6) || '-' }}</div>
              <div class="popup-row">经度: {{ selectedVehicle?.longitude?.toFixed(6) || '-' }}</div>
            </div>
          </div>
        </div>

        <!-- 底部数据工具栏 -->
        <div class="data-toolbar" :style="toolbarStyle">
          <!-- 工具栏标题 + 标签页（同一行） -->
          <div class="toolbar-header">
            <div class="toolbar-left">
              <div class="toolbar-title">数据工具栏</div>
              <div class="toolbar-tabs-inline">
                <el-tabs v-model="activeTab" size="small" @tab-change="handleTabChange">
                  <el-tab-pane label="实时信息" name="realtime"></el-tab-pane>
                  <el-tab-pane label="车辆报警" name="alarm"></el-tab-pane>
                  <el-tab-pane label="交互内容" name="interaction"></el-tab-pane>
                </el-tabs>
              </div>
            </div>
            <div class="toolbar-stats">
              <span>总数: {{ vehicleCount }}</span>
              <span>在线: {{ onlineCount }}</span>
              <span>离线: {{ offlineCount }}</span>
              <span>报警: {{ alarmCount }}</span>
            </div>
          </div>

          <!-- 工具栏内容 -->
          <div class="toolbar-content">
            <!-- 数据表格 -->
            <div class="data-table">
              <!-- 实时信息表格 -->
              <div v-if="activeTab === 'realtime'" class="active-tab-realtime">
                <div class="table-header">
                  <div class="header-item" @mousedown="startResize(0, $event)">序号</div>
                  <div class="header-item" @mousedown="startResize(1, $event)">车辆号码</div>
                  <div class="header-item" @mousedown="startResize(2, $event)">时间</div>
                  <div class="header-item" @mousedown="startResize(3, $event)">速度方向</div>
                  <div class="header-item" @mousedown="startResize(4, $event)">定位状态</div>
                  <div class="header-item" @mousedown="startResize(5, $event)">里程(公里)</div>
                  <div class="header-item" @mousedown="startResize(6, $event)">总重(公斤)</div>
                  <div class="header-item" @mousedown="startResize(7, $event)">载重(公斤)</div>
                  <div class="header-item" @mousedown="startResize(8, $event)">报警</div>
                </div>
                <div class="table-body">
                  <div v-for="(vehicle, index) in mapVehicles" :key="vehicle.id" class="table-row">
                    <div class="row-item">{{ index + 1 }}</div>
                    <div class="row-item">{{ vehicle.license_plate }}</div>
                    <div class="row-item">{{ formatGpsTime(vehicle.gps_time) }}</div>
                    <div class="row-item">
                      速度: {{ vehicle.speed }}km/h 方向: {{ vehicle.direction }}
                    </div>
                    <div class="row-item">定位</div>
                    <div class="row-item">{{ vehicle.mileage }}</div>
                    <div class="row-item">{{ vehicle.totalWeight }}</div>
                    <div class="row-item">{{ vehicle.loadWeight }}</div>
                    <div class="row-item" :class="{ alarm: vehicle.alarm }">
                      {{ vehicle.alarm ? '1' : '0' }}
                    </div>
                  </div>
                </div>
              </div>

              <!-- 车辆报警表格 -->
              <div v-else-if="activeTab === 'alarm'" class="active-tab-alarm">
                <div class="table-header">
                  <div class="header-item" @mousedown="startResize(0, $event)">序号</div>
                  <div class="header-item" @mousedown="startResize(1, $event)">车牌</div>
                  <div class="header-item" @mousedown="startResize(2, $event)">报警时间</div>
                  <div class="header-item" @mousedown="startResize(3, $event)">报警类型</div>
                  <div class="header-item" @mousedown="startResize(4, $event)">报警内容</div>
                  <div class="header-item" @mousedown="startResize(5, $event)">处理状态</div>
                </div>
                <div class="table-body">
                  <div v-if="mapVehicles.filter((v) => v.alarm).length === 0" class="table-row">
                    <div class="row-item">没有车辆报警</div>
                  </div>
                  <div
                    v-for="(vehicle, index) in mapVehicles.filter((v) => v.alarm)"
                    v-else
                    :key="vehicle.id"
                    class="table-row"
                  >
                    <div class="row-item">{{ index + 1 }}</div>
                    <div class="row-item">{{ vehicle.license_plate }}</div>
                    <div class="row-item">{{ formatGpsTime(vehicle.gps_time) }}</div>
                    <div class="row-item">超载报警</div>
                    <div class="row-item">载重 {{ vehicle.loadWeight }} 超过限定值</div>
                    <div class="row-item">未处理</div>
                  </div>
                </div>
              </div>

              <!-- 交互内容表格 -->
              <div v-else-if="activeTab === 'interaction'" class="active-tab-interaction">
                <div class="table-header">
                  <div class="header-item" @mousedown="startResize(0, $event)">序号</div>
                  <div class="header-item" @mousedown="startResize(1, $event)">车牌</div>
                  <div class="header-item" @mousedown="startResize(2, $event)">感知终端</div>
                  <div class="header-item" @mousedown="startResize(3, $event)">接收/发送时间</div>
                  <div class="header-item" @mousedown="startResize(4, $event)">指令</div>
                  <div class="header-item" @mousedown="startResize(5, $event)">消息内容</div>
                </div>
                <div class="table-body">
                  <div v-for="(vehicle, index) in mapVehicles" :key="vehicle.id" class="table-row">
                    <div class="row-item">{{ index + 1 }}</div>
                    <div class="row-item">{{ vehicle.license_plate }}</div>
                    <div class="row-item">
                      终端: TERM{{ vehicle.id }}, 传感器1: SENS{{ vehicle.id }}-1, 传感器2: SENS{{
                        vehicle.id
                      }}-2
                    </div>
                    <div class="row-item">{{ formatGpsTime(vehicle.gps_time) }}</div>
                    <div class="row-item">位置查询</div>
                    <div class="row-item">
                      实时位置: {{ vehicle.location }}, 速度: {{ vehicle.speed }}km/h, 载重:
                      {{ vehicle.loadWeight }}kg
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 车辆详情通过地图浮动弹窗展示，旧固定面板已移除 -->

    <!-- 底部信息栏 -->
    <div class="bottom-info-bar">
      <div class="info-item">
        <span class="info-label">日期：</span>
        <span class="info-value">{{ currentDate }}</span>
      </div>
      <div class="info-item">
        <span class="info-label">服务器IP：</span>
        <span class="info-value">{{ serverIp }}:{{ serverPort }}</span>
      </div>
      <div class="info-item">
        <span class="info-label">在线车辆：</span>
        <span class="info-value online">{{ onlineCount }}</span>
      </div>
      <div class="info-item">
        <span class="info-label">离线车辆：</span>
        <span class="info-value offline">{{ offlineCount }}</span>
      </div>
      <div class="info-item">
        <span class="info-label">今日已处理报警：</span>
        <span class="info-value processed">{{ processedAlarmCount }}</span>
      </div>
      <div class="info-item">
        <span class="info-label">未处理报警：</span>
        <span class="info-value unprocessed">{{ unprocessedAlarmCount }}</span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import {
  ref,
  computed,
  onMounted,
  onUnmounted,
  defineAsyncComponent,
  nextTick,
  reactive,
} from 'vue'
import { ElMessage } from 'element-plus'
import logger from '@/utils/logger'
// 图标懒加载
const Refresh = defineAsyncComponent(() =>
  import('@element-plus/icons-vue').then((m) => ({ default: m.Refresh })),
)
import { useSettingsStore } from '@/stores/settings'
import api from '@/api'

// 异步组件导入
const MapToolbar = defineAsyncComponent(() => import('./components/map/MapToolbar.vue'))
const VehicleSidebar = defineAsyncComponent(() => import('./components/map/VehicleSidebar.vue'))
// MapMarkers/VehicleInfoPanel 已移除
// MapLegend 组件已隐藏（用户不再需要显示地图图层面板）
// const MapLegend = defineAsyncComponent(() => import('./components/map/MapLegend.vue'));

// OpenLayers 地图相关导入
import Map from 'ol/Map'
import View from 'ol/View'
import TileLayer from 'ol/layer/Tile'
import XYZ from 'ol/source/XYZ'
import VectorLayer from 'ol/layer/Vector'
import VectorSource from 'ol/source/Vector'
import { fromLonLat } from 'ol/proj'
import { Point } from 'ol/geom'
import Feature from 'ol/Feature'
import { Style, Circle, Fill, Stroke } from 'ol/style'
import Overlay from 'ol/Overlay'
import {
  getVecTileUrl,
  getCvaTileUrl,
  getOsmVecUrl,
  getOsmCvaUrl,
  getTiandituKey,
} from '@/utils/mapConfig'
// 巨型文件治理：分片标记渲染器已拆出（P2-3 优化）
import { useChunkedMarkerRender } from './mapWindow/markerChunkRenderer'

// 防抖函数
function debounce<T extends (...args: unknown[]) => void>(
  func: T,
  wait: number,
): (...args: Parameters<T>) => void {
  let timeout: ReturnType<typeof setTimeout> | null = null
  return (...args: Parameters<T>) => {
    if (timeout) clearTimeout(timeout)
    timeout = setTimeout(() => {
      func(...args)
    }, wait)
  }
}

// 节流函数
function throttle<T extends (...args: unknown[]) => void>(
  func: T,
  limit: number,
): (...args: Parameters<T>) => void {
  let inThrottle = false
  return (...args: Parameters<T>) => {
    if (!inThrottle) {
      func(...args)
      inThrottle = true
      setTimeout(() => (inThrottle = false), limit)
    }
  }
}

const settingsStore = useSettingsStore()

// 地图实例
let olMap: Map | null = null
let vehicleLayer: VectorLayer | null = null
let vehicleOverlay: Overlay | null = null
let dateInterval: ReturnType<typeof setInterval> | null = null
let gpsRefreshInterval: ReturnType<typeof setInterval> | null = null
const GPS_REFRESH_MS = 30000
let resizeObserver: ResizeObserver | null = null

// 通用鼠标事件类型

interface MapLayerInfo {
  id: number
  file: string
  visible: boolean
  minZoom: number
  maxZoom: number
  label?: string
}

interface GeoSetInfo {
  name: string
  projection: string
  center: string
  zoomLevel: number
  layers: MapLayerInfo[]
}

const isRefreshing = ref(false)
const mapRef = ref<HTMLElement>()
const popupRef = ref<HTMLElement>()
const localMapRef = ref<HTMLElement>()
const activeTab = ref('realtime')
const mapType = ref('tianditu')
const toolbarStyle = reactive({
  height: '180px',
  maxHeight: '180px',
  overflow: 'hidden' as const,
  flexShrink: '0',
  flexGrow: '0',
  flexBasis: '180px',
})
const tiandituKey = ref('')
const gaodeKey = ref('')
const localMapInfo = ref<GeoSetInfo | null>(null)

// 列宽调整相关变量
const resizingColumn = ref<number | null>(null)
const startX = ref(0)
const startWidth = ref(0)

// 侧边栏宽度调整相关变量
const mapContainer = ref<HTMLElement>()
const resizeHandle = ref<HTMLElement>()

// 后端车辆数据类型
interface BackendVehicle {
  vehicle_id: number
  license_plate: string
  status: number
  is_synced?: boolean
  online_status?: string
  alarm?: boolean
  speed?: string | number | null
  direction?: string | number | null
  mileage?: string
  load_weight?: string
  total_weight?: string
  location?: string
  latitude?: number | null
  longitude?: number | null
  gps_timestamp?: string | null
}

// 地图车辆数据类型（坐标由GPS API填充）
interface MapVehicle {
  id: number
  license_plate: string
  status: 'online' | 'offline'
  alarm: boolean
  speed: string
  direction: string
  mileage: string
  loadWeight: string
  totalWeight: string
  location: string
  longitude?: number
  latitude?: number
  gps_time?: string
}

interface VehicleNode {
  id: string
  name: string
  type: 'company' | 'group' | 'vehicle'
  status?: 'online' | 'offline'
  hasAlarm?: boolean
  speed?: string
  direction?: string
  mileage?: string
  loadWeight?: string
  totalWeight?: string
  location?: string
  latitude?: number
  longitude?: number
  gps_time?: string
  children?: VehicleNode[]
}

const vehicleTreeData = ref<VehicleNode[]>([])
const mapVehicles = ref<MapVehicle[]>([])
const selectedVehicle = ref<MapVehicle | null>(null)

// ========== P2-3: 地图标记分片渲染（实现已迁移至 ./mapWindow/markerChunkRenderer）==========
const { startChunkedMarkerRender, cleanupMarkerRender } = useChunkedMarkerRender(mapVehicles)

// 优化计算属性，使用缓存
const vehicleCount = computed(() => {
  let count = 0
  const countVehicles = (nodes: VehicleNode[]) => {
    for (const node of nodes) {
      if (node.type === 'vehicle') count++
      if (node.children) countVehicles(node.children)
    }
  }
  if (vehicleTreeData.value.length > 0) {
    countVehicles(vehicleTreeData.value)
  } else {
    count = mapVehicles.value.length
  }
  return count
})

// 缓存过滤结果，避免重复计算
const filteredVehicles = computed(() => {
  const vehicles = mapVehicles.value
  return {
    online: vehicles.filter((v) => v.status === 'online'),
    offline: vehicles.filter((v) => v.status === 'offline'),
    alarm: vehicles.filter((v) => v.alarm),
  }
})

const onlineCount = computed(() => filteredVehicles.value.online.length)
const offlineCount = computed(() => filteredVehicles.value.offline.length)
const alarmCount = computed(() => filteredVehicles.value.alarm.length)

// 转换数据格式以适配子组件
// mapVehiclesDisplay 和 selectedVehicleForMarkers 已移除（仅供MapMarkers假坐标覆盖层使用）

// 底部信息栏相关数据
const currentDate = ref('')
const serverIp = ref(localStorage.getItem('serverIp') || '127.0.0.1')
const serverPort = ref(localStorage.getItem('serverPort') || '9808')
const processedAlarmCount = ref(0)
const unprocessedAlarmCount = ref(0)

// 更新当前日期
function updateCurrentDate() {
  const now = new Date()
  const year = now.getFullYear()
  const month = String(now.getMonth() + 1).padStart(2, '0')
  const day = String(now.getDate()).padStart(2, '0')
  const hours = String(now.getHours()).padStart(2, '0')
  const minutes = String(now.getMinutes()).padStart(2, '0')
  const seconds = String(now.getSeconds()).padStart(2, '0')
  currentDate.value = `${year}-${month}-${day} ${hours}:${minutes}:${seconds}`
}

// 获取报警统计数据
async function updateAlarmStats() {
  try {
    const response = (await api.get('/api/alerts/stats')) as Record<string, unknown>
    const data = (response as Record<string, unknown>).data as Record<string, unknown>
    unprocessedAlarmCount.value = (data?.unprocessed as number) || 0
    processedAlarmCount.value = (data?.processed as number) || 0
  } catch (error) {
    logger.error('获取报警统计数据失败:', error)
    // 降级处理，使用本地计算
    unprocessedAlarmCount.value = mapVehicles.value.filter((v) => v.alarm).length
    processedAlarmCount.value = 0
  }
}

// GPS 实时位置数据类型
interface GpsPositionData {
  vehicle_id: number
  license_plate: string
  vehicle_name: string
  latitude: number
  longitude: number
  speed: number
  direction: number
  gps_time: string
  status: string
  address?: string | null
}

/// 从 /api/gps/realtime 获取车辆实时位置，并合并到 mapVehicles 中
async function fetchGpsAndEnrichVehicles() {
  try {
    // 拦截器已解包 ApiResponse.data，response 直接是 { positions, total, ... }
    const response = (await api.get('/api/gps/realtime')) as Record<string, unknown>
    const positions = (response.positions as GpsPositionData[]) || []
    if (positions.length === 0) return

    // 构建 vehicle_id -> GPS位置 的映射
    // 注意：全局 Map 已被 ol/Map 导入遮蔽，需用 globalThis.Map 取原生实现
    const gpsMap = new globalThis.Map<number, GpsPositionData>()
    for (const pos of positions) {
      gpsMap.set(pos.vehicle_id, pos)
    }

    // 将 GPS 坐标合并到现有 mapVehicles 中
    const enriched = mapVehicles.value.map((v) => {
      const gps = gpsMap.get(v.id)
      if (gps) {
        return {
          ...v,
          latitude: gps.latitude,
          longitude: gps.longitude,
          speed: String(gps.speed),
          direction: String(Math.round(gps.direction)),
          gps_time: gps.gps_time,
        }
      }
      return v
    })

    // 使用分片渲染更新，并等待分片完成后再刷新地图标记
    await startChunkedMarkerRender(enriched)

    // 分片渲染已完成，mapVehicles.value 已包含全部车辆，安全刷新标记
    await nextTick()
    updateVehicleMarkers()

    logger.debug(`[MapWindow] GPS 数据已加载: ${positions.length} 个车辆位置`)
  } catch (error) {
    logger.error('[MapWindow] 加载 GPS 实时位置失败:', error)
  }
}

async function buildVehicleTree() {
  try {
    // 从后端 API 获取车辆数据
    logger.debug('从后端获取车辆数据...')
    const vehicleResponse = (await api.get('/api/vehicles')) as Record<string, unknown>
    logger.debug('获取到车辆数据:', vehicleResponse)

    const vehicles = ((vehicleResponse.list || vehicleResponse.items) as BackendVehicle[]) || []

    // 尝试从组织单位API获取真实组织结构
    let orgName = '全部车辆'
    const groups: { id: string; name: string; children: VehicleNode[] }[] = []
    try {
      const orgResponse = (await api.get('/api/organizations')) as Record<string, unknown>
      const orgList = (orgResponse?.list || []) as Array<{ unit_id?: string; name: string }>
      if (orgList.length > 0) {
        orgName = orgList[0].name || '全部车辆'
        // 如果有多个组织，分别创建分组
        for (let i = 1; i < orgList.length; i++) {
          groups.push({ id: `group-${i}`, name: orgList[i].name || `车队${i}`, children: [] })
        }
      }
    } catch {
      // 组织API不可用时使用默认名称
    }

    // 构建车辆树根节点
    const rootNode: VehicleNode = {
      id: 'root',
      name: orgName,
      type: 'company',
      children: [],
    }

    // 默认分组（用于没有明确分组的车辆）
    const defaultGroup: VehicleNode = {
      id: 'group-default',
      name: groups.length > 0 ? '默认车队' : '车辆列表',
      type: 'group',
      children: [],
    }

    // 分配车辆到节点（坐标由后续 fetchGpsAndEnrichVehicles 填充）
    vehicles.forEach((v: BackendVehicle, index: number) => {
      const vehicleNode: VehicleNode = {
        id: `v-${v.vehicle_id}`,
        name: v.license_plate,
        type: 'vehicle',
        status:
          v.online_status === 'moving' ||
          v.online_status === 'stopped' ||
          v.online_status === 'online'
            ? 'online'
            : 'offline',
        hasAlarm: v.alarm || false,
        speed: v.speed != null ? (typeof v.speed === 'number' ? String(v.speed) : v.speed) : '0',
        direction:
          v.direction != null
            ? typeof v.direction === 'number'
              ? String(Math.round(v.direction))
              : v.direction
            : '静止',
        mileage: v.mileage || '0',
        loadWeight: v.load_weight || '0',
        totalWeight: v.total_weight || '0',
        location: v.location || '未知位置',
        latitude: v.latitude || undefined,
        longitude: v.longitude || undefined,
      }

      // 按索引轮询分配到各分组（后续可改为按 group_id 字段分组）
      if (groups.length > 0 && index > 0) {
        const groupIndex = (index - 1) % groups.length
        groups[groupIndex].children.push(vehicleNode)
      } else {
        defaultGroup.children!.push(vehicleNode)
      }
    })

    // 组装树结构
    const allGroups = [
      defaultGroup,
      ...groups.map((g) => ({
        id: g.id,
        name: g.name,
        type: 'group' as const,
        children: g.children,
      })),
    ]
    rootNode.children = allGroups
    vehicleTreeData.value = [rootNode]

    // 转换为地图车辆格式（直接使用后端返回的经纬度数据）
    const mapVehiclesData: MapVehicle[] = vehicles.map((v: BackendVehicle) => ({
      id: v.vehicle_id,
      license_plate: v.license_plate,
      status:
        v.online_status === 'moving' ||
        v.online_status === 'stopped' ||
        v.online_status === 'online'
          ? 'online'
          : 'offline',
      alarm: v.alarm || false,
      speed: v.speed != null ? (typeof v.speed === 'number' ? String(v.speed) : v.speed) : '0',
      direction:
        v.direction != null
          ? typeof v.direction === 'number'
            ? String(v.direction)
            : v.direction
          : '静止',
      mileage: v.mileage || '0',
      loadWeight: v.load_weight || '0',
      totalWeight: v.total_weight || '0',
      location: v.location || '未知位置',
      latitude: v.latitude || undefined,
      longitude: v.longitude || undefined,
      gps_time: v.gps_timestamp || undefined,
    }))

    // 使用分片渲染优化大量标记
    logger.debug(`[MapWindow] 开始分片渲染 ${mapVehiclesData.length} 个车辆标记`)
    void startChunkedMarkerRender(mapVehiclesData)
  } catch (error) {
    logger.error('获取车辆数据失败:', error)
    // 使用空数据作为 fallback
    vehicleTreeData.value = []
    cleanupMarkerRender()
  }
  logger.debug('buildVehicleTree 执行完成')
}

function handleNodeClick(data: VehicleNode) {
  if (data.type === 'vehicle') {
    // 从 mapVehicles 中查找最新的车辆数据（含 GPS 坐标）
    const vid = typeof data.id === 'string' ? parseInt(data.id.replace('v-', '')) : Number(data.id)
    const latest = mapVehicles.value.find((v) => v.id === vid)
    if (latest) {
      selectVehicle(latest as unknown as Record<string, unknown>)
    } else {
      selectVehicle(data as unknown as Record<string, unknown>)
    }
  } else if (data.type === 'company' || data.type === 'group') {
    // 组织/车队节点：聚焦第一个有GPS的车辆
    const findFirstVehicle = (nodes: VehicleNode[]): VehicleNode | null => {
      for (const n of nodes) {
        if (n.type === 'vehicle') return n
        if (n.children && n.children.length > 0) {
          const found = findFirstVehicle(n.children)
          if (found) return found
        }
      }
      return null
    }
    if (data.children && data.children.length > 0) {
      const first = findFirstVehicle(data.children)
      if (first) {
        const vid =
          typeof first.id === 'string' ? parseInt(first.id.replace('v-', '')) : Number(first.id)
        const latest = mapVehicles.value.find((v) => v.id === vid)
        if (latest) {
          selectVehicle(latest as unknown as Record<string, unknown>)
        }
      }
    }
  }
}

function selectVehicle(vehicle: Record<string, unknown>) {
  let mapVehicle: MapVehicle | null = null

  if ('mapX' in vehicle) {
    mapVehicle = vehicle as unknown as MapVehicle
  } else if ('x' in vehicle) {
    const v = vehicle as unknown as {
      id: number | string
      name: string
      status: string
      hasAlarm?: boolean
      speed?: string
      direction?: string
      mileage?: string
      loadWeight?: string
      totalWeight?: string
      location?: string
      x?: number
      y?: number
      latitude?: number
      longitude?: number
    }
    mapVehicle = {
      id: typeof v.id === 'string' ? parseInt(v.id.replace('v-', '')) : v.id,
      license_plate: v.name,
      status: v.status === 'online' || v.status === 'offline' ? v.status : 'offline',
      alarm: v.hasAlarm || false,
      speed: v.speed || '0',
      direction: v.direction || '静止',
      mileage: v.mileage || '0',
      loadWeight: v.loadWeight || '0',
      totalWeight: v.totalWeight || '0',
      location: v.location || '未知位置',
      latitude: v.latitude,
      longitude: v.longitude,
    }
  } else {
    // VehicleNode / MapVehicle 通用分支（左侧树点击 / 地图标记点击）
    const v = vehicle as {
      id?: string | number
      name?: string
      license_plate?: string
      status?: string
      hasAlarm?: boolean
      speed?: string | number
      direction?: string | number
      mileage?: string | number
      loadWeight?: string | number
      totalWeight?: string | number
      location?: string
      latitude?: number
      longitude?: number
    }
    const rawId = v.id ?? 0
    mapVehicle = {
      id: typeof rawId === 'string' ? parseInt(String(rawId).replace('v-', '')) : Number(rawId),
      license_plate: v.license_plate || v.name || '未知',
      status: (v.status === 'online' || v.status === 'offline' ? v.status : 'offline') as
        | 'online'
        | 'offline',
      alarm: v.hasAlarm || false,
      speed: String(v.speed || '0'),
      direction: String(v.direction || '静止'),
      mileage: String(v.mileage || '0'),
      loadWeight: String(v.loadWeight || '0'),
      totalWeight: String(v.totalWeight || '0'),
      location: v.location || '未知位置',
      latitude: v.latitude,
      longitude: v.longitude,
    }
  }

  if (mapVehicle) {
    selectedVehicle.value = selectedVehicle.value?.id === mapVehicle.id ? null : mapVehicle

    if (selectedVehicle.value && mapVehicle.longitude && mapVehicle.latitude) {
      panToVehicle(mapVehicle)
    }
  }
}

function panToVehicle(vehicle: MapVehicle) {
  if (!olMap || !vehicle.longitude || !vehicle.latitude) return

  const coords = fromLonLat([vehicle.longitude, vehicle.latitude])
  olMap.getView().setCenter(coords)
  olMap.getView().setZoom(14)

  // 同时将浮动弹窗定位到车辆位置
  if (vehicleOverlay) {
    vehicleOverlay.setPosition(coords)
  }

  logger.debug(
    `[MapWindow] 定位到车辆: ${vehicle.license_plate} (${vehicle.longitude}, ${vehicle.latitude})`,
  )
}

function handleMapTypeChange(type: string) {
  mapType.value = type
  // 清除旧地图实例
  if (olMap) {
    olMap.dispose()
    olMap = null
  }
  if (vehicleLayer) {
    vehicleLayer = null
  }
  // 清理旧的resizeObserver
  if (resizeObserver) {
    resizeObserver.disconnect()
    resizeObserver = null
  }
  if (type === 'local') {
    loadLocalMap()
  }
  // 统一通过 initializeMap 渲染
  nextTick(() => {
    const mapContainer = document.querySelector<HTMLElement>('.map-container')
    const mapWrapper = document.querySelector<HTMLElement>('.map-wrapper')
    const dataToolbar = document.querySelector<HTMLElement>('.data-toolbar')

    if (mapContainer && mapWrapper && dataToolbar) {
      const containerHeight = mapContainer.offsetHeight
      const toolbarHeight = 180
      const mapHeight = containerHeight - toolbarHeight - 50

      dataToolbar.style.height = toolbarHeight + 'px'
      dataToolbar.style.maxHeight = toolbarHeight + 'px'
      dataToolbar.style.overflow = 'hidden'

      mapWrapper.style.height = Math.max(mapHeight, 200) + 'px'
    }

    if (!mapRef.value) return
    const container = mapRef.value
    container.style.width = '100%'
    container.style.height = '100%'
    container.style.display = 'block'

    // 检查容器尺寸，确保容器有实际高度再初始化
    const checkContainerSize = () => {
      const rect = container.getBoundingClientRect()
      return rect.width > 0 && rect.height > 0
    }

    if (!checkContainerSize()) {
      logger.debug('地图容器尺寸为0，启动重试机制')
      let attempts = 0
      const maxAttempts = 20
      const checkInterval = setInterval(() => {
        attempts++
        if (checkContainerSize()) {
          clearInterval(checkInterval)
          initializeMap(container)
        } else if (attempts >= maxAttempts) {
          clearInterval(checkInterval)
          logger.warn(`地图容器尺寸仍为0，已重试${maxAttempts}次，强制设置高度后初始化`)
          const mapWrapper = container.parentElement
          if (mapWrapper) {
            mapWrapper.style.height = 'calc(100vh - 250px)'
          }
          container.style.height = '100%'
          initializeMap(container)
        } else {
          logger.debug(`地图容器尺寸为0，重试 ${attempts}/${maxAttempts}`)
        }
      }, 100)
      return
    }

    initializeMap(container)
  })
}

// 实际初始化地图的函数
function initializeMap(mapContainer: HTMLElement) {
  try {
    const layers: TileLayer[] = []
    const isLocal = mapType.value === 'local'

    if (isLocal) {
      // 本地地图（使用天地图瓦片）
      const vecUrl = getOsmVecUrl()
      if (vecUrl) {
        layers.push(
          new TileLayer({
            source: new XYZ({
              url: vecUrl,
              maxZoom: 18,
            }),
            zIndex: 1,
          }),
        )
      }
      // 注记图层
      const cvaUrl = getOsmCvaUrl()
      if (cvaUrl) {
        const labelLayer = new TileLayer({
          source: new XYZ({
            url: cvaUrl,
          }),
        })
        labelLayer.set('isLabelLayer', true)
        layers.push(labelLayer)
      }
    } else {
      // 矢量底图图层（天地图 or OSM，自动选择）
      const vecUrl = getVecTileUrl()
      if (vecUrl) {
        layers.push(
          new TileLayer({
            source: new XYZ({
              url: vecUrl,
            }),
          }),
        )
      }
      // 注记图层（仅天地图有独立注记层，OSM不需要）
      const cvaUrl = getCvaTileUrl()
      if (cvaUrl) {
        const labelLayer = new TileLayer({
          source: new XYZ({
            url: cvaUrl,
          }),
        })
        labelLayer.set('isLabelLayer', true)
        layers.push(labelLayer)
      }
    }

    const defaultCities = [
      [121.4737, 31.2304],
      [104.0668, 30.5728],
    ]
    let defaultCenter = defaultCities[0]
    let defaultZoom = 10

    // 验证坐标是否在中国范围内（经度73-136，纬度18-54）
    const isInChinaRange = (lng: number, lat: number): boolean => {
      return lng >= 73 && lng <= 136 && lat >= 18 && lat <= 54
    }

    // 如果有真实车辆数据，计算车辆中心点并自动适应
    if (mapVehicles.value.length > 0) {
      const vehiclesWithCoords = mapVehicles.value.filter(
        (v) =>
          v.longitude !== undefined &&
          v.latitude !== undefined &&
          v.longitude !== 0 &&
          v.latitude !== 0,
      )
      if (vehiclesWithCoords.length > 0) {
        // 过滤出在中国范围内的有效坐标车辆
        const validVehicles = vehiclesWithCoords.filter((v) =>
          isInChinaRange(v.longitude as number, v.latitude as number),
        )

        if (validVehicles.length > 0) {
          // 计算所有有效车辆的中心点
          const avgLng =
            validVehicles.reduce((sum, v) => sum + (v.longitude as number), 0) /
            validVehicles.length
          const avgLat =
            validVehicles.reduce((sum, v) => sum + (v.latitude as number), 0) / validVehicles.length
          defaultCenter = [avgLng, avgLat]

          // 计算缩放级别：根据车辆分布范围自动调整
          const lngRange =
            Math.max(...validVehicles.map((v) => v.longitude as number)) -
            Math.min(...validVehicles.map((v) => v.longitude as number))
          const latRange =
            Math.max(...validVehicles.map((v) => v.latitude as number)) -
            Math.min(...validVehicles.map((v) => v.latitude as number))
          const maxRange = Math.max(lngRange, latRange)

          // 根据范围计算合适的缩放级别
          if (maxRange > 10) defaultZoom = 6
          else if (maxRange > 5) defaultZoom = 7
          else if (maxRange > 2) defaultZoom = 8
          else if (maxRange > 1) defaultZoom = 9
          else defaultZoom = 11

          logger.debug(
            `根据 ${validVehicles.length} 辆有效车辆位置自动适应地图: 中心=[${avgLng.toFixed(4)}, ${avgLat.toFixed(4)}], 缩放级别=${defaultZoom}`,
          )
        } else {
          defaultCenter = defaultCities[0]
          logger.debug('车辆坐标不在中国范围内，使用默认城市（上海）')
        }
      } else {
        defaultCenter = defaultCities[0]
        logger.debug('车辆数据无有效坐标，使用默认城市（上海）')
      }
    } else {
      defaultCenter = defaultCities[0]
      logger.debug('无车辆数据，使用默认城市（上海）')
    }

    // 计算地图中心点
    const centerPoint = fromLonLat(defaultCenter)

    // 浮动弹窗 Overlay（点击标记时显示）
    vehicleOverlay = new Overlay({
      element: popupRef.value!,
      autoPan: { animation: { duration: 250 } },
      offset: [0, -10],
    })

    // 创建地图实例
    olMap = new Map({
      target: mapContainer,
      layers,
      overlays: [vehicleOverlay],
      view: new View({
        center: centerPoint,
        zoom: defaultZoom,
        maxZoom: 18,
        minZoom: 2,
      }),
    })

    // 地图加载完成后添加车辆标记
    olMap.on('rendercomplete', () => {
      updateVehicleMarkers()
    })

    // 添加ResizeObserver监听容器尺寸变化
    const mapResizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const { width, height } = entry.contentRect
        if (width > 0 && height > 0 && olMap) {
          logger.debug(`地图容器尺寸变化: ${width}x${height}`)
          olMap.updateSize()
        }
      }
    })
    mapResizeObserver.observe(mapContainer)

    // 保存observer引用以便清理
    resizeObserver = mapResizeObserver

    logger.debug(
      `地图初始化成功: 类型=${isLocal ? '本地' : '天地图'}, 中心点=[${defaultCenter[0]}, ${defaultCenter[1]}], 缩放级别=${defaultZoom}`,
    )
  } catch (error) {
    logger.error('天地图初始化失败:', error)
  }
}

// 更新车辆标记
function updateVehicleMarkers() {
  if (!olMap) return

  // 移除旧的车辆图层
  if (vehicleLayer) {
    olMap.removeLayer(vehicleLayer)
  }

  // 创建新的矢量源
  const vectorSource = new VectorSource()

  // 验证坐标是否在中国范围内（经度73-136，纬度18-54）
  const isInChinaRange = (lng: number, lat: number): boolean => {
    return lng >= 73 && lng <= 136 && lat >= 18 && lat <= 54
  }

  // 只显示有真实GPS坐标的车辆（无GPS数据的不在地图上显示）
  mapVehicles.value.forEach((vehicle) => {
    // 必须有真实经纬度才绘制标记
    const lng = vehicle.longitude
    const lat = vehicle.latitude
    if (!lng || !lat || lng === 0 || lat === 0) return
    // 坐标必须在中国范围内
    if (!isInChinaRange(lng, lat)) return

    const markerGeometry = new Point(fromLonLat([lng, lat]))
    const markerPoint = new Feature({
      geometry: markerGeometry,
      properties: {
        id: vehicle.id,
        name: vehicle.license_plate,
        status: vehicle.status,
        hasAlarm: vehicle.alarm,
      },
    })

    // 设置标记样式
    const markerStyle = new Style({
      image: new Circle({
        radius: 6,
        fill: new Fill({
          color: vehicle.status === 'online' ? '#67c23a' : '#909399',
        }),
        stroke: new Stroke({
          color: '#fff',
          width: 2,
        }),
      }),
    })

    markerPoint.setStyle(markerStyle)
    // 存储完整车辆数据供点击查询
    markerPoint.set('vehicleData', vehicle)
    vectorSource.addFeature(markerPoint)
  })

  // 创建车辆图层
  vehicleLayer = new VectorLayer({
    source: vectorSource,
    zIndex: 10,
  })

  olMap.addLayer(vehicleLayer)

  // 点击地图标记 → 在标记位置弹出信息浮层
  if (!olMap.get('_hasMarkerClick')) {
    olMap.set('_hasMarkerClick', true)
    olMap.on('click', (evt) => {
      let found = false
      olMap!.forEachFeatureAtPixel(evt.pixel, (feature) => {
        const vd = feature.get('vehicleData') as MapVehicle | undefined
        if (vd && !found) {
          found = true
          selectedVehicle.value = vd
          // 将浮层定位到标记坐标（标记均为 Point 几何）
          const geom = feature.getGeometry()
          if (geom instanceof Point && vehicleOverlay) {
            vehicleOverlay.setPosition(geom.getCoordinates())
          }
          return true
        }
        return false
      })
      if (!found) {
        selectedVehicle.value = null
        if (vehicleOverlay) vehicleOverlay.setPosition(undefined)
      }
    })
  }
}

async function loadLocalMap() {
  try {
    logger.debug('加载本地地图...')
    const resp = (await api.get('/api/map/metadata')) as Record<string, unknown> | null
    // 拦截器已解包 ApiResponse.data；若返回仍嵌套 data 层则取内层
    const data = (
      resp && resp.data && typeof resp.data === 'object' ? resp.data : resp
    ) as GeoSetInfo | null
    if (data) {
      localMapInfo.value = data
      ElMessage.success(`已加载本地地图: ${data.name}`)
    } else {
      // 降级：使用内置元数据
      localMapInfo.value = {
        name: '2014年版中国地图',
        projection: 'WGS84',
        center: '104.195, 35.861',
        zoomLevel: 5,
        layers: [
          { id: 1, file: '省界.MAP', label: '省级边界', visible: true, minZoom: 2, maxZoom: 8 },
          { id: 2, file: '市界.MAP', label: '市级边界', visible: true, minZoom: 6, maxZoom: 10 },
          { id: 3, file: '县界.MAP', label: '县级边界', visible: true, minZoom: 8, maxZoom: 12 },
          { id: 4, file: '高速.MAP', label: '高速公路', visible: true, minZoom: 4, maxZoom: 14 },
          { id: 5, file: '国道.MAP', label: '国道', visible: true, minZoom: 5, maxZoom: 14 },
          { id: 6, file: '省道.MAP', label: '省道', visible: true, minZoom: 6, maxZoom: 14 },
          { id: 7, file: '县道.MAP', label: '县道', visible: true, minZoom: 7, maxZoom: 14 },
          { id: 8, file: '水系.MAP', label: '水系', visible: true, minZoom: 3, maxZoom: 12 },
          { id: 9, file: '绿地.MAP', label: '绿地', visible: true, minZoom: 8, maxZoom: 16 },
          {
            id: 10,
            file: '建成区界.MAP',
            label: '建成区边界',
            visible: true,
            minZoom: 10,
            maxZoom: 16,
          },
        ],
      }
      ElMessage.success('已加载本地地图(内置元数据)')
    }
  } catch (error) {
    logger.error('加载本地地图失败:', error)
    ElMessage.warning('加载本地地图失败，使用默认视图')
  }
}

// 初始化本地地图（使用高德瓦片作为底图）
// 防抖处理的刷新函数
const handleRefresh = debounce(async () => {
  isRefreshing.value = true
  try {
    await buildVehicleTree()
    ElMessage.success('数据已刷新')
  } catch (error) {
    logger.error('刷新数据失败:', error)
    ElMessage.error('刷新数据失败')
  } finally {
    isRefreshing.value = false
  }
}, 300)

// 标签页切换函数
function handleTabChange(tabName: string) {
  activeTab.value = tabName
  logger.debug('切换到标签页:', tabName)
}

// 列宽调整功能
function startResize(columnIndex: number, event: MouseEvent) {
  event.preventDefault()
  resizingColumn.value = columnIndex
  startX.value = event.clientX

  // 获取当前列的宽度
  const headerItems = document.querySelectorAll(`.active-tab-${activeTab.value} .header-item`)
  const column = headerItems[columnIndex]
  if (column) {
    startWidth.value = column.clientWidth
  }

  // 添加全局鼠标事件监听器
  document.addEventListener('mousemove', resizeColumn)
  document.addEventListener('mouseup', stopResize)

  // 添加调整中状态
  if (column) {
    column.classList.add('resizing')
  }
}

// 节流处理的列宽调整函数
const resizeColumn = throttle((event: unknown) => {
  if (resizingColumn.value === null) return
  const me = event as MouseEvent
  const deltaX = me.clientX - startX.value
  const newWidth = startWidth.value + deltaX

  // 最小宽度限制
  if (newWidth < 50) return

  // 设置新宽度
  const headerItems = document.querySelectorAll(`.active-tab-${activeTab.value} .header-item`)
  const column = headerItems[resizingColumn.value]
  if (column) {
    ;(column as HTMLElement).style.width = `${newWidth}px`
  }

  // 同时调整表格行中对应列的宽度
  const rowItems = document.querySelectorAll(
    `.active-tab-${activeTab.value} .row-item:nth-child(${resizingColumn.value + 1})`,
  )
  rowItems.forEach((item) => {
    ;(item as HTMLElement).style.width = `${newWidth}px`
  })
}, 16) // 约60fps

function stopResize() {
  // 移除调整中状态
  const headerItems = document.querySelectorAll(`.active-tab-${activeTab.value} .header-item`)
  headerItems.forEach((item) => {
    item.classList.remove('resizing')
  })

  // 移除全局鼠标事件监听器
  document.removeEventListener('mousemove', resizeColumn)
  document.removeEventListener('mouseup', stopResize)

  // 重置状态
  resizingColumn.value = null
  startX.value = 0
  startWidth.value = 0
}

function formatGpsTime(timeStr: string | null | undefined): string {
  if (!timeStr) return '-'
  try {
    const date = new Date(timeStr)
    if (isNaN(date.getTime())) return '-'
    return date.toLocaleString('zh-CN', {
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    })
  } catch {
    return '-'
  }
}

// 组件卸载时清除定时器和地图实例
onUnmounted(() => {
  // 清理日期更新定时器
  if (dateInterval) {
    clearInterval(dateInterval)
    dateInterval = null
  }

  // 清理 GPS 刷新定时器
  if (gpsRefreshInterval) {
    clearInterval(gpsRefreshInterval)
    gpsRefreshInterval = null
  }

  // 清理分片渲染定时器
  cleanupMarkerRender()

  // 清理 ResizeObserver
  if (resizeObserver) {
    resizeObserver.disconnect()
    resizeObserver = null
  }

  // 清理 OpenLayers 地图实例
  if (olMap) {
    olMap.dispose()
    olMap = null
  }
})

onMounted(async () => {
  logger.debug('MapWindow onMounted 开始执行')
  settingsStore.loadHomePageName()
  tiandituKey.value = getTiandituKey()
  gaodeKey.value = localStorage.getItem('gaodeKey') || ''

  try {
    logger.debug('开始获取车辆数据...')
    await buildVehicleTree()
    logger.debug('车辆数据获取完成')

    // 加载GPS实时位置数据并合并到车辆标记中
    await fetchGpsAndEnrichVehicles()
  } catch (error) {
    logger.error('初始化车辆数据失败:', error)
  }

  // 等待DOM更新完成后再初始化地图
  logger.debug('等待DOM更新...')
  await nextTick()
  logger.debug('DOM更新完成')

  logger.debug('开始初始化地图...')
  logger.debug('mapRef.value:', mapRef.value)
  logger.debug('localMapRef.value:', localMapRef.value)
  logger.debug('mapType.value:', mapType.value)

  // 统一初始化地图
  logger.debug('初始化地图...')
  handleMapTypeChange(mapType.value)

  // 初始化底部信息栏数据
  logger.debug('初始化底部信息栏数据...')
  updateCurrentDate()
  await updateAlarmStats()
  logger.debug('底部信息栏数据初始化完成')

  // 每秒更新日期时间
  logger.debug('设置日期时间更新定时器...')
  dateInterval = setInterval(updateCurrentDate, 1000)

  // 定时刷新 GPS 实时位置（车辆位置自动更新）
  gpsRefreshInterval = setInterval(async () => {
    try {
      await fetchGpsAndEnrichVehicles()
    } catch (e) {
      logger.error('[MapWindow] 定时刷新 GPS 失败:', e)
    }
  }, GPS_REFRESH_MS)

  setTimeout(() => {
    const mapContainer = document.querySelector<HTMLElement>('.map-container')
    const mapWrapper = document.querySelector<HTMLElement>('.map-wrapper')
    const dataToolbar = document.querySelector<HTMLElement>('.data-toolbar')

    if (mapContainer && mapWrapper && dataToolbar) {
      const containerHeight = mapContainer.offsetHeight
      const toolbarHeight = 180
      const mapHeight = containerHeight - toolbarHeight - 50

      dataToolbar.style.setProperty('height', toolbarHeight + 'px', 'important')
      dataToolbar.style.setProperty('max-height', toolbarHeight + 'px', 'important')
      dataToolbar.style.setProperty('overflow', 'hidden', 'important')
      dataToolbar.style.setProperty('flex-shrink', '0', 'important')
      dataToolbar.style.setProperty('flex-grow', '0', 'important')
      dataToolbar.style.setProperty('flex-basis', toolbarHeight + 'px', 'important')

      mapWrapper.style.setProperty('height', Math.max(mapHeight, 200) + 'px', 'important')

      const mapDiv = document.querySelector<HTMLElement>('.map')
      if (mapDiv) {
        mapDiv.style.setProperty('height', '100%', 'important')
      }
    }
  }, 1000)

  logger.debug('MapWindow onMounted 执行完成')
})
</script>

<style scoped lang="scss" src="./mapWindow/mapWindow.scss"></style>
