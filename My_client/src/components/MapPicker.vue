<template>
  <div class="map-picker">
    <div class="map-toolbar">
      <span class="map-hint">{{ hint }}</span>
      <el-button size="small" @click="resetMap">重置</el-button>
      <el-button v-if="mode === 'point'" size="small" type="primary" @click="confirmPick">
        确认选点
      </el-button>
      <el-button v-if="mode === 'circle'" size="small" type="primary" @click="confirmCircle">
        确认围栏
      </el-button>
      <el-button v-if="mode === 'line'" size="small" type="primary" @click="confirmLine">
        确认路线
      </el-button>
    </div>

    <div v-if="showSearch" class="search-bar">
      <el-input
        v-model="searchAddress"
        placeholder="输入地址搜索，按回车定位"
        size="small"
        clearable
        @keyup.enter="searchAddressAction"
      >
        <template #append>
          <el-button size="small" :loading="searchLoading" @click="searchAddressAction">
            搜索
          </el-button>
        </template>
      </el-input>
    </div>

    <div ref="mapRef" class="map-container"></div>

    <div v-if="pickedLat !== null && pickedLng !== null" class="coord-display">
      <span>
        纬度:
        <strong>{{ pickedLat?.toFixed(7) }}</strong>
      </span>
      <span>
        经度:
        <strong>{{ pickedLng?.toFixed(7) }}</strong>
      </span>
      <span v-if="pickedRadius !== null">
        半径:
        <strong>{{ Math.round(pickedRadius) }}m</strong>
      </span>
      <el-button v-if="pickedLat !== null" size="mini" type="text" @click="clearPick">
        清除选点
      </el-button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onBeforeUnmount, computed, nextTick } from 'vue'
import Map from 'ol/Map'
import View from 'ol/View'
import TileLayer from 'ol/layer/Tile'
import XYZ from 'ol/source/XYZ'
import VectorLayer from 'ol/layer/Vector'
import VectorSource from 'ol/source/Vector'
import { fromLonLat, transform } from 'ol/proj'
import { Point, LineString, Polygon } from 'ol/geom'
import Feature from 'ol/Feature'
import { Style, Circle as CircleStyle, Fill, Stroke, Text } from 'ol/style'
import { getOsmVecUrl } from '@/utils/mapConfig'
import type MapBrowserEvent from 'ol/MapBrowserEvent'

export interface PickerResult {
  latitude: number | null
  longitude: number | null
  radius?: number | null
  waypoints?: Array<{ lat: number; lng: number }>
}

const props = withDefaults(
  defineProps<{
    mode?: 'point' | 'circle' | 'line'
    initialLat?: number | null
    initialLng?: number | null
    initialRadius?: number | null
    initialWaypoints?: Array<{ lat: number; lng: number }> | null
    height?: string
    showSearch?: boolean
  }>(),
  {
    mode: 'point',
    initialLat: null,
    initialLng: null,
    initialRadius: null,
    initialWaypoints: () => [],
    height: '350px',
    showSearch: true,
  },
)

const emit = defineEmits<{
  (e: 'update', result: PickerResult): void
  (e: 'pick', lat: number, lng: number): void
}>()

const mapRef = ref<HTMLElement>()
let map: Map | null = null
const vectorSource = new VectorSource()
const vectorLayer = new VectorLayer({ source: vectorSource })

const pickedLat = ref<number | null>(props.initialLat)
const pickedLng = ref<number | null>(props.initialLng)
const pickedRadius = ref<number | null>(props.initialRadius)
const routePoints = ref<Array<[number, number]>>([])
const searchAddress = ref('')
const searchLoading = ref(false)

let isDraggingRadius = false

const hint = computed(() => {
  switch (props.mode) {
    case 'point':
      return '点击地图选择位置'
    case 'circle':
      return pickedLat.value === null ? '点击地图选择圆心' : '拖拽边缘调整半径，或点击地图移动圆心'
    case 'line':
      return '依次点击地图绘制路线，双击结束'
    default:
      return ''
  }
})

function initMap() {
  if (!mapRef.value) return

  const defaultCenter =
    props.initialLat && props.initialLng
      ? fromLonLat([props.initialLng, props.initialLat])
      : fromLonLat([116.4074, 39.9042])

  map = new Map({
    target: mapRef.value,
    layers: [
      new TileLayer({
        source: new XYZ({ url: getOsmVecUrl() }),
      }),
      vectorLayer,
    ],
    view: new View({
      center: defaultCenter,
      zoom: props.initialLat ? 14 : 5,
    }),
  })

  map.on('click', handleMapClick)
  // OL 类型定义未将 pointerdown/pointerup 纳入事件映射（运行时确实分发 MapBrowserEvent），借 'click' 签名过类型检查
  map.on('pointerdown' as 'click', handlePointerDown)
  map.on('pointermove', handlePointerMove)
  map.on('pointerup' as 'click', handlePointerUp)
}

function handlePointerDown(evt: MapBrowserEvent) {
  if (!map || pickedLat.value === null || pickedLng.value === null || props.mode !== 'circle')
    return

  const pixel = evt.pixel
  const features = map.getFeaturesAtPixel(pixel)
  if (features && features.length > 0) {
    for (const feature of features) {
      const geom = feature.getGeometry()
      if (geom instanceof Point) {
        const coords = geom.getCoordinates()
        const [centerLng, centerLat] = transform(
          [pickedLng.value, pickedLat.value],
          'EPSG:4326',
          'EPSG:3857',
        )
        const dist = Math.sqrt(
          Math.pow(coords[0] - centerLng, 2) + Math.pow(coords[1] - centerLat, 2),
        )
        if (dist > 0) {
          const expectedRadius = convertMetersToMapUnits(pickedRadius.value || 500, pickedLat.value)
          if (Math.abs(dist - expectedRadius) < 20) {
            isDraggingRadius = true
            map.getViewport().style.cursor = 'crosshair'
            return
          }
        }
      }
    }
  }
}

function handlePointerMove(evt: MapBrowserEvent) {
  if (!map) return

  if (isDraggingRadius && pickedLat.value !== null) {
    const coordinate = evt.coordinate
    const [centerLng, centerLat] = transform(
      [pickedLng.value!, pickedLat.value],
      'EPSG:4326',
      'EPSG:3857',
    )
    const dist = Math.sqrt(
      Math.pow(coordinate[0] - centerLng, 2) + Math.pow(coordinate[1] - centerLat, 2),
    )
    const newRadius = convertMapUnitsToMeters(dist, pickedLat.value)
    if (newRadius > 10) {
      pickedRadius.value = newRadius
      drawCircle(pickedLat.value, pickedLng.value!, newRadius)
      emitUpdate()
    }
    return
  }

  if (props.mode === 'circle' && pickedLat.value !== null) {
    const pixel = evt.pixel
    const features = map.getFeaturesAtPixel(pixel)
    if (features && features.length > 0) {
      for (const feature of features) {
        const geom = feature.getGeometry()
        if (geom instanceof Point) {
          const coords = geom.getCoordinates()
          const [centerLng, centerLat] = transform(
            [pickedLng.value!, pickedLat.value],
            'EPSG:4326',
            'EPSG:3857',
          )
          const dist = Math.sqrt(
            Math.pow(coords[0] - centerLng, 2) + Math.pow(coords[1] - centerLat, 2),
          )
          if (dist > 0) {
            const expectedRadius = convertMetersToMapUnits(
              pickedRadius.value || 500,
              pickedLat.value,
            )
            if (Math.abs(dist - expectedRadius) < 20) {
              map.getViewport().style.cursor = 'crosshair'
              return
            }
          }
        }
      }
    }
  }

  map.getViewport().style.cursor = ''
}

function handlePointerUp() {
  isDraggingRadius = false
  if (map) {
    map.getViewport().style.cursor = ''
  }
}

function convertMetersToMapUnits(meters: number, lat: number): number {
  const radius = 6378137
  const rad = (lat * Math.PI) / 180
  const circumference = 2 * Math.PI * radius * Math.cos(rad)
  return (meters / circumference) * 2 * Math.PI * radius
}

function convertMapUnitsToMeters(units: number, lat: number): number {
  const radius = 6378137
  const rad = (lat * Math.PI) / 180
  const circumference = 2 * Math.PI * radius * Math.cos(rad)
  return (units / (2 * Math.PI * radius)) * circumference
}

function handleMapClick(evt: MapBrowserEvent) {
  if (isDraggingRadius) return

  const coordinate = evt.coordinate
  const [lng, lat] = transform(coordinate, 'EPSG:3857', 'EPSG:4326')

  switch (props.mode) {
    case 'point':
      pickedLat.value = lat
      pickedLng.value = lng
      drawMarker(lat, lng)
      emit('pick', lat, lng)
      emitUpdate()
      break

    case 'circle':
      if (pickedLat.value === null) {
        pickedLat.value = lat
        pickedLng.value = lng
        pickedRadius.value = 500
        drawCircle(lat, lng, 500)
      } else {
        pickedLat.value = lat
        pickedLng.value = lng
        drawCircle(lat, lng, pickedRadius.value || 500)
      }
      emitUpdate()
      break

    case 'line':
      routePoints.value.push([lng, lat])
      drawRouteLine()
      emitUpdate()
      break
  }
}

function drawMarker(lat: number, lng: number) {
  vectorSource.clear()
  const feature = new Feature({
    geometry: new Point(fromLonLat([lng, lat])),
  })
  feature.setStyle(
    new Style({
      image: new CircleStyle({
        radius: 8,
        fill: new Fill({ color: '#ff4d4f' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    }),
  )
  vectorSource.addFeature(feature)
}

function drawCircle(centerLat: number, centerLng: number, radiusMeters: number) {
  vectorSource.clear()

  const centerFeature = new Feature({
    geometry: new Point(fromLonLat([centerLng, centerLat])),
  })
  centerFeature.setStyle(
    new Style({
      image: new CircleStyle({
        radius: 6,
        fill: new Fill({ color: '#1890ff' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    }),
  )
  vectorSource.addFeature(centerFeature)

  const circleGeom = createApproximateCircle(centerLng, centerLat, radiusMeters)
  const circleFeature = new Feature({ geometry: circleGeom })
  circleFeature.setStyle(
    new Style({
      fill: new Fill({ color: 'rgba(24,144,255,0.15)' }),
      stroke: new Stroke({ color: '#1890ff', width: 2, lineDash: [6, 4] }),
    }),
  )
  vectorSource.addFeature(circleFeature)

  const radiusPx = convertMetersToMapUnits(radiusMeters, centerLat)
  const [centerX, centerY] = fromLonLat([centerLng, centerLat])
  const rightPoint = new Feature({
    geometry: new Point([centerX + radiusPx, centerY]),
  })
  rightPoint.setStyle(
    new Style({
      image: new CircleStyle({
        radius: 8,
        fill: new Fill({ color: '#52c41a' }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    }),
  )
  vectorSource.addFeature(rightPoint)
}

function createApproximateCircle(lng: number, lat: number, radiusMeters: number): Polygon {
  const points: [number, number][] = []
  const steps = 64
  for (let i = 0; i <= steps; i++) {
    const angle = (i / steps) * 2 * Math.PI
    const dLat = (radiusMeters / 111000) * Math.cos((lat * Math.PI) / 180)
    const dLng = radiusMeters / (111000 * Math.cos((lat * Math.PI) / 180))
    points.push([lng + dLng * Math.cos(angle), lat + dLat * Math.sin(angle)])
  }
  return new Polygon([points]).transform('EPSG:4326', 'EPSG:3857')
}

function drawRouteLine() {
  if (routePoints.value.length === 0) return
  vectorSource.clear()

  if (routePoints.value.length >= 2) {
    const lineFeature = new Feature({
      geometry: new LineString(routePoints.value).transform('EPSG:4326', 'EPSG:3857'),
    })
    lineFeature.setStyle(
      new Style({
        stroke: new Stroke({ color: '#52c41a', width: 3 }),
      }),
    )
    vectorSource.addFeature(lineFeature)
  }

  routePoints.value.forEach(([lng, lat], idx) => {
    const ptFeature = new Feature({
      geometry: new Point(fromLonLat([lng, lat])),
    })
    ptFeature.setStyle(
      new Style({
        image: new CircleStyle({
          radius: 6,
          fill: new Fill({
            color: idx === 0 || idx === routePoints.value.length - 1 ? '#faad14' : '#52c41a',
          }),
          stroke: new Stroke({ color: '#fff', width: 2 }),
        }),
        text: new Text({
          text: String(idx + 1),
          font: 'bold 12px sans-serif',
          fill: new Fill({ color: '#fff' }),
          stroke: new Stroke({ color: '#333', width: 2 }),
          offsetY: -18,
        }),
      }),
    )
    vectorSource.addFeature(ptFeature)
  })
}

async function searchAddressAction() {
  if (!searchAddress.value.trim()) return

  searchLoading.value = true
  try {
    const tiandituKey = import.meta.env.VITE_TIANDITU_KEY || '34d8cf060f7e8ac09be79b9261d65274'
    const url = `https://api.tianditu.gov.cn/geocoder?ds={"keyWord":"${encodeURIComponent(searchAddress.value)}"}&tk=${tiandituKey}`

    const response = await fetch(url)
    const data = await response.json()

    if (data && data.location) {
      const lat = parseFloat(data.location.lat)
      const lng = parseFloat(data.location.lng)

      pickedLat.value = lat
      pickedLng.value = lng

      if (props.mode === 'circle') {
        pickedRadius.value = pickedRadius.value || 500
        drawCircle(lat, lng, pickedRadius.value)
      } else {
        drawMarker(lat, lng)
      }

      if (map) {
        map.getView().setCenter(fromLonLat([lng, lat]))
        map.getView().setZoom(14)
      }

      emit('pick', lat, lng)
      emitUpdate()
    }
  } catch (error) {
    console.error('地址搜索失败:', error)
  } finally {
    searchLoading.value = false
  }
}

function clearPick() {
  pickedLat.value = null
  pickedLng.value = null
  pickedRadius.value = null
  routePoints.value = []
  vectorSource.clear()
  emitUpdate()
}

function confirmPick() {
  if (pickedLat.value !== null && pickedLng.value !== null) {
    emit('pick', pickedLat.value, pickedLng.value)
  }
}

function confirmCircle() {
  emitUpdate()
}

function confirmLine() {
  emitUpdate()
}

function emitUpdate() {
  const result: PickerResult = {
    latitude: pickedLat.value,
    longitude: pickedLng.value,
  }
  if (props.mode === 'circle') {
    result.radius = pickedRadius.value
  }
  if (props.mode === 'line') {
    result.waypoints = routePoints.value.map(([lng, lat]) => ({ lat, lng }))
  }
  emit('update', result)
}

function resetMap() {
  pickedLat.value = props.initialLat ?? null
  pickedLng.value = props.initialLng ?? null
  pickedRadius.value = props.initialRadius ?? null
  routePoints.value = []
  vectorSource.clear()

  if (map && props.initialLat && props.initialLng) {
    map.getView().setCenter(fromLonLat([props.initialLng, props.initialLat]))
  }

  if (props.mode === 'point' && pickedLat.value && pickedLng.value) {
    drawMarker(pickedLat.value, pickedLng.value)
  } else if (props.mode === 'circle' && pickedLat.value && pickedLng.value) {
    drawCircle(pickedLat.value, pickedLng.value, pickedRadius.value || 500)
  }
  emitUpdate()
}

onMounted(async () => {
  await nextTick()
  setTimeout(() => {
    initMap()
    if (props.mode === 'point' && props.initialLat && props.initialLng) {
      drawMarker(props.initialLat, props.initialLng)
    } else if (props.mode === 'circle' && props.initialLat && props.initialLng) {
      drawCircle(props.initialLat, props.initialLng, props.initialRadius || 500)
    } else if (props.mode === 'line' && props.initialWaypoints?.length) {
      routePoints.value = props.initialWaypoints.map((wp) => [wp.lng, wp.lat])
      drawRouteLine()
    }
  }, 100)
})

onBeforeUnmount(() => {
  if (map) {
    map.setTarget(undefined)
    map = null
  }
})
</script>

<style scoped>
.map-picker {
  border: 1px solid #e4e7ed;
  border-radius: 6px;
  overflow: hidden;
}
.map-toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  background: #fafafa;
  border-bottom: 1px solid #e4e7ed;
}
.map-hint {
  flex: 1;
  font-size: 13px;
  color: #909399;
}
.search-bar {
  padding: 8px 12px;
  background: #f5f7fa;
  border-bottom: 1px solid #e4e7ed;
}
.map-container {
  height: v-bind(height);
  min-height: 250px;
  background: #f0f0f0;
}
.coord-display {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 8px 12px;
  font-size: 13px;
  color: #606266;
  background: #fafafa;
  border-top: 1px solid #e4e7ed;
}
.coord-display strong {
  color: #1890ff;
}
</style>
