/**
 * 地图配置工具
 * 统一管理地图 API 密钥和其他配置
 *
 * 策略：优先使用天地图（需API Key），无Key时自动fallback到OpenStreetMap（免费无需Key）
 */

/** 当前使用的地图源类型 */
export type MapSource = 'tianditu' | 'osm'

/**
 * 获取天地图 API 密钥
 * 优先从环境变量获取，fallback 到用户本地存储，最后使用空字符串
 */
export function getTiandituKey(): string {
  const envKey = import.meta.env.VITE_TIANDITU_KEY
  if (envKey && envKey !== 'your_tianditu_api_key_here') {
    return envKey
  }
  const localKey = localStorage.getItem('tiandituKey')
  if (localKey) {
    return localKey
  }
  return ''
}

export function hasTiandituKey(): boolean {
  return !!getTiandituKey()
}

/**
 * 获取当前生效的地图源
 */
export function getCurrentMapSource(): MapSource {
  return hasTiandituKey() ? 'tianditu' : 'osm'
}

// ============================================================
// 天地图瓦片（需要 API Key）
// ============================================================

// 天地图CDN节点列表（保留 8 个槽位供 OL urls 选项轮询；统一走 /tianditu 代理后节点不再区分）
const TIAN_DITU_NODES = ['t0', 't1', 't2', 't3', 't4', 't5', 't6', 't7']

// 天地图瓦片基础URL：
// - 开发环境：走 Vite 代理 /tianditu（避免本地 HTTPS 证书问题）
// - 生产环境：走 Nginx 代理 /tianditu（云防火墙阻止直连外部地图服务器）
function tiandituBase(): string {
  return '/tianditu'
}

/** 返回8个CDN节点的URL数组（用于OL的urls选项实现负载均衡） */
export function getTiandituVecUrls(key: string): string[] {
  const base = tiandituBase()
  return TIAN_DITU_NODES.map(
    () =>
      `${base}/vec_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=vec&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`,
  )
}

export function getTiandituCvaUrls(key: string): string[] {
  const base = tiandituBase()
  return TIAN_DITU_NODES.map(
    () =>
      `${base}/cva_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=cva&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`,
  )
}

export function getTiandituCrossOrigin(): 'anonymous' | '' {
  return ''
}

/** 单URL模式（兼容旧代码），生产环境直连t0节点 */
export function getTiandituVecUrl(): string {
  const key = getTiandituKey()
  if (!key) return ''
  return `${tiandituBase()}/vec_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=vec&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`
}

export function getTiandituCvaUrl(): string {
  const key = getTiandituKey()
  if (!key) return ''
  return `${tiandituBase()}/cva_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=cva&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`
}

// ============================================================
// 备用地图瓦片（本地地图模式使用天地图瓦片）
// ============================================================

/** 本地地图模式也使用天地图瓦片（OSM 镜像已失效） */
export function getOsmVecUrl(): string {
  const key = getTiandituKey()
  if (key) {
    return `${tiandituBase()}/vec_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=vec&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`
  }
  return `${tiandituBase()}/vec_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=vec&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=12daf9d6ace6af04349118e370502881`
}

/** 本地地图模式也使用天地图注记瓦片 */
export function getOsmCvaUrl(): string {
  const key = getTiandituKey()
  if (key) {
    return `${tiandituBase()}/cva_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=cva&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=${key}`
  }
  return `${tiandituBase()}/cva_w/wmts?service=WMTS&request=GetTile&version=1.0.0&LAYER=cva&tileMatrixSet=w&TileMatrix={z}&TileRow={y}&TileCol={x}&style=default&format=tiles&tk=12daf9d6ace6af04349118e370502881`
}

export function getOsmCrossOrigin(): 'anonymous' | '' {
  return 'anonymous'
}

// ============================================================
// 统一接口：根据当前配置返回正确的瓦片URL
// ============================================================

/**
 * 获取矢量底图瓦片 URL（自动选择数据源）
 * 有天地图Key → 天地图矢量；无Key → OSM
 */
export function getVecTileUrl(): string {
  if (hasTiandituKey()) {
    return getTiandituVecUrl()
  }
  return getOsmVecUrl()
}

/**
 * 获取注记图层瓦片 URL
 */
export function getCvaTileUrl(): string {
  if (hasTiandituKey()) {
    return getTiandituCvaUrl()
  }
  return getOsmCvaUrl() // OSM 无独立注记层
}

/**
 * 获取跨域配置
 */
export function getCrossOrigin(): 'anonymous' | '' {
  if (hasTiandituKey()) {
    return getTiandituCrossOrigin()
  }
  return getOsmCrossOrigin()
}

/**
 * 获取完整地图配置
 */
export function getMapConfig() {
  const source = getCurrentMapSource()
  return {
    source,
    tiandituKey: getTiandituKey(),
    hasTiandituKey: hasTiandituKey(),
    vecUrl: getVecTileUrl(),
    cvaUrl: getCvaTileUrl(),
    crossOrigin: getCrossOrigin(),
  }
}
