import { ref, computed } from 'vue'
import { videoApi, alarmApi } from '@/api'
import { logger } from '@/utils/logger'
import {
  countDevices,
  countOnlineDevices,
  groupStreamsToTree,
  mapOrgToTreeNode,
  type TreeNode,
  type VideoDeviceInfo,
} from '@/utils/videoDeviceTree'

/** 车辆监控表格行（底部「车辆监控」Tab） */
export interface MonitoredVehicle {
  id: number
  plateNumber: string
  status: string
  commTime: string
  locTime: string
  locStatus: string
  deviceNo: string
  orgName: string
}

/** 报警列表行（底部「报警信息」Tab） */
export interface AlarmItem {
  time: string
  plateNumber: string
  alarmType: string
  content: string
  status: string
}

export function getAlarmTypeColor(type: string) {
  if (type.includes('超速')) return 'danger'
  if (type.includes('疲劳')) return 'warning'
  if (type.includes('越界')) return 'warning'
  return 'info'
}

/** 在设备树中按名称/车牌/设备号递归搜索设备 */
export function findDeviceInTree(nodes: TreeNode[], keyword: string): VideoDeviceInfo | null {
  for (const node of nodes) {
    if (node.type === 'device' && node.device) {
      const device = node.device
      if (
        device.name?.toLowerCase().includes(keyword.toLowerCase()) ||
        device.plateNumber?.toLowerCase().includes(keyword.toLowerCase()) ||
        device.deviceNo?.toLowerCase().includes(keyword.toLowerCase())
      ) {
        return device
      }
    }
    if (node.children && node.children.length > 0) {
      const found = findDeviceInTree(node.children, keyword)
      if (found) return found
    }
  }
  return null
}

/**
 * VideoCenter 数据层（从 VideoCenter.vue 拆出，巨型文件治理第四轮）：
 * 设备树、监控车辆列表、报警列表的加载与派生统计。
 */
export function useVideoCenterData() {
  const deviceTree = ref<TreeNode[]>([])
  const treeLoading = ref(false)
  const currentNodeKey = ref<string>('')
  const defaultExpandedKeys = ref<string[]>([])
  const treeProps = {
    children: 'children',
    label: 'label',
  }

  async function loadDeviceTree() {
    treeLoading.value = true
    try {
      const response = (await videoApi.getStreams()) as {
        organizations?: Array<Record<string, unknown>>
        items?: Array<Record<string, unknown>>
      }
      const data = response as Record<string, unknown>
      if (data && data.organizations) {
        deviceTree.value = (data.organizations as Array<Record<string, unknown>>).map(
          mapOrgToTreeNode,
        )
      } else if (data && data.items) {
        deviceTree.value = groupStreamsToTree(data.items as Array<Record<string, unknown>>)
      } else if (Array.isArray(data)) {
        deviceTree.value = groupStreamsToTree(data as Array<Record<string, unknown>>)
      }
      // 默认展开根节点和第一层车辆节点
      const expandedKeys: string[] = []
      for (const org of deviceTree.value) {
        expandedKeys.push(org.id)
        if (org.children) {
          for (const child of org.children) {
            expandedKeys.push(child.id)
          }
        }
      }
      defaultExpandedKeys.value = expandedKeys
    } catch (error) {
      logger.error('加载设备树失败:', error)
    } finally {
      treeLoading.value = false
    }
  }

  // ====== 统计数据 ======
  const totalDevices = computed(() => countDevices(deviceTree.value))
  const onlineDevices = computed(() => countOnlineDevices(deviceTree.value))
  const offlineDevices = computed(() => totalDevices.value - onlineDevices.value)
  const starredDevices = ref(0)

  // ====== 车辆监控表格数据 ======
  const monitoredVehicles = ref<MonitoredVehicle[]>([])

  async function loadMonitoredVehicles() {
    try {
      const response = (await videoApi.getStreams()) as Record<string, unknown>
      // 从organizations[0].devices获取车辆级数据，而非items（通道级数据）
      const organizations = response.organizations as Array<Record<string, unknown>>
      if (organizations && organizations.length > 0) {
        const devices = organizations[0].devices as Array<Record<string, unknown>>
        monitoredVehicles.value = devices.map((item) => ({
          id: Number(item.vehicle_id || 0),
          plateNumber: String(item.plate_number || item.name || ''),
          status: String(item.status || 'offline'),
          commTime: String(item.comm_time || ''),
          locTime: String(item.loc_time || ''),
          locStatus: String(item.loc_status || (item.status === 'online' ? '已定位' : '未定位')),
          deviceNo: String(item.device_no || ''),
          orgName: String(item.org_name || ''),
        }))
      }
    } catch (error) {
      logger.error('加载监控车辆列表失败:', error)
    }
  }

  // ====== 报警列表 ======
  const alarmList = ref<AlarmItem[]>([])

  async function loadAlarmList() {
    try {
      const response = (await alarmApi.getAll({ page: 1, page_size: 50 })) as unknown as Record<
        string,
        unknown
      >
      const items = (response.items ||
        response.list ||
        (Array.isArray(response) ? response : [])) as Array<Record<string, unknown>>
      alarmList.value = items.map((item) => ({
        time: String(item.alertTime || item.alert_time || item.time || item.create_time || ''),
        plateNumber: String(item.plateNumber || item.plate_number || item.vehicle_name || ''),
        alarmType: String(item.alertType || item.alert_type || item.alarm_type || ''),
        content: String(item.description || item.content || ''),
        status: String(item.processing_result ? '已处理' : '未处理'),
      }))
    } catch (error) {
      logger.error('加载报警列表失败:', error)
    }
  }

  return {
    deviceTree,
    treeLoading,
    currentNodeKey,
    defaultExpandedKeys,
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
  }
}
