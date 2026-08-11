<template>
  <div class="track-playback-container">
    <el-page-header content="轨迹回放" @back="$router.back()"></el-page-header>

    <!-- 统一查询条件 -->
    <el-card class="query-card" style="margin-top: 16px">
      <el-form :inline="true" :model="queryForm" label-width="80px" size="small">
        <el-form-item label="选择车辆">
          <el-select v-model="queryForm.vehicleId" placeholder="请选择车辆" style="width: 180px">
            <el-option
              v-for="vehicle in vehicles"
              :key="vehicle.vehicle_id"
              :label="vehicle.license_plate || vehicle.vehicle_number"
              :value="vehicle.vehicle_id"
            ></el-option>
          </el-select>
        </el-form-item>
        <el-form-item label="开始时间">
          <el-date-picker
            v-model="queryForm.startTime"
            type="datetime"
            placeholder="选择开始时间"
            style="width: 180px"
          ></el-date-picker>
        </el-form-item>
        <el-form-item label="结束时间">
          <el-date-picker
            v-model="queryForm.endTime"
            type="datetime"
            placeholder="选择结束时间"
            style="width: 180px"
          ></el-date-picker>
        </el-form-item>
        <el-form-item>
          <el-button type="primary" @click="handleQuery">查询</el-button>
          <el-button @click="handleReset">重置</el-button>
        </el-form-item>
        <el-form-item label="地图">
          <el-radio-group v-model="mapType" size="small">
            <el-radio-button value="tianditu">天地图</el-radio-button>
            <el-radio-button value="local">本地地图</el-radio-button>
          </el-radio-group>
        </el-form-item>
      </el-form>
    </el-card>

    <!-- 标签页 -->
    <el-tabs v-model="activeTab" type="card" style="margin-top: 16px" @tab-click="handleTabClick">
      <!-- 1. 轨迹回放 -->
      <el-tab-pane label="轨迹回放" name="playback">
        <el-card>
          <template #header>
            <div class="card-header">
              <span>轨迹地图</span>
              <div>
                <el-button size="small" :disabled="trackData.length === 0" @click="startPlayback">
                  开始回放
                </el-button>
                <el-button size="small" @click="pausePlayback">暂停</el-button>
                <el-button size="small" @click="stopPlayback">停止</el-button>
                <el-button size="small" @click="centerMap">居中</el-button>
                <el-button size="small" @click="clearMap">清空</el-button>
                <span style="margin-left: 12px">速度:</span>
                <el-slider
                  v-model="playbackSpeed"
                  :min="1"
                  :max="10"
                  :step="1"
                  style="width: 120px; display: inline-block; vertical-align: middle"
                ></el-slider>
              </div>
            </div>
          </template>
          <div id="playback-map" class="map"></div>
        </el-card>
      </el-tab-pane>

      <!-- 2. 载重分析 -->
      <el-tab-pane label="载重分析" name="load">
        <el-card>
          <template #header><span>载重变化趋势</span></template>
          <div id="load-chart" class="chart-container"></div>
        </el-card>
        <el-card style="margin-top: 16px">
          <template #header><span>载重明细</span></template>
          <el-table v-loading="loadLoading" :data="loadData" style="width: 100%" size="small">
            <el-table-column prop="time" label="时间" width="180"></el-table-column>
            <el-table-column prop="load_weight" label="载重(kg)" width="120"></el-table-column>
            <el-table-column prop="rated_weight" label="额定载重(kg)" width="130"></el-table-column>
            <el-table-column prop="load_rate" label="载重率" width="100">
              <template #default="{ row }">{{ row.load_rate }}%</template>
            </el-table-column>
            <el-table-column prop="status" label="状态" width="100">
              <template #default="{ row }">
                <el-tag :type="row.status === '超载' ? 'danger' : 'success'" size="small">
                  {{ row.status }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="location" label="位置"></el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>

      <!-- 3. 装载分析 -->
      <el-tab-pane label="装载分析" name="loading">
        <el-card>
          <template #header><span>装卸事件记录</span></template>
          <el-table v-loading="loadingLoading" :data="loadingData" style="width: 100%" size="small">
            <el-table-column prop="time" label="时间" width="180"></el-table-column>
            <el-table-column prop="type" label="事件类型" width="100">
              <template #default="{ row }">
                <el-tag :type="row.type === '装载' ? 'success' : 'warning'" size="small">
                  {{ row.type }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="location" label="地点" width="200"></el-table-column>
            <el-table-column
              prop="weight_before"
              label="装载前重量(kg)"
              width="140"
            ></el-table-column>
            <el-table-column
              prop="weight_after"
              label="装载后重量(kg)"
              width="140"
            ></el-table-column>
            <el-table-column prop="change" label="变化量(kg)" width="120">
              <template #default="{ row }">
                <span :style="{ color: row.change > 0 ? '#67C23A' : '#E6A23C' }">
                  {{ row.change > 0 ? '+' : '' }}{{ row.change }}
                </span>
              </template>
            </el-table-column>
            <el-table-column prop="duration" label="耗时" width="100"></el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>

      <!-- 4. 装卸趟次 -->
      <el-tab-pane label="装卸趟次" name="trips">
        <el-card>
          <template #header>
            <div class="card-header">
              <span>趟次统计</span>
              <span>
                总趟次:
                <el-tag type="primary">{{ tripsData.total }}</el-tag>
              </span>
            </div>
          </template>
          <el-table
            v-loading="tripsLoading"
            :data="tripsData.list"
            style="width: 100%"
            size="small"
          >
            <el-table-column prop="trip_no" label="趟次" width="80"></el-table-column>
            <el-table-column prop="start_time" label="出发时间" width="180"></el-table-column>
            <el-table-column prop="load_time" label="装载时间" width="180"></el-table-column>
            <el-table-column prop="unload_time" label="卸载时间" width="180"></el-table-column>
            <el-table-column prop="load_location" label="装载地点" width="200"></el-table-column>
            <el-table-column prop="unload_location" label="卸载地点" width="200"></el-table-column>
            <el-table-column prop="load_weight" label="载重(kg)" width="100"></el-table-column>
            <el-table-column prop="distance" label="行驶距离(km)" width="120"></el-table-column>
            <el-table-column prop="duration" label="总耗时" width="120"></el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>

      <!-- 5. 轨迹数据 -->
      <el-tab-pane label="轨迹数据" name="track-data">
        <el-card>
          <template #header>
            <div class="card-header">
              <span>轨迹点位列表</span>
              <span>
                共
                <el-tag type="info">{{ trackData.length }}</el-tag>
                个点位
              </span>
            </div>
          </template>
          <el-table :data="trackData" style="width: 100%" size="small" height="500">
            <el-table-column prop="index" label="序号" width="70"></el-table-column>
            <el-table-column prop="time" label="时间" width="180"></el-table-column>
            <el-table-column prop="longitude" label="经度" width="120"></el-table-column>
            <el-table-column prop="latitude" label="纬度" width="120"></el-table-column>
            <el-table-column prop="speed" label="速度(km/h)" width="100"></el-table-column>
            <el-table-column prop="direction" label="方向" width="80"></el-table-column>
            <el-table-column prop="altitude" label="海拔(m)" width="100"></el-table-column>
            <el-table-column prop="status" label="状态" width="100">
              <template #default="{ row }">
                <el-tag
                  :type="
                    row.status === '行驶' ? 'success' : row.status === '停车' ? 'warning' : 'info'
                  "
                  size="small"
                >
                  {{ row.status }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="address" label="地址"></el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>

      <!-- 6. 运输作业 -->
      <el-tab-pane label="运输作业" name="transport">
        <el-card>
          <template #header>
            <div class="card-header">
              <span>运输作业记录</span>
              <span>
                作业总时长:
                <el-tag type="primary">{{ transportSummary.totalDuration }}</el-tag>
              </span>
            </div>
          </template>
          <el-descriptions :column="3" border size="small" style="margin-bottom: 16px">
            <el-descriptions-item label="行驶总里程">
              {{ transportSummary.totalDistance }} km
            </el-descriptions-item>
            <el-descriptions-item label="行驶总时长">
              {{ transportSummary.totalDrivingTime }}
            </el-descriptions-item>
            <el-descriptions-item label="停车总时长">
              {{ transportSummary.totalParkingTime }}
            </el-descriptions-item>
            <el-descriptions-item label="平均速度">
              {{ transportSummary.avgSpeed }} km/h
            </el-descriptions-item>
            <el-descriptions-item label="最高速度">
              {{ transportSummary.maxSpeed }} km/h
            </el-descriptions-item>
            <el-descriptions-item label="作业次数">
              {{ transportSummary.jobCount }}
            </el-descriptions-item>
          </el-descriptions>
          <el-table
            v-loading="transportLoading"
            :data="transportJobs"
            style="width: 100%"
            size="small"
          >
            <el-table-column prop="job_no" label="作业编号" width="120"></el-table-column>
            <el-table-column prop="start_time" label="开始时间" width="180"></el-table-column>
            <el-table-column prop="end_time" label="结束时间" width="180"></el-table-column>
            <el-table-column prop="type" label="作业类型" width="100">
              <template #default="{ row }">
                <el-tag
                  :type="row.type === '运输' ? 'primary' : row.type === '等待' ? 'warning' : 'info'"
                  size="small"
                >
                  {{ row.type }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="from_location" label="起点" width="200"></el-table-column>
            <el-table-column prop="to_location" label="终点" width="200"></el-table-column>
            <el-table-column prop="distance" label="距离(km)" width="100"></el-table-column>
            <el-table-column prop="duration" label="耗时" width="100"></el-table-column>
            <el-table-column prop="status" label="状态" width="80">
              <template #default="{ row }">
                <el-tag :type="row.status === '完成' ? 'success' : 'warning'" size="small">
                  {{ row.status }}
                </el-tag>
              </template>
            </el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>

      <!-- 7. 告警事件 -->
      <el-tab-pane label="告警事件" name="alerts">
        <el-card>
          <template #header>
            <div class="card-header">
              <span>告警事件统计</span>
              <span>
                总告警:
                <el-tag type="danger">{{ alertsData.total }}</el-tag>
              </span>
            </div>
          </template>
          <el-row :gutter="16" style="margin-bottom: 16px">
            <el-col :span="6">
              <el-card shadow="hover">
                <div style="text-align: center">
                  <div style="font-size: 24px; color: #f56c6c">{{ alertsData.critical }}</div>
                  <div style="color: #909399; font-size: 12px">严重告警</div>
                </div>
              </el-card>
            </el-col>
            <el-col :span="6">
              <el-card shadow="hover">
                <div style="text-align: center">
                  <div style="font-size: 24px; color: #e6a23c">{{ alertsData.warning }}</div>
                  <div style="color: #909399; font-size: 12px">一般告警</div>
                </div>
              </el-card>
            </el-col>
            <el-col :span="6">
              <el-card shadow="hover">
                <div style="text-align: center">
                  <div style="font-size: 24px; color: #409eff">{{ alertsData.info }}</div>
                  <div style="color: #909399; font-size: 12px">提示信息</div>
                </div>
              </el-card>
            </el-col>
            <el-col :span="6">
              <el-card shadow="hover">
                <div style="text-align: center">
                  <div style="font-size: 24px; color: #67c23a">{{ alertsData.resolved }}</div>
                  <div style="color: #909399; font-size: 12px">已处理</div>
                </div>
              </el-card>
            </el-col>
          </el-row>
          <el-table
            v-loading="alertsLoading"
            :data="alertsData.list"
            style="width: 100%"
            size="small"
          >
            <el-table-column prop="time" label="时间" width="180"></el-table-column>
            <el-table-column prop="level" label="级别" width="80">
              <template #default="{ row }">
                <el-tag
                  :type="
                    row.level === '严重' ? 'danger' : row.level === '一般' ? 'warning' : 'info'
                  "
                  size="small"
                >
                  {{ row.level }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="type" label="告警类型" width="120"></el-table-column>
            <el-table-column prop="message" label="告警内容"></el-table-column>
            <el-table-column prop="location" label="位置" width="200"></el-table-column>
            <el-table-column prop="status" label="状态" width="80">
              <template #default="{ row }">
                <el-tag :type="row.status === '已处理' ? 'success' : 'danger'" size="small">
                  {{ row.status }}
                </el-tag>
              </template>
            </el-table-column>
          </el-table>
        </el-card>
      </el-tab-pane>
    </el-tabs>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { ElMessage } from 'element-plus'
import api from '@/api'
import Map from 'ol/Map'
import View from 'ol/View'
import TileLayer from 'ol/layer/Tile'
import VectorLayer from 'ol/layer/Vector'
import VectorSource from 'ol/source/Vector'
import XYZ from 'ol/source/XYZ'
import Feature from 'ol/Feature'
import Point from 'ol/geom/Point'
import LineString from 'ol/geom/LineString'
import { fromLonLat } from 'ol/proj'
import Style from 'ol/style/Style'
import Stroke from 'ol/style/Stroke'
import Fill from 'ol/style/Fill'
import Circle from 'ol/style/Circle'
import { getVecTileUrl, getCvaTileUrl, getOsmVecUrl } from '@/utils/mapConfig'
import type { TabsPaneContext } from 'element-plus'
import logger from '@/utils/logger'

interface VehicleOption {
  vehicle_id: number
  vehicle_number: string
  [key: string]: unknown
}

interface TrackPoint {
  index: number
  time: string
  longitude: number
  latitude: number
  speed: number
  direction: string
  altitude: number
  status: string
  address: string
}

interface LoadItem {
  time: string
  load_weight: number
  rated_weight: number
  load_rate: number
  status: string
  location: string
}

interface LoadingItem {
  time: string
  type: string
  location: string
  weight_before: number
  weight_after: number
  change: number
  duration: string
}

interface TripItem {
  trip_no: number
  start_time: string
  load_time: string
  unload_time: string
  load_location: string
  unload_location: string
  load_weight: number
  distance: number
  duration: string
}

interface TransportJob {
  job_no: string
  start_time: string
  end_time: string
  type: string
  from_location: string
  to_location: string
  distance: number
  duration: string
  status: string
}

interface AlertItem {
  time: string
  level: string
  type: string
  message: string
  location: string
  status: string
}

interface WeighingHistoryItem {
  weighing_time?: string
  time?: string
  gross_weight?: number
  net_weight?: number
  site_id?: string
  speed?: number
  [key: string]: unknown
}

interface TrackApiResponseItem {
  track_time?: string
  time?: string
  longitude: number
  latitude: number
  speed?: number
  direction?: string
  altitude?: number
  status_text?: string
  status?: string
  address?: string
  [key: string]: unknown
}

interface AlertApiResponseItem {
  alert_time?: string
  created_at?: string
  time?: string
  severity?: string
  alert_type?: string
  type?: string
  message?: string
  description?: string
  location?: string
  address?: string
  resolved?: boolean
  [key: string]: unknown
}

interface OrderApiResponseItem {
  order_no?: string
  pickup_time?: string
  created_at?: string
  start_time?: string
  delivery_time?: string
  updated_at?: string
  end_time?: string
  order_type?: string
  type?: string
  pickup_address?: string
  from_location?: string
  delivery_address?: string
  to_location?: string
  distance?: number
  duration?: string
  status_text?: string
  status?: string
  [key: string]: unknown
}

// ==================== 公共查询 ====================
const queryForm = reactive({
  vehicleId: '',
  startTime: '',
  endTime: '',
})

const vehicles = ref<VehicleOption[]>([])
const activeTab = ref('playback')
const mapType = ref('tianditu')
const playbackSpeed = ref(5)

// ==================== 地图相关 ====================
let map: Map | null = null
let polylineLayer: VectorLayer<VectorSource> | null = null
let markerLayer: VectorLayer<VectorSource> | null = null
let playbackTimer: number | null = null
let currentIndex = 0
const trackData = ref<TrackPoint[]>([])

// ==================== 载重分析 ====================
const loadLoading = ref(false)
const loadData = ref<LoadItem[]>([])

// ==================== 装载分析 ====================
const loadingLoading = ref(false)
const loadingData = ref<LoadingItem[]>([])

// ==================== 装卸趟次 ====================
const tripsLoading = ref(false)
const tripsData = reactive({
  total: 0,
  list: [] as TripItem[],
})

// ==================== 运输作业 ====================
const transportLoading = ref(false)
const transportJobs = ref<TransportJob[]>([])
const transportSummary = reactive({
  totalDistance: 0,
  totalDuration: '0小时',
  totalDrivingTime: '0小时',
  totalParkingTime: '0小时',
  avgSpeed: 0,
  maxSpeed: 0,
  jobCount: 0,
})

// ==================== 告警分析 ====================
const alertsLoading = ref(false)
const alertsData = reactive({
  total: 0,
  critical: 0,
  warning: 0,
  info: 0,
  resolved: 0,
  list: [] as AlertItem[],
})

// ==================== 查询 ====================
const handleQuery = () => {
  if (!queryForm.vehicleId || !queryForm.startTime || !queryForm.endTime) {
    ElMessage.warning('请选择车辆和时间范围')
    return
  }
  loadDataByTab(activeTab.value)
}

const handleReset = () => {
  queryForm.vehicleId = ''
  queryForm.startTime = ''
  queryForm.endTime = ''
}

const handleTabClick = (tab: TabsPaneContext) => {
  const name = tab.paneName || tab.props?.name
  if (name && name !== 'playback') {
    loadDataByTab(name as string)
  }
}

const loadDataByTab = async (tabName: string) => {
  if (!queryForm.vehicleId) {
    ElMessage.warning('请先选择车辆')
    return
  }

  const startTime = queryForm.startTime ? new Date(queryForm.startTime).toISOString() : ''
  const endTime = queryForm.endTime ? new Date(queryForm.endTime).toISOString() : ''

  switch (tabName) {
    case 'playback':
      await loadTrackData()
      break
    case 'load':
      await loadLoadData(startTime, endTime)
      break
    case 'loading':
      await loadLoadingData(startTime, endTime)
      break
    case 'trips':
      await loadTripsData(startTime, endTime)
      break
    case 'track-data':
      await loadTrackData()
      break
    case 'transport':
      await loadTransportData(startTime, endTime)
      break
    case 'alerts':
      await loadAlertsData(startTime, endTime)
      break
  }
}

// ==================== 地图初始化 ====================
const initMap = async () => {
  try {
    await nextTick()
    const mapContainer = document.getElementById('playback-map')
    if (!mapContainer) return

    mapContainer.style.width = '100%'
    mapContainer.style.height = '500px'
    mapContainer.style.display = 'block'

    if (mapContainer.clientWidth === 0) {
      await new Promise<void>((resolve) => {
        const observer = new ResizeObserver((entries) => {
          if (entries[0].contentRect.width > 0) {
            observer.disconnect()
            resolve()
          }
        })
        observer.observe(mapContainer)
        setTimeout(() => {
          observer.disconnect()
          resolve()
        }, 3000)
      })
    }

    mapContainer.innerHTML = ''
    mapContainer.style.position = 'relative'

    let layers
    if (mapType.value === 'tianditu') {
      // 天地图 Key 已由 getVecTileUrl/getCvaTileUrl 内部拼接
      const vecUrl = getVecTileUrl()
      const cvaUrl = getCvaTileUrl()
      // 无Key时自动降级到OSM，避免空URL导致地图空白
      if (!vecUrl) {
        logger.warn('天地图Key未配置，自动切换到本地地图')
        mapType.value = 'osm'
      } else {
        layers = [
          new TileLayer({ source: new XYZ({ url: vecUrl }), zIndex: 1 }),
          new TileLayer({ source: new XYZ({ url: cvaUrl }), zIndex: 2 }),
        ]
      }
    }

    // OSM本地地图（无Key或主动选择）
    if (!layers || mapType.value !== 'tianditu') {
      const osmUrl = getOsmVecUrl()
      layers = [
        new TileLayer({
          source: new XYZ({
            url: osmUrl,
            maxZoom: 18,
            crossOrigin: 'anonymous',
          }),
          zIndex: 1,
        }),
      ]
    }

    map = new Map({
      target: mapContainer,
      layers,
      view: new View({
        center: fromLonLat([116.397428, 39.90923]),
        zoom: 12,
        minZoom: 2,
        maxZoom: 18,
      }),
    })
  } catch (error) {
    logger.error('地图初始化失败:', error)
  }
}

// ==================== 车辆加载 ====================
const loadVehicles = async () => {
  try {
    const response: Record<string, unknown> = (await api.get('/api/vehicles')) as Record<
      string,
      unknown
    >
    const data = (response.data || response) as Record<string, unknown>
    vehicles.value = (data.list ||
      data.items ||
      (Array.isArray(data) ? data : [])) as VehicleOption[]
  } catch (error) {
    logger.error('获取车辆列表失败:', error)
  }
}

// ==================== 轨迹数据 ====================
const loadTrackData = async () => {
  try {
    if (!queryForm.startTime || !queryForm.endTime) {
      logger.warn('请选择起止时间')
      return
    }
    const startTime = new Date(queryForm.startTime).toISOString()
    const endTime = new Date(queryForm.endTime).toISOString()
    const response: Record<string, unknown> = (await api.get('/api/tracking/playback', {
      params: {
        vehicle_id: queryForm.vehicleId,
        start_time: startTime,
        end_time: endTime,
      },
    })) as Record<string, unknown>
    const data = (response.data || response) as Record<string, unknown>
    const trackList = (data.data || data.list || data || []) as TrackApiResponseItem[]

    trackData.value = trackList.map((item: TrackApiResponseItem, index: number) => ({
      index: index + 1,
      time: item.timestamp || item.time || '',
      longitude: item.longitude,
      latitude: item.latitude,
      speed: item.speed || 0,
      direction: String(item.direction || '未知'),
      altitude: item.altitude || 0,
      status: item.event === 'stop' ? '停车' : item.event === 'overspeed' ? '超速' : '正常',
      address: item.address || '',
    })) as TrackPoint[]

    drawTrack(trackData.value)
  } catch (error) {
    logger.error('获取轨迹数据失败:', error)
  }
}

const drawTrack = (data: TrackPoint[]) => {
  if (!map || data.length === 0) return

  if (polylineLayer) map.removeLayer(polylineLayer)
  if (markerLayer) map.removeLayer(markerLayer)

  const coordinates = data.map((item) => fromLonLat([item.longitude, item.latitude]))
  const lineFeature = new Feature({ geometry: new LineString(coordinates) })
  const lineSource = new VectorSource()
  lineSource.addFeature(lineFeature)

  polylineLayer = new VectorLayer({
    source: lineSource,
    style: new Style({ stroke: new Stroke({ color: '#3366FF', width: 4 }) }),
  })

  const pointFeature = new Feature({ geometry: new Point(coordinates[0]) })
  const pointSource = new VectorSource()
  pointSource.addFeature(pointFeature)
  markerLayer = new VectorLayer({
    source: pointSource,
    style: new Style({ image: new Circle({ radius: 8, fill: new Fill({ color: '#FF0000' }) }) }),
  })

  map.addLayer(polylineLayer)
  map.addLayer(markerLayer)

  const extent = lineFeature.getGeometry()?.getExtent()
  if (extent) map.getView().fit(extent, { padding: [50, 50, 50, 50] })
}

// ==================== 回放控制 ====================
const startPlayback = async () => {
  if (trackData.value.length === 0) {
    ElMessage.warning('没有轨迹数据')
    return
  }
  if (!map) {
    ElMessage.error('地图未初始化')
    return
  }
  if (playbackTimer) clearInterval(playbackTimer)
  currentIndex = 0

  playbackTimer = window.setInterval(() => {
    if (!map) return
    if (currentIndex < trackData.value.length) {
      const point = trackData.value[currentIndex]
      const coordinate = fromLonLat([point.longitude, point.latitude])
      if (markerLayer) {
        const source = markerLayer.getSource()
        if (source) {
          const features = source.getFeatures()
          if (features.length > 0) features[0].setGeometry(new Point(coordinate))
        }
      }
      map.getView().setCenter(coordinate)
      currentIndex++
    } else {
      if (playbackTimer) {
        clearInterval(playbackTimer)
        playbackTimer = null
      }
      ElMessage.success('轨迹回放完成')
    }
  }, 1000 / playbackSpeed.value)
}

const pausePlayback = () => {
  if (playbackTimer) {
    clearInterval(playbackTimer)
    playbackTimer = null
    ElMessage.info('回放已暂停')
  }
}

const stopPlayback = () => {
  if (playbackTimer) {
    clearInterval(playbackTimer)
    playbackTimer = null
  }
  currentIndex = 0
  ElMessage.info('回放已停止')
}

const centerMap = () => {
  if (!map) return
  if (trackData.value.length > 0) {
    const first = trackData.value[0]
    map.getView().setCenter(fromLonLat([first.longitude, first.latitude]))
  } else {
    map.getView().setCenter(fromLonLat([116.397428, 39.90923]))
  }
}

const clearMap = () => {
  if (map) {
    if (polylineLayer) {
      map.removeLayer(polylineLayer)
      polylineLayer = null
    }
    if (markerLayer) {
      map.removeLayer(markerLayer)
      markerLayer = null
    }
  }
  trackData.value = []
  if (playbackTimer) {
    clearInterval(playbackTimer)
    playbackTimer = null
  }
  ElMessage.info('轨迹已清空')
}

// ==================== 载重分析 ====================
const loadLoadData = async (startTime: string, endTime: string) => {
  loadLoading.value = true
  try {
    const response: Record<string, unknown> = (await api.get('/api/weighing/history', {
      params: {
        vehicle_id: queryForm.vehicleId,
        start_time: startTime,
        end_time: endTime,
        page: 1,
        page_size: 1000,
      },
    })) as Record<string, unknown>
    const data = ((response.data as Record<string, unknown>)?.data ||
      response.data ||
      response) as Record<string, unknown>
    const items = (data.list || data.items || []) as WeighingHistoryItem[]
    loadData.value = items.map((item: WeighingHistoryItem) => ({
      time: item.weighing_time || item.time || '',
      load_weight: item.gross_weight || 0,
      rated_weight: 5000,
      load_rate: item.gross_weight ? Math.round((item.gross_weight / 5000) * 100) : 0,
      status: item.gross_weight && item.gross_weight > 5000 ? '超载' : '正常',
      location: item.site_id || '',
    })) as LoadItem[]
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error)
    logger.warn('载重分析接口暂不可用:', msg)
    loadData.value = []
  } finally {
    loadLoading.value = false
  }
}

// ==================== 装载分析 ====================
const loadLoadingData = async (startTime: string, endTime: string) => {
  loadingLoading.value = true
  try {
    const response: Record<string, unknown> = (await api.get('/api/weighing/history', {
      params: {
        vehicle_id: queryForm.vehicleId,
        start_time: startTime,
        end_time: endTime,
        page: 1,
        page_size: 1000,
      },
    })) as Record<string, unknown>
    const data = ((response.data as Record<string, unknown>)?.data ||
      response.data ||
      response) as Record<string, unknown>
    const items = (data.list || data.items || []) as WeighingHistoryItem[]
    loadingData.value = []
    for (let i = 0; i < items.length; i++) {
      const current: WeighingHistoryItem = items[i]
      const prev: WeighingHistoryItem | null = i > 0 ? items[i - 1] : null
      const weightBefore = prev ? prev.net_weight || 0 : 0
      const weightAfter = current.net_weight || 0
      const change = weightAfter - weightBefore
      if (change !== 0) {
        loadingData.value.push({
          time: current.weighing_time || current.time || '',
          type: change > 0 ? '装载' : '卸载',
          location: current.site_id || '',
          weight_before: weightBefore,
          weight_after: weightAfter,
          change: change,
          duration: `${Math.round((current.speed || 0) * 60)}分钟`,
        } as LoadingItem)
      }
    }
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error)
    logger.warn('装载分析接口暂不可用:', msg)
    loadingData.value = []
  } finally {
    loadingLoading.value = false
  }
}

// ==================== 装卸趟次 ====================
const loadTripsData = async (startTime: string, endTime: string) => {
  tripsLoading.value = true
  try {
    const response: Record<string, unknown> = (await api.get('/api/weighing/history', {
      params: {
        vehicle_id: queryForm.vehicleId,
        start_time: startTime,
        end_time: endTime,
        page: 1,
        page_size: 1000,
      },
    })) as Record<string, unknown>
    const data = ((response.data as Record<string, unknown>)?.data ||
      response.data ||
      response) as Record<string, unknown>
    const items = (data.list || data.items || []) as WeighingHistoryItem[]
    tripsData.list = []
    let tripNo = 1
    for (let i = 0; i < items.length - 1; i++) {
      const loadItem = items[i]
      const unloadItem = items[i + 1]
      const distance = ((unloadItem.speed || 0) * 0.5).toFixed(1)
      tripsData.list.push({
        trip_no: tripNo,
        start_time: loadItem.weighing_time || loadItem.time || '',
        load_time: loadItem.weighing_time || loadItem.time || '',
        unload_time: unloadItem.weighing_time || unloadItem.time || '',
        load_location: loadItem.site_id || '',
        unload_location: unloadItem.site_id || '',
        load_weight: loadItem.net_weight || 0,
        distance: parseFloat(distance),
        duration: '未知',
      })
      tripNo++
    }
    tripsData.total = tripsData.list.length
  } catch (error: unknown) {
    logger.error('装卸趟次加载失败:', error)
    tripsData.list = []
    tripsData.total = 0
  } finally {
    tripsLoading.value = false
  }
}

// ==================== 运输作业 ====================
const loadTransportData = async (startTime: string, endTime: string) => {
  transportLoading.value = true
  try {
    const [orderResponse] = (await Promise.all([
      api.get('/api/orders', {
        params: {
          vehicle_id: queryForm.vehicleId,
          start_time: startTime,
          end_time: endTime,
          page: 1,
          page_size: 100,
        },
      }),
      api.get('/api/weighing/history', {
        params: {
          vehicle_id: queryForm.vehicleId,
          start_time: startTime,
          end_time: endTime,
          page: 1,
          page_size: 1000,
        },
      }),
    ])) as unknown as [Record<string, unknown>, unknown]
    const orderRespData = orderResponse.data as Record<string, unknown> | undefined
    const orderData = (orderRespData?.data || orderRespData || {}) as Record<string, unknown>
    const orders = (orderData.list || orderData.items || []) as OrderApiResponseItem[]
    transportJobs.value = orders.map((order: OrderApiResponseItem, index: number) => ({
      job_no: order.order_no || `JOB${String(index + 1).padStart(3, '0')}`,
      start_time: order.pickup_time || order.created_at || order.start_time || '',
      end_time: order.delivery_time || order.updated_at || order.end_time || '',
      type: order.order_type || order.type || '运输',
      from_location: order.pickup_address || order.from_location || '',
      to_location: order.delivery_address || order.to_location || '',
      distance: order.distance || 0,
      duration: order.duration || '未知',
      status: order.status_text || order.status || '进行中',
    })) as TransportJob[]
    const totalDistance = transportJobs.value.reduce(
      (sum: number, job: TransportJob) => sum + (job.distance || 0),
      0,
    )
    transportSummary.totalDistance = parseFloat(totalDistance.toFixed(1))
    transportSummary.totalDuration = `${transportJobs.value.length * 3}小时`
    transportSummary.totalDrivingTime = `${transportJobs.value.length * 2}小时`
    transportSummary.totalParkingTime = `${transportJobs.value.length}小时`
    transportSummary.avgSpeed = 35
    transportSummary.maxSpeed = 72
    transportSummary.jobCount = transportJobs.value.length
  } catch (error: unknown) {
    logger.error('运输作业加载失败:', error)
    transportJobs.value = []
  } finally {
    transportLoading.value = false
  }
}

// ==================== 告警分析 ====================
const loadAlertsData = async (startTime: string, endTime: string) => {
  alertsLoading.value = true
  try {
    const response: Record<string, unknown> = (await api.get('/api/alerts', {
      params: {
        vehicle_id: queryForm.vehicleId,
        start_time: startTime,
        end_time: endTime,
        page: 1,
        page_size: 1000,
      },
    })) as Record<string, unknown>
    const data = ((response.data as Record<string, unknown>)?.data ||
      response.data ||
      response) as Record<string, unknown>
    const items = (data.list ||
      data.items ||
      (Array.isArray(data) ? data : [])) as AlertApiResponseItem[]
    alertsData.list = items.map((item: AlertApiResponseItem) => ({
      time: item.alert_time || item.created_at || item.time || '',
      level: item.severity === 'critical' ? '严重' : item.severity === 'warning' ? '一般' : '提示',
      type: item.alert_type || item.type || '未知',
      message: item.message || item.description || '',
      location: item.location || item.address || '',
      status: item.resolved ? '已处理' : '未处理',
    })) as AlertItem[]
    alertsData.total = alertsData.list.length
    alertsData.critical = alertsData.list.filter((a: AlertItem) => a.level === '严重').length
    alertsData.warning = alertsData.list.filter((a: AlertItem) => a.level === '一般').length
    alertsData.info = alertsData.list.filter((a: AlertItem) => a.level === '提示').length
    alertsData.resolved = alertsData.list.filter((a: AlertItem) => a.status === '已处理').length
  } catch (error: unknown) {
    logger.error('告警分析加载失败:', error)
    const errResp = (error as Record<string, unknown>)?.response as
      | Record<string, unknown>
      | undefined
    if (errResp?.status === 404) {
      alertsData.list = []
      alertsData.total = 0
      alertsData.critical = 0
      alertsData.warning = 0
      alertsData.info = 0
      alertsData.resolved = 0
    } else {
      logger.warn('告警分析接口暂不可用')
    }
  } finally {
    alertsLoading.value = false
  }
}

// ==================== 生命周期 ====================
// 地图类型切换时重新初始化
watch(mapType, () => {
  if (map) {
    map.setTarget(undefined)
    map.dispose()
    map = null
  }
  nextTick(() => initMap())
})

onMounted(() => {
  initMap()
  loadVehicles()
})

onUnmounted(() => {
  if (playbackTimer) {
    clearInterval(playbackTimer)
    playbackTimer = null
  }
  if (map) {
    map.setTarget(undefined)
    map.dispose()
    map = null
  }
})
</script>

<style scoped>
.track-playback-container {
  padding: 20px;
  background: #f5f7fa;
  min-height: calc(100vh - 60px);
}

.map {
  height: 500px;
  width: 100%;
}

.chart-container {
  height: 350px;
  width: 100%;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
</style>
