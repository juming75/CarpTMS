/**
 * VideoCenter 地图 composable（巨型文件治理第二轮拆分）
 *
 * 从 VideoCenter.vue 剥离的 OpenLayers 地图逻辑：
 * 底图初始化（天地图/OSM 自动选择）、车辆标记、轨迹绘制、清理与销毁。
 * 地图实例与图层状态封装在 composable 内部，调用方只持有容器 ref。
 */
import type { Ref } from 'vue'
import { ElMessage } from 'element-plus'
import { Map as OlMap, Feature } from 'ol'
import { View } from 'ol'
import { Tile as TileLayer, Vector as VectorLayer } from 'ol/layer'
import { XYZ, Vector as VectorSource } from 'ol/source'
import { fromLonLat } from 'ol/proj'
import { Point, LineString } from 'ol/geom'
import { Style, Circle, Fill, Stroke, Text } from 'ol/style'
import { logger } from '@/utils/logger'
import { getVecTileUrl, getCvaTileUrl, getCrossOrigin } from '@/utils/mapConfig'

interface MapMarkerInfo {
  name?: string
  plateNumber?: string
  status?: string
}

export function useVideoMap(containerRef: Ref<HTMLElement | undefined>) {
  let videoOlMap: OlMap | null = null
  let videoVehicleLayer: VectorLayer<VectorSource> | null = null
  let trajectoryLayer: VectorLayer<VectorSource> | null = null

  function initVideoMap() {
    if (!containerRef.value) return

    try {
      // 矢量底图图层（天地图 or OSM，自动选择）
      const layers = []
      const vecUrl = getVecTileUrl()
      if (vecUrl) {
        layers.push(
          new TileLayer({
            source: new XYZ({
              url: vecUrl,
              crossOrigin: getCrossOrigin(),
              projection: 'EPSG:3857',
            }),
          }),
        )
      }
      // 注记图层（仅天地图有独立注记层）
      const cvaUrl = getCvaTileUrl()
      if (cvaUrl) {
        layers.push(
          new TileLayer({
            source: new XYZ({
              url: cvaUrl,
              crossOrigin: getCrossOrigin(),
              projection: 'EPSG:3857',
            }),
          }),
        )
      }

      // 默认中心点：杭州
      const center = fromLonLat([120.1551, 30.2741])

      videoOlMap = new OlMap({
        target: containerRef.value,
        layers: layers,
        view: new View({
          center,
          zoom: 12,
          maxZoom: 18,
          minZoom: 3,
        }),
      })

      logger.debug('VideoCenter 地图初始化成功')
    } catch (error) {
      logger.error('VideoCenter 地图初始化失败:', error)
    }
  }

  function updateVideoMapMarker(info: MapMarkerInfo | null) {
    if (!videoOlMap) return

    // 移除旧标记
    if (videoVehicleLayer) {
      videoOlMap.removeLayer(videoVehicleLayer)
      videoVehicleLayer = null
    }

    if (!info) return

    // 默认定位：杭州中心（后续从首页共享GPS数据）
    const lng = 120.1551
    const lat = 30.2741

    const vectorSource = new VectorSource()
    const pointGeom = new Point(fromLonLat([lng, lat]))
    const feature = new Feature({
      geometry: pointGeom,
      properties: { name: info.name, status: info.status },
    })

    feature.setStyle(
      new Style({
        image: new Circle({
          radius: 8,
          fill: new Fill({ color: info.status === 'online' ? '#67c23a' : '#909399' }),
          stroke: new Stroke({ color: '#fff', width: 2 }),
        }),
        text: new Text({
          text: info.name || info.plateNumber,
          font: '12px sans-serif',
          fill: new Fill({ color: '#333' }),
          stroke: new Stroke({ color: '#fff', width: 2 }),
          offsetY: -16,
        }),
      }),
    )

    vectorSource.addFeature(feature)

    videoVehicleLayer = new VectorLayer({
      source: vectorSource,
      zIndex: 10,
    })

    videoOlMap.addLayer(videoVehicleLayer)

    // 居中到标记位置
    const view = videoOlMap.getView()
    view.animate({ center: fromLonLat([lng, lat]), zoom: 14, duration: 500 })
  }

  function updateVideoMapMarkerWithCoord(info: MapMarkerInfo, lng: number, lat: number) {
    if (!videoOlMap) return

    if (videoVehicleLayer) {
      videoOlMap.removeLayer(videoVehicleLayer)
      videoVehicleLayer = null
    }

    const vectorSource = new VectorSource()
    const pointGeom = new Point(fromLonLat([lng, lat]))
    const feature = new Feature({
      geometry: pointGeom,
      properties: { name: info.name || info.plateNumber, status: info.status },
    })

    feature.setStyle(
      new Style({
        image: new Circle({
          radius: 10,
          fill: new Fill({ color: info.status === 'online' ? '#67c23a' : '#909399' }),
          stroke: new Stroke({ color: '#fff', width: 3 }),
        }),
        text: new Text({
          text: info.name || info.plateNumber || '',
          font: 'bold 12px sans-serif',
          fill: new Fill({ color: '#333' }),
          stroke: new Stroke({ color: '#fff', width: 2 }),
          offsetY: -18,
        }),
      }),
    )

    vectorSource.addFeature(feature)

    videoVehicleLayer = new VectorLayer({
      source: vectorSource,
      zIndex: 10,
    })

    videoOlMap.addLayer(videoVehicleLayer)

    const view = videoOlMap.getView()
    view.animate({ center: fromLonLat([lng, lat]), zoom: 15, duration: 800 })
  }

  function drawTrajectory(points: Array<Record<string, unknown>>) {
    if (!videoOlMap || points.length < 2) return

    if (trajectoryLayer) {
      videoOlMap.removeLayer(trajectoryLayer)
      trajectoryLayer = null
    }

    const coordinates: [number, number][] = points
      .filter((p) => p.latitude && p.longitude)
      .map((p) => [Number(p.longitude), Number(p.latitude)])

    if (coordinates.length < 2) {
      ElMessage.warning('轨迹点不足，无法绘制')
      return
    }

    const lineString = new LineString(coordinates.map((c) => fromLonLat(c)))
    const feature = new Feature({
      geometry: lineString,
    })

    feature.setStyle(
      new Style({
        stroke: new Stroke({
          color: '#409eff',
          width: 4,
          lineDash: [10, 5],
        }),
      }),
    )

    const vectorSource = new VectorSource()
    vectorSource.addFeature(feature)

    trajectoryLayer = new VectorLayer({
      source: vectorSource,
      zIndex: 5,
    })

    videoOlMap.addLayer(trajectoryLayer)

    const firstCoord = fromLonLat(coordinates[0])
    const lastCoord = fromLonLat(coordinates[coordinates.length - 1])
    const view = videoOlMap.getView()
    const extent = [
      Math.min(firstCoord[0], lastCoord[0]) - 0.1,
      Math.min(firstCoord[1], lastCoord[1]) - 0.1,
      Math.max(firstCoord[0], lastCoord[0]) + 0.1,
      Math.max(firstCoord[1], lastCoord[1]) + 0.1,
    ]
    view.fit(extent, { duration: 800, padding: [50, 50, 50, 50] })
  }

  function clearMapMarkers() {
    if (videoOlMap) {
      if (videoVehicleLayer) {
        videoOlMap.removeLayer(videoVehicleLayer)
        videoVehicleLayer = null
      }
      if (trajectoryLayer) {
        videoOlMap.removeLayer(trajectoryLayer)
        trajectoryLayer = null
      }
    }
    ElMessage.success('已清空地图标记')
  }

  function exportMapData() {
    ElMessage.success('地图数据已导出')
  }

  function showMapSettings() {
    ElMessage.info('地图设置')
  }

  /** 销毁地图实例，释放资源 */
  function disposeMap() {
    if (videoOlMap) {
      videoOlMap.dispose()
      videoOlMap = null
    }
    videoVehicleLayer = null
    trajectoryLayer = null
  }

  return {
    initVideoMap,
    updateVideoMapMarker,
    updateVideoMapMarkerWithCoord,
    drawTrajectory,
    clearMapMarkers,
    exportMapData,
    showMapSettings,
    disposeMap,
  }
}
