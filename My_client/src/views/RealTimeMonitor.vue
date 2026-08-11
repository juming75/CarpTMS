<template>
  <div class="realtime-monitor">
    <!-- 头部工具栏 -->
    <div class="monitor-header">
      <h2>货物运输实时监管大屏</h2>

      <div class="header-stats">
        <div class="stat-item">
          <div class="stat-label">累计发货</div>
          <div class="stat-value">{{ stats.totalShipment }}吨</div>
        </div>
        <div class="stat-item">
          <div class="stat-label">累计卸货</div>
          <div class="stat-value">{{ stats.totalUnload }}吨</div>
        </div>
        <div class="stat-item">
          <div class="stat-label">在途车辆</div>
          <div class="stat-value">{{ stats.inTransit }}辆</div>
        </div>
        <div class="stat-item">
          <div class="stat-label">运力</div>
          <div class="stat-value">{{ stats.capacity }}吨</div>
        </div>
      </div>
    </div>

    <!-- 主体内容 -->
    <div class="monitor-content">
      <!-- 左侧控制工具栏 -->
      <div class="control-sidebar">
        <!-- 运输载具列表栏 -->
        <div class="control-section">
          <div class="section-header" @click="toggleVehiclesPanel">
            <h3>装备列表</h3>
            <el-icon v-if="vehiclesPanelOpen"><ArrowUp /></el-icon>
            <el-icon v-else><ArrowDown /></el-icon>
          </div>
          <div v-if="vehiclesPanelOpen" class="section-content">
            <div class="vehicle-list">
              <div
                v-for="vehicle in vehicles"
                :key="vehicle.id"
                class="vehicle-item"
                :class="{ selected: selectedVehicle?.id === vehicle.id }"
                @click="selectVehicle(vehicle)"
              >
                <div class="vehicle-icon">
                  <el-icon :color="getVehicleColor(Number(vehicle.status))"><Van /></el-icon>
                </div>
                <div class="vehicle-info">
                  <div class="vehicle-name">{{ vehicle.licensePlate }}</div>
                  <div class="vehicle-status-row">
                    <span
                      :class="['status-dot', vehicle.status === 1 ? 'online' : 'offline']"
                    ></span>
                    <span class="vehicle-status">
                      {{ getStatusText(vehicle.status as number) }}
                    </span>
                    <!-- 终端信息 -->
                    <template v-if="vehicle.terminalCount && vehicle.terminalCount > 0">
                      <template v-if="vehicle.primaryTerminalNo">
                        <el-tag type="danger" size="small" class="terminal-mini">
                          主{{ vehicle.primaryTerminalNo.slice(-8) }}
                        </el-tag>
                      </template>
                      <el-tag
                        v-if="vehicle.terminalCount > 1"
                        type="info"
                        size="small"
                        class="terminal-mini"
                      >
                        +{{ vehicle.terminalCount - 1 }}
                      </el-tag>
                    </template>
                    <span v-else class="no-terminal">未绑定</span>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- 货物装卸节点 -->
        <div class="control-section">
          <div class="section-header" @click="toggleNodesPanel">
            <h3>货物装卸节点</h3>
            <el-icon v-if="nodesPanelOpen"><ArrowUp /></el-icon>
            <el-icon v-else><ArrowDown /></el-icon>
          </div>
          <div v-if="nodesPanelOpen" class="section-content">
            <el-tabs v-model="activeNodeTab">
              <el-tab-pane label="发货节点">
                <div class="node-list">
                  <div v-for="node in shippingNodes" :key="node.id" class="node-item shipping-node">
                    <div class="node-name">{{ node.name }}</div>
                    <div class="node-info">{{ node.address }}</div>
                    <div class="node-stats">今日发货: {{ node.dailyShipment }}吨</div>
                  </div>
                </div>
              </el-tab-pane>
              <el-tab-pane label="卸货节点">
                <div class="node-list">
                  <div
                    v-for="node in unloadingNodes"
                    :key="node.id"
                    class="node-item unloading-node"
                  >
                    <div class="node-name">{{ node.name }}</div>
                    <div class="node-info">{{ node.address }}</div>
                    <div class="node-stats">今日卸货: {{ node.dailyUnload }}吨</div>
                  </div>
                </div>
              </el-tab-pane>
              <el-tab-pane label="其他装卸位置">
                <div class="node-list">
                  <div v-for="node in otherNodes" :key="node.id" class="node-item other-node">
                    <div class="node-name">{{ node.name }}</div>
                    <div class="node-info">{{ node.address }}</div>
                  </div>
                </div>
              </el-tab-pane>
            </el-tabs>
          </div>
        </div>
      </div>

      <!-- 右侧内容区域 -->
      <div class="content-section">
        <!-- 地图区域 -->
        <div class="map-section">
          <!-- 地图类型切换 -->
          <div class="map-type-switch">
            <el-radio-group v-model="mapType" size="small">
              <el-radio-button value="tianditu">天地图</el-radio-button>
              <el-radio-button value="local">本地地图</el-radio-button>
            </el-radio-group>
          </div>

          <!-- 地图容器 -->
          <div ref="mapContainer" class="map-container"></div>
          <div v-if="loading" class="map-loading">
            <el-icon class="is-loading"><Loading /></el-icon>
            <span>{{ mapType === 'tianditu' ? '天地图加载中...' : '本地地图加载中...' }}</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onUnmounted, nextTick, watch, onErrorCaptured } from 'vue'
import { ArrowUp, ArrowDown, Van, Loading } from '@element-plus/icons-vue'
import { ElMessage } from 'element-plus'
import { Map } from 'ol'
import { View } from 'ol'
import { Tile as TileLayer } from 'ol/layer'
import { XYZ } from 'ol/source'
import { Vector as VectorLayer } from 'ol/layer'
import { Vector as VectorSource } from 'ol/source'
import { fromLonLat } from 'ol/proj'
import { Point } from 'ol/geom'
import { Feature } from 'ol'
import { Style, Circle, Fill, Stroke } from 'ol/style'
import api, { bffApi } from '@/api'
import type { components } from '@/types/generated/api'
import { throttle, MemoryMonitor } from '@/utils/performance'
import { getVecTileUrl, getCvaTileUrl, getOsmVecUrl } from '@/utils/mapConfig'
import { logger } from '@/utils/logger'
import { logService } from '@/services/logService'

// 面板控制
const vehiclesPanelOpen = ref(true)
const nodesPanelOpen = ref(true)
const activeNodeTab = ref('0')
const mapType = ref('tianditu')
const loading = ref(true)
const mapContainer = ref<HTMLElement | null>(null)
const mapInstance = ref<Map | null>(null)
const nodeLayer = ref<object | null>(null)

onErrorCaptured((err, instance, info) => {
  logger.error('[RealTimeMonitor] Component error:', err)
  logService.error(
    '[RealTimeMonitor] Component error captured',
    {
      errorMessage: err.message,
      componentName: instance?.$options?.name || 'Unknown',
      info,
    },
    err,
  )
  return false
})

// 后端车辆数据类型：由 openapi-typescript 从 openapi.json 生成（npm run generate:api），与后端 VehicleResponse 契约锁定
type BackendVehicle = components['schemas']['VehicleResponse']

// 车辆类型定义
interface VehicleItem {
  id: number
  licensePlate: string
  status: number | string
  terminalCount?: number | null
  primaryTerminalNo?: string | null
}

const selectedVehicle = ref<VehicleItem | null>(null)

// 统计数据
interface Stats {
  totalShipment: number
  totalUnload: number
  inTransit: number
  capacity: number
}

const stats = ref<Stats>({
  totalShipment: 0,
  totalUnload: 0,
  inTransit: 0,
  capacity: 0,
})

// 运输载具数据
const vehicles = ref<VehicleItem[]>([])

// 节点类型定义
interface Node {
  id: number
  name: string
  type: string
  latitude: number
  longitude: number
  status: number
  address?: string
  dailyShipment?: number
  dailyUnload?: number
}

// 装卸节点数据
const shippingNodes = ref<Node[]>([])
const unloadingNodes = ref<Node[]>([])
const otherNodes = ref<Node[]>([])

// 后端节点数据类型
interface BackendNode {
  id: number
  name: string
  type: string
  latitude: number
  longitude: number
  status: number
}

// 加载数据
const loadData = async () => {
  try {
    // 加载车辆数据
    logger.debug('开始加载车辆数据...')
    const vehicleResponse = (await api.get('/api/vehicles')) as Record<string, unknown>
    // 后端 PagedResponse 使用 list 字段（非 items）
    const vehicleList =
      (vehicleResponse?.list as BackendVehicle[] | undefined) ??
      (vehicleResponse?.items as BackendVehicle[] | undefined)
    if (vehicleList) {
      vehicles.value = vehicleList.map((vehicle: BackendVehicle) => ({
        id: vehicle.vehicle_id,
        licensePlate: vehicle.license_plate,
        status: vehicle.status || 1,
        terminalCount: vehicle.terminal_count,
        primaryTerminalNo: vehicle.primary_terminal_no,
      }))
      logger.debug('车辆数据加载完成:', vehicles.value.length, '辆')
    }

    // 加载车辆汇总（BFF 聚合：总数/在线/离线，在线口径=GPS 心跳 60s 内）
    logger.debug('开始加载车辆汇总...')
    const vehicleSummary = await bffApi.getVehicleSummary()
    logger.debug('车辆汇总数据加载完成:', vehicleSummary)

    // 加载称重统计数据
    logger.debug('开始加载称重统计数据...')
    const weighingStatsResponse = (await api.get('/api/statistics/weighing')) as unknown as Record<
      string,
      unknown
    >
    logger.debug('称重统计数据加载完成:', weighingStatsResponse)

    // 加载装卸节点数据
    logger.debug('开始加载装卸节点数据...')
    const nodesResponse = (await api.get('/api/location/places')) as unknown as Record<
      string,
      unknown
    >
    logger.debug('装卸节点数据加载完成:', nodesResponse)

    // 处理统计数据
    if (weighingStatsResponse) {
      const ws = weighingStatsResponse as Record<string, unknown>
      stats.value = {
        totalShipment: (ws.total_weight as number) || 0,
        totalUnload: (ws.total_weight as number) || 0,
        inTransit: vehicleSummary.active_vehicles || 0,
        capacity: (vehicleSummary.total_vehicles || 0) * 50,
      }
    }

    // 处理装卸节点数据
    const nr = nodesResponse as Record<string, unknown> | null
    const items = nr ? nr['list'] || nr['items'] || [] : []
    if (Array.isArray(items)) {
      const nodeList = items as BackendNode[]
      shippingNodes.value = nodeList
        .filter((node: BackendNode) => node.type === 'shipping')
        .map((node: BackendNode) => ({
          id: node.id,
          name: node.name,
          type: node.type,
          latitude: node.latitude,
          longitude: node.longitude,
          status: 1,
        }))
      unloadingNodes.value = nodeList
        .filter((node: BackendNode) => node.type === 'unloading')
        .map((node: BackendNode) => ({
          id: node.id,
          name: node.name,
          type: node.type,
          latitude: node.latitude,
          longitude: node.longitude,
          status: 1,
        }))
      otherNodes.value = nodeList
        .filter((node: BackendNode) => node.type !== 'shipping' && node.type !== 'unloading')
        .map((node: BackendNode) => ({
          id: node.id,
          name: node.name,
          type: node.type,
          latitude: node.latitude,
          longitude: node.longitude,
          status: 1,
        }))
    }
  } catch (error) {
    logger.error('加载数据失败:', error)
    ElMessage.error('加载数据失败')

    // 保持数据为空，不使用默认数据
    vehicles.value = []
    stats.value = {
      totalShipment: 0,
      totalUnload: 0,
      inTransit: 0,
      capacity: 0,
    }
    shippingNodes.value = []
    unloadingNodes.value = []
    otherNodes.value = []
  }
}

// 面板控制方法
const toggleVehiclesPanel = () => {
  vehiclesPanelOpen.value = !vehiclesPanelOpen.value
}

const toggleNodesPanel = () => {
  nodesPanelOpen.value = !nodesPanelOpen.value
}

// 选择车辆
const selectVehicle = (vehicle: VehicleItem) => {
  selectedVehicle.value = vehicle
}

// 工具函数

const getStatusText = (status: number) => {
  const statusMap: Record<number, string> = {
    1: '在线',
    2: '离线',
    3: '报警',
    4: '未知',
  }
  return statusMap[status] || '未知'
}

const getVehicleColor = (status: number) => {
  switch (status) {
    case 1:
      return '#67C23A'
    case 2:
      return '#909399'
    case 3:
      return '#F56C6C'
    default:
      return '#909399'
  }
}

// 初始化地图（含有限重试，避免无限循环）
const MAX_MAP_RETRIES = 50
let mapRetryCount = 0

const initMap = async () => {
  try {
    await nextTick()

    if (!mapContainer.value) {
      mapRetryCount++
      if (mapRetryCount > MAX_MAP_RETRIES) {
        logger.error(`地图容器重试超限(${MAX_MAP_RETRIES}次)，放弃初始化`)
        return
      }
      logger.error(`地图容器不存在(${mapRetryCount}/${MAX_MAP_RETRIES})，100ms后重试...`)
      setTimeout(() => {
        initMap()
      }, 100)
      return
    }

    // 检查父容器尺寸
    const mapSection = mapContainer.value.parentElement
    if (mapSection) {
      logger.debug('地图容器父元素尺寸:', mapSection.getBoundingClientRect())
      // 确保父容器有正确的尺寸
      mapSection.style.width = '100%'
      mapSection.style.height = '100%'
    }

    // 检查容器尺寸
    const checkContainerSize = () => {
      if (!mapContainer.value) return false
      const rect = mapContainer.value.getBoundingClientRect()
      logger.debug('地图容器尺寸:', rect)
      return rect.width > 0 && rect.height > 0
    }

    if (!checkContainerSize()) {
      mapRetryCount++
      if (mapRetryCount > MAX_MAP_RETRIES) {
        logger.error(`地图容器尺寸重试超限(${MAX_MAP_RETRIES}次)，使用固定尺寸继续`)
        mapContainer.value.style.width = '800px'
        mapContainer.value.style.height = '600px'
        // 继续执行，不返回
      } else {
        logger.debug(`地图容器尺寸为0(${mapRetryCount}/${MAX_MAP_RETRIES})，100ms后重试...`)
        mapContainer.value.style.width = '800px'
        mapContainer.value.style.height = '600px'
        setTimeout(() => {
          initMap()
        }, 100)
        return
      }
    }

    // 重置重试计数（初始化成功）
    mapRetryCount = 0

    // 确保地图容器有正确的尺寸
    mapContainer.value.style.width = '100%'
    mapContainer.value.style.height = '100%'
    mapContainer.value.innerHTML = ''

    let baseLayer: TileLayer

    if (mapType.value === 'tianditu') {
      const tiandituUrl = getVecTileUrl()
      const cvaUrl = getCvaTileUrl()

      // 天地图有Key时用天地图，否则自动fallback到OSM
      const vecUrl = tiandituUrl || getOsmVecUrl()
      const vectorSource = new XYZ({
        url: vecUrl,
      })

      const vectorLayer = new TileLayer({
        source: vectorSource,
      })

      // 注记层（仅天地图有）
      if (cvaUrl && tiandituUrl) {
        const labelSource = new XYZ({ url: cvaUrl })
        const labelLayer = new TileLayer({ source: labelSource })
        baseLayer = vectorLayer
        baseLayer.set('labelLayer', labelLayer)
      } else {
        baseLayer = vectorLayer
      }
    } else {
      // 本地地图 → 使用OSM（通过后端代理，避免CORS/混合内容问题）
      const localSource = new XYZ({
        url: getOsmVecUrl(),
      })

      baseLayer = new TileLayer({
        source: localSource,
      })
    }

    const layers = [baseLayer]
    if (baseLayer.get('labelLayer')) {
      layers.push(baseLayer.get('labelLayer'))
    }

    const map = new Map({
      target: mapContainer.value as HTMLElement,
      layers: layers,
      view: new View({
        center: fromLonLat([104.195, 35.861]),
        zoom: 5,
        maxZoom: 18,
        minZoom: 2,
      }),
    })

    mapInstance.value = map

    map.on('rendercomplete', () => {
      drawNodes()
      loading.value = false
    })
  } catch (error) {
    logger.error('地图初始化失败:', error)
    loading.value = false
    // 发生错误后，1000ms后重试
    setTimeout(() => {
      initMap()
    }, 1000)
  }
}

// 绘制装卸节点
const drawNodes = () => {
  if (!mapInstance.value) return

  if (nodeLayer.value && mapInstance.value) {
    mapInstance.value.removeLayer(
      nodeLayer.value as unknown as Parameters<typeof mapInstance.value.removeLayer>[0],
    )
  }

  const vectorSource = new VectorSource()

  shippingNodes.value.forEach((node) => {
    if (!node.latitude || !node.longitude) return

    const markerGeometry = new Point(fromLonLat([node.longitude, node.latitude]))
    const markerPoint = new Feature({
      geometry: markerGeometry,
      properties: { node: node, type: 'shipping' },
    })

    const markerStyle = new Style({
      image: new Circle({
        radius: 8,
        fill: new Fill({ color: '#409eff' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    })

    markerPoint.setStyle(markerStyle)
    vectorSource.addFeature(markerPoint)
  })

  unloadingNodes.value.forEach((node) => {
    if (!node.latitude || !node.longitude) return

    const markerGeometry = new Point(fromLonLat([node.longitude, node.latitude]))
    const markerPoint = new Feature({
      geometry: markerGeometry,
      properties: { node: node, type: 'unloading' },
    })

    const markerStyle = new Style({
      image: new Circle({
        radius: 8,
        fill: new Fill({ color: '#f56c6c' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    })

    markerPoint.setStyle(markerStyle)
    vectorSource.addFeature(markerPoint)
  })

  otherNodes.value.forEach((node) => {
    if (!node.latitude || !node.longitude) return

    const markerGeometry = new Point(fromLonLat([node.longitude, node.latitude]))
    const markerPoint = new Feature({
      geometry: markerGeometry,
      properties: { node: node, type: 'other' },
    })

    const markerStyle = new Style({
      image: new Circle({
        radius: 8,
        fill: new Fill({ color: '#909399' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    })

    markerPoint.setStyle(markerStyle)
    vectorSource.addFeature(markerPoint)
  })

  nodeLayer.value = new VectorLayer({
    source: vectorSource,
    zIndex: 8,
  })

  if (nodeLayer.value && mapInstance.value) {
    mapInstance.value.addLayer(
      nodeLayer.value as unknown as Parameters<typeof mapInstance.value.addLayer>[0],
    )
  }
}

// 定时器清理 - 防止内存泄漏
let refreshTimer: number | null = null
let memoryMonitor: ReturnType<typeof MemoryMonitor.getInstance> | null = null
const cleanupTimers = () => {
  if (refreshTimer !== null) {
    clearInterval(refreshTimer)
    refreshTimer = null
  }
}

// 初始化内存监控
const initMemoryMonitor = () => {
  memoryMonitor = MemoryMonitor.getInstance()
  memoryMonitor.startMonitoring(10000) // 每10秒采样一次
}

// 生命周期
onMounted(async () => {
  await loadData()
  initMemoryMonitor()

  // 初始化地图
  await nextTick()
  initMap()

  // 添加窗口 resize 监听
  window.addEventListener('resize', handleResizeThrottled)
})

onUnmounted(() => {
  // 清理定时器
  cleanupTimers()

  // 停止内存监控
  if (memoryMonitor) {
    memoryMonitor.stopMonitoring()
    logger.debug('[RealTimeMonitor] 内存报告:', memoryMonitor.getReport())
  }

  // 移除窗口 resize 监听
  window.removeEventListener('resize', handleResizeThrottled)

  // 清理地图实例 - 防止内存泄漏
  if (mapInstance.value) {
    try {
      // 移除所有图层
      const layers = mapInstance.value.getLayers()
      if (layers) {
        layers.forEach((layer: import('ol/layer/Base').default) => {
          mapInstance.value!.removeLayer(layer)
        })
      }
      // 销毁地图实例
      mapInstance.value.dispose()
    } catch (e) {
      logger.warn('[RealTimeMonitor] 清理地图实例时出错:', e)
    }
    mapInstance.value = null
  }

  // 清理图层引用
  nodeLayer.value = null
})

// 使用节流优化窗口 resize 处理
const handleResizeThrottled = throttle(() => {
  if (mapInstance.value) {
    mapInstance.value.updateSize()
  }
}, 100)

// 监听地图类型变化
watch(
  () => mapType.value,
  () => {
    // 监听地图类型变化
    loading.value = true
    if (mapInstance.value) {
      mapInstance.value.dispose()
      mapInstance.value = null
    }
    initMap()
  },
)
</script>

<style scoped>
.realtime-monitor {
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: #0a0f1a;
  overflow: hidden;
}

.monitor-header {
  background: linear-gradient(135deg, #0d1526 0%, #1a2332 100%);
  padding: 16px 24px;
  box-shadow: 0 2px 12px rgba(0, 0, 0, 0.3);
  z-index: 10;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid rgba(64, 158, 255, 0.2);
}

.monitor-header h2 {
  margin: 0;
  font-size: 22px;
  font-weight: 600;
  color: #ffffff;
  letter-spacing: 2px;
}

.header-stats {
  display: flex;
  gap: 24px;
  padding: 12px 20px;
  background: rgba(64, 158, 255, 0.1);
  border-radius: 8px;
  border: 1px solid rgba(64, 158, 255, 0.2);
}

.stat-item {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 80px;
}

.stat-label {
  font-size: 13px;
  color: rgba(255, 255, 255, 0.6);
  text-align: center;
}

.stat-value {
  font-size: 22px;
  font-weight: 700;
  color: #409eff;
  text-align: center;
  font-family: 'Courier New', monospace;
}

.monitor-content {
  flex: 1;
  display: flex;
  overflow: hidden;
  min-height: 0;
}

/* 左侧控制工具栏 */
.control-sidebar {
  width: 300px;
  background: rgba(13, 21, 38, 0.95);
  border-right: 1px solid rgba(64, 158, 255, 0.2);
  display: flex;
  flex-direction: column;
  overflow-y: auto;
  min-height: 0;
}

.control-sidebar::-webkit-scrollbar {
  width: 4px;
}

.control-sidebar::-webkit-scrollbar-track {
  background: rgba(255, 255, 255, 0.05);
}

.control-sidebar::-webkit-scrollbar-thumb {
  background: rgba(64, 158, 255, 0.3);
  border-radius: 2px;
}

.control-section {
  border-bottom: 1px solid rgba(64, 158, 255, 0.1);
}

.section-header {
  padding: 14px 16px;
  display: flex;
  justify-content: space-between;
  align-items: center;
  cursor: pointer;
  transition: all 0.3s;
  background: rgba(64, 158, 255, 0.05);
}

.section-header:hover {
  background: rgba(64, 158, 255, 0.1);
}

.section-header h3 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  color: rgba(255, 255, 255, 0.9);
  letter-spacing: 1px;
}

.section-content {
  padding: 12px 16px;
}

/* 车辆列表 */
.vehicle-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 280px;
  overflow-y: auto;
}

.vehicle-list::-webkit-scrollbar {
  width: 3px;
}

.vehicle-list::-webkit-scrollbar-track {
  background: rgba(255, 255, 255, 0.03);
}

.vehicle-list::-webkit-scrollbar-thumb {
  background: rgba(64, 158, 255, 0.2);
  border-radius: 2px;
}

.vehicle-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  border: 1px solid rgba(64, 158, 255, 0.1);
  border-radius: 6px;
  cursor: pointer;
  transition: all 0.3s;
  background: rgba(255, 255, 255, 0.02);
}

.vehicle-item:hover {
  border-color: rgba(64, 158, 255, 0.4);
  background: rgba(64, 158, 255, 0.08);
}

.vehicle-item.selected {
  border-color: #409eff;
  box-shadow: 0 0 0 2px rgba(64, 158, 255, 0.2);
  background: rgba(64, 158, 255, 0.12);
}

.vehicle-icon {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
}

.vehicle-info {
  flex: 1;
  min-width: 0;
}

.vehicle-name {
  font-weight: 600;
  color: rgba(255, 255, 255, 0.9);
  margin-bottom: 4px;
  font-size: 14px;
}

.vehicle-status {
  font-size: 12px;
  color: rgba(255, 255, 255, 0.5);
}

/* 状态行（状态 + 终端信息） */
.vehicle-status-row {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex-shrink: 0;
}
.status-dot.online {
  background-color: #67c23a;
}
.status-dot.offline {
  background-color: #909399;
}

.terminal-mini {
  font-size: 10px;
  padding: 0 4px;
  height: 18px;
  line-height: 18px;
  border-radius: 3px;
}

.no-terminal {
  font-size: 11px;
  color: rgba(255, 255, 255, 0.3);
}

/* 装卸节点列表 */
.node-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  max-height: 280px;
  overflow-y: auto;
  margin-top: 8px;
}

.node-list::-webkit-scrollbar {
  width: 3px;
}

.node-list::-webkit-scrollbar-track {
  background: rgba(255, 255, 255, 0.03);
}

.node-list::-webkit-scrollbar-thumb {
  background: rgba(64, 158, 255, 0.2);
  border-radius: 2px;
}

.node-item {
  padding: 10px 12px;
  border: 1px solid rgba(64, 158, 255, 0.1);
  border-radius: 6px;
  transition: all 0.3s;
  background: rgba(255, 255, 255, 0.02);
}

.node-item:hover {
  border-color: rgba(64, 158, 255, 0.3);
  background: rgba(64, 158, 255, 0.05);
}

.node-item.shipping-node {
  border-left: 4px solid #409eff;
}

.node-item.unloading-node {
  border-left: 4px solid #f56c6c;
}

.node-item.other-node {
  border-left: 4px solid #909399;
}

.node-name {
  font-weight: 600;
  color: rgba(255, 255, 255, 0.9);
  margin-bottom: 4px;
  font-size: 14px;
}

.node-info {
  font-size: 12px;
  color: rgba(255, 255, 255, 0.5);
  margin-bottom: 8px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.node-stats {
  font-size: 12px;
  color: rgba(255, 255, 255, 0.4);
}

/* 右侧内容区域 */
.content-section {
  flex: 1;
  min-width: 0;
  min-height: 0;
  position: relative;
  background: #0a0f1a;
}

/* 右侧货运运输地图 */
.map-section {
  width: 100%;
  height: 100%;
  position: relative;
}

.map-type-switch {
  position: absolute;
  top: 10px;
  left: 10px;
  z-index: 1000;
}

.map-container {
  width: 100%;
  height: 100%;
}

.map-loading {
  position: absolute;
  top: 50%;
  left: 50%;
  transform: translate(-50%, -50%);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  font-size: 14px;
  color: rgba(255, 255, 255, 0.6);
}
</style>
