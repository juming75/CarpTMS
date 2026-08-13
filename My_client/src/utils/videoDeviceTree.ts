/**
 * 视频中心设备树构建工具（技术债治理：从 VideoCenter.vue 剥离的纯函数层）
 *
 * 后端视频流/组织数据 → 前端 el-tree 三层结构（组织 → 车辆 → 8 通道"三一结构"）。
 * 全部为无 DOM/无 Vue 响应式依赖的纯函数，可独立单元测试。
 */

export interface VideoDeviceInfo {
  id: number
  name: string
  /** 后端可能下发数字或嵌套对象（防御性兼容，见 detectDeviceChannel） */
  channel?: number | { channel?: number }
  deviceNo?: string
  /** 历史兼容字段：部分旧数据以 deviceId 携带终端号 */
  deviceId?: string
  org?: string
  driver?: string
  vehicleStatus?: string
  signal?: string
  commTime?: string
  fuel?: string
  plateNumber?: string
  status?: string
}

export interface TreeNode {
  id: string
  label: string
  type: 'org' | 'group' | 'device'
  status?: 'online' | 'offline'
  count?: number
  children?: TreeNode[]
  device?: VideoDeviceInfo
}

export function mapOrgToTreeNode(org: Record<string, unknown>): TreeNode {
  const children = (org.children as Array<Record<string, unknown>> | undefined) || []
  const devices = (org.devices as Array<Record<string, unknown>> | undefined) || []
  const deviceNodes: TreeNode[] = devices.map((dev) => mapDeviceToTreeNode(dev))
  const groupNodes: TreeNode[] = children.map((child) => mapOrgToTreeNode(child))
  const allChildren = [...groupNodes, ...deviceNodes]
  const count = allChildren.reduce((acc, n) => acc + (n.type === 'device' ? 1 : n.count || 0), 0)
  return {
    id: String(org.id || `org-${Math.random().toString(36).slice(2, 8)}`),
    label: String(org.name || org.label || ''),
    type: 'org',
    count,
    children: allChildren,
  }
}

export function mapDeviceToTreeNode(
  dev: Record<string, unknown>,
  allChannels?: Array<Record<string, unknown>>,
): TreeNode {
  // 后端 channels 可能是对象数组 [{id, channel, status, name, type}] 或数字数组
  const rawChannels = dev.channels
  let channelNumbers: number[] = [1]
  if (Array.isArray(rawChannels)) {
    channelNumbers = rawChannels
      .map((c: unknown) => {
        if (typeof c === 'number') return c
        const rec = (c ?? {}) as Record<string, unknown>
        return Number(rec.channel ?? rec.ch ?? 1)
      })
      .filter((n: number) => !isNaN(n) && n > 0)
    if (channelNumbers.length === 0) channelNumbers = [1]
  }

  const status = dev.status === 'online' ? ('online' as const) : ('offline' as const)
  // 兼容两种 id 格式：纯数字 "66" 或前缀 "dev-66"
  const rawId = String(dev.id || '')
  const numericId = rawId.startsWith('dev-')
    ? parseInt(rawId.replace('dev-', ''), 10)
    : Number(rawId) || 0

  // [P0修复] deviceNo 必须有效：优先 device_no/deviceNo，回退 terminal_no/vehicle_id/plateNumber
  // 后端 play_stream 需要有效终端编号，空字符串会导致 400 错误
  const deviceNo = String(
    dev.device_no ||
      dev.deviceNo ||
      dev.terminal_no ||
      dev.terminalNo ||
      dev.plateNumber ||
      dev.plate_number ||
      '',
  )

  // 后端 StreamInfo 已统一为 camelCase 输出 (#[serde(rename_all = "camelCase")])
  // 兼容旧版 snake_case 字段名，优先使用新版
  const deviceInfo: VideoDeviceInfo = {
    id: numericId,
    name: String(dev.name || dev.plateNumber || dev.plate_number || ''),
    channel: channelNumbers[0],
    deviceNo,
    org: String(dev.org || dev.org_name || ''),
    driver: String(dev.driver || ''),
    vehicleStatus: String(dev.vehicleStatus || dev.vehicle_status || ''),
    signal: String(dev.signal || ''),
    commTime: String(dev.commTime || dev.comm_time || ''),
    fuel: String(dev.fuel || ''),
    plateNumber: String(dev.plateNumber || dev.plate_number || ''),
    status,
  }

  // 动态计算该车辆实际存在/活跃的通道编号（不再写死8个，根据后端 channels 下发 + allChannels 活跃流合并）。
  // - 优先：后端显式 dev.channels（数组，可能是数字或对象）
  // - 其次：allChannels（来自 quality-stats 的实时活跃通道）
  // - 再次：如果两个都没有 → 默认 fallback = [1]（一个通道都不存在时 UI 也不应该有 8 个绿灯）
  // - [P0修复] 只显示有活跃流的通道（status === 'online' 或 'active'），不再显示离线通道
  const explicitChannelSet = new Set<number>()
  if (Array.isArray(allChannels) && allChannels.length > 0) {
    for (const c of allChannels) {
      const ch = Number(c.channel ?? c.ch ?? NaN)
      const chStatus = String(c.status ?? '')
      const chActive = c.active === true
      // 只收集有活跃流的通道（online/active/active=true）
      if (!isNaN(ch) && ch > 0 && ch <= 128 &&
        (chStatus === 'online' || chStatus === 'active' || chActive)) {
        explicitChannelSet.add(ch)
      }
    }
  }

  // 如果 allChannels 没有提供活跃通道信息，回退到原始 channels 列表
  let finalChannelNumbers: number[]
  if (explicitChannelSet.size > 0) {
    finalChannelNumbers = Array.from(explicitChannelSet).sort((a, b) => a - b)
  } else {
    finalChannelNumbers = channelNumbers.filter((n) => n > 0 && n <= 128)
    if (finalChannelNumbers.length === 0) finalChannelNumbers = [1]
  }
  const useChannels = finalChannelNumbers.length > 0 ? finalChannelNumbers : [1]

  const channelNodes: TreeNode[] = useChannels.map((ch) => {
    // 检查该通道是否有活跃流（兼容对象数组和数字数组）
    const hasActiveStream = allChannels
      ? allChannels.some((c) => Number(c.channel ?? c.ch) === ch && (c.status === 'online' || c.status === 'active' || c.active === true))
      : explicitChannelSet.has(ch) && status === 'online'
    return {
      id: `dev-${dev.id}-ch${ch}`,
      label: `通道${ch}`,
      type: 'device' as const,
      status: hasActiveStream ? ('online' as const) : ('offline' as const),
      device: { ...deviceInfo, channel: ch },
    }
  })

  return {
    id: `grp-dev-${dev.id}`,
    label: String(dev.name || dev.plate_number || dev.plateNumber || ''),
    type: 'group',
    count: channelNodes.length,
    status,
    children: channelNodes,
  }
}

export function groupStreamsToTree(items: Array<Record<string, unknown>>): TreeNode[] {
  // [三一结构] 组织→车辆→8通道 三层结构
  // Step 1: 按组织分组
  const orgMap = new Map<string, Map<string, Array<Record<string, unknown>>>>()

  for (const item of items) {
    const terminalNo = String(
      item.terminalNo || item.terminal_no || item.deviceNo || item.device_no || '',
    )
    if (!terminalNo) continue

    const orgName = String(item.org_name || item.orgName || item.org || '未分组')

    if (!orgMap.has(orgName)) orgMap.set(orgName, new Map())
    const deviceMap = orgMap.get(orgName)!

    if (!deviceMap.has(terminalNo)) deviceMap.set(terminalNo, [])
    deviceMap.get(terminalNo)!.push(item)
  }

  // Step 2: 构建树形结构
  const result: TreeNode[] = []
  let orgIndex = 0

  for (const [orgName, deviceMap] of orgMap) {
    orgIndex++
    const vehicleNodes: TreeNode[] = []

    for (const [terminalNo, channels] of deviceMap) {
      // 取第一个通道的信息作为车辆信息
      const first = channels[0]

      // [P0修复] 构建虚拟设备对象，包含设备级字段和channels数组
      // first 是 StreamInfo（通道对象），需要提取设备级字段并附加 channels
      const deviceObj: Record<string, unknown> = {
        id: first.id || terminalNo,
        name: String(first.name || first.plateNumber || first.plate_number || ''),
        device_no: String(first.deviceNo || first.device_no || terminalNo),
        deviceNo: String(first.deviceNo || first.device_no || terminalNo),
        terminal_no: String(first.terminalNo || first.terminal_no || terminalNo),
        terminalNo: String(first.terminalNo || first.terminal_no || terminalNo),
        plateNumber: String(first.plateNumber || first.plate_number || ''),
        plate_number: String(first.plateNumber || first.plate_number || ''),
        status: first.status || 'offline',
        vehicleStatus: first.vehicleStatus || first.vehicle_status || '',
        signal: first.signal || '',
        commTime: first.commTime || first.comm_time || '',
        fuel: first.fuel || '',
        driver: first.driver || '',
        org: first.org_name || first.orgName || first.org || '',
        org_name: first.org_name || first.orgName || first.org || '',
        // 将 channels 数组附加到设备对象上，供 mapDeviceToTreeNode 使用
        // [P0修复] 只包含有活跃帧的通道（非 offline 状态），避免显示无摄像头的通道
        channels: channels
          .filter((c) => {
            const chStatus = String(c.status || 'offline')
            return chStatus === 'online' || chStatus === 'active' ||
              Number(c.frames ?? 0) > 0 || Number(c.frame_count ?? 0) > 0
          })
          .map((c) => ({
            id: c.stream_id || c.id,
            channel: Number(c.channel ?? 1),
            status: c.status || 'offline',
            name: String(c.name || `通道${c.channel ?? 1}`),
            type: 'channel',
          })),
      }

      const vehicleNode = mapDeviceToTreeNode(
        deviceObj,
        deviceObj.channels as Array<Record<string, unknown>>,
      )
      vehicleNodes.push(vehicleNode)
    }

    // 计算该组织下的车辆总数
    const vehicleCount = vehicleNodes.length

    result.push({
      id: `org-${orgIndex}`,
      label: orgName,
      type: 'org',
      count: vehicleCount,
      children: vehicleNodes,
    })
  }

  return result
}

export function countDevices(nodes: TreeNode[]): number {
  let count = 0
  for (const node of nodes) {
    if (node.type === 'device') count++
    if (node.children) count += countDevices(node.children)
  }
  return count
}

export function countOnlineDevices(nodes: TreeNode[]): number {
  let count = 0
  for (const node of nodes) {
    if (node.type === 'device' && node.status === 'online') count++
    if (node.children) count += countOnlineDevices(node.children)
  }
  return count
}
