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
  /** [0路支持] 纯GPS/BD终端的提示节点，点击不应发起视频播放 */
  disabled?: boolean
  infoNode?: boolean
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
  // [0路支持] 显式"纯GPS/BD无视频"判定
  const videoEnabledFlag = dev.video_enabled
  const explicitlyZeroVideo =
    videoEnabledFlag === false ||
    dev.videoEnabled === false ||
    (dev.total_channels === 0 && videoEnabledFlag !== true)

  // 后端 channels 可能是对象数组 [{id, channel, status, name, type}] 或数字数组
  const rawChannels = dev.channels
  let channelNumbers: number[] = explicitlyZeroVideo ? [] : [1]
  if (Array.isArray(rawChannels)) {
    channelNumbers = rawChannels
      .map((c: unknown) => {
        if (typeof c === 'number') return c
        const rec = (c ?? {}) as Record<string, unknown>
        return Number(rec.channel ?? rec.ch ?? NaN)
      })
      .filter((n: number) => !isNaN(n) && n > 0)
    // [0路支持] 只有非显式0路车辆，且确实没有通道数据才回退[1]，
    // 避免用户明明配置了0路，前端又强行塞一个"通道1"伪造节点。
    if (channelNumbers.length === 0 && !explicitlyZeroVideo) channelNumbers = [1]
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

  // 通道编号 = 后端 dev.channels ∪ allChannels 活跃流，取并集。
  // [P0修复] 不再丢弃 offline 通道：全部通道都显示，活跃的标绿灯，离线的标"空闲"仍可点击发起播放。
  // 只有 存在实时活跃帧 的通道才显示 online 绿灯；车辆 online ≠ 通道 online（通道绿灯 = 实际推流中）
  const activeChannelSet = new Set<number>()
  if (Array.isArray(allChannels) && allChannels.length > 0) {
    for (const c of allChannels) {
      const ch = Number(c.channel ?? c.ch ?? NaN)
      const chStatus = String(c.status ?? '')
      const chActive = c.active === true
      const hasFrames = Number(c.frames ?? c.frame_count ?? 0) > 0
      if (!isNaN(ch) && ch > 0 && ch <= 128 &&
        (chStatus === 'online' || chStatus === 'active' || chActive || hasFrames)) {
        activeChannelSet.add(ch)
      }
    }
  }

  // 通道列表 = 后端下发的全部通道 ∪ 活跃通道（并集，保留 offline 通道）
  const finalChannelSet = new Set<number>()
  for (const n of channelNumbers) {
    if (n > 0 && n <= 128) finalChannelSet.add(n)
  }
  for (const n of activeChannelSet) {
    finalChannelSet.add(n)
  }
  let finalChannelNumbers = Array.from(finalChannelSet).sort((a, b) => a - b)
  // [0路支持] 显式0路车辆不伪造[1]兜底通道
  if (finalChannelNumbers.length === 0 && !explicitlyZeroVideo) finalChannelNumbers = [1]
  const useChannels = finalChannelNumbers

  const channelNodes: TreeNode[] = useChannels.map((ch) => {
    // 通道 online 仅取决于：该通道确实有活跃流 / 有帧 / 后端该通道status=online/active；车辆 status==online 不再直接提升通道 online
    const fromAllChannels = allChannels
      ? allChannels.some((c) => {
          const cch = Number(c.channel ?? c.ch ?? NaN)
          const st = String(c.status ?? '')
          const hasF = Number(c.frames ?? c.frame_count ?? 0) > 0
          return cch === ch && (st === 'online' || st === 'active' || c.active === true || hasF)
        })
      : false
    const fromDevChannels = Array.isArray(rawChannels) && rawChannels.some((c: unknown) => {
      const rec = (c ?? {}) as Record<string, unknown>
      const cch = Number(rec.channel ?? rec.ch ?? NaN)
      const st = String(rec.status ?? '')
      const hasF = Number(rec.frames ?? rec.frame_count ?? 0) > 0
      return cch === ch && (st === 'online' || st === 'active' || rec.active === true || hasF)
    })
    const hasActiveStream = fromAllChannels || fromDevChannels ||
      activeChannelSet.has(ch)
    return {
      id: `dev-${dev.id}-ch${ch}`,
      label: `通道${ch}`,
      type: 'device' as const,
      status: hasActiveStream ? ('online' as const) : ('offline' as const),
      device: { ...deviceInfo, channel: ch },
    }
  })

  // [0路支持] 纯GPS/BD无视频终端 → 显示一个不可点击的提示节点替代通道列表
  if (explicitlyZeroVideo && channelNodes.length === 0) {
    const plateLabel = deviceInfo.plateNumber || deviceInfo.name || '该设备'
    channelNodes.push({
      id: `dev-${dev.id}-gps-only`,
      label: '🛰️ GPS-only 无视频通道',
      type: 'device',
      status: deviceInfo.status === 'online' ? ('online' as const) : ('offline' as const),
      disabled: true,
      infoNode: true,
      device: {
        ...deviceInfo,
        name: `${plateLabel} 为纯定位终端，不支持实时视频；可通过 JT808 拍照指令上传现场图片。`,
      },
    })
  }

  return {
    id: `grp-dev-${dev.id}`,
    label: String(dev.name || dev.plate_number || dev.plateNumber || ''),
    type: 'group',
    count: useChannels.length,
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
        // [P0修复] 包含全部通道（含 offline），用户可点击任意通道发起0x9101播放请求。
        // 只有活跃通道显示 online 绿灯，offline 通道显示"空闲"仍可点击。
        channels: channels.map((c) => ({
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
    // 统计车辆级设备（type === 'group' 表示车辆节点）
    if (node.type === 'group') count++
    if (node.children) count += countDevices(node.children)
  }
  return count
}

export function countOnlineDevices(nodes: TreeNode[]): number {
  let count = 0
  for (const node of nodes) {
    // 统计在线车辆（type === 'group' 且 status === 'online'）
    // 不统计通道节点（type === 'device'），因为通道是车辆的子节点
    if (node.type === 'group' && node.status === 'online') count++
    if (node.children) count += countOnlineDevices(node.children)
  }
  return count
}
