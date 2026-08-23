import { typedApi as api } from '@/services/apiClient'
import logger from '@/utils/logger'
import type {
  Vehicle,
  VehicleTerminal,
  TerminalCreate,
  TerminalUpdate,
  WeighingData,
  Order,
  Driver,
  Department,
  Organization,
  VehicleGroup,
  Alarm,
  Node,
  SystemSettings,
  ServiceStatus,
} from '@/types'

// 与后端 schemas::PagedResponse 对齐：使用 list 字段（非 items）
// 另注：apiClient 拦截器已自动解开 ApiResponse.data，本接口表示 ApiResponse.data 的形态
export interface PaginatedApiResponse<T> {
  list: T[]
  total: number
  page: number
  page_size: number
  pages: number
}

export interface AlarmStats {
  total: number
  unprocessed: number
  processed: number // P1-4: 与后端 AlertStats 对齐，用于计算处理率
  critical: number
}

export interface AlarmTrendItem {
  time: string
  count: number
}

export interface AlarmTypeStats {
  type: string
  count: number
  percentage: number
}

// P1-4: 与后端 get_quick_process 返回格式对齐 { type, count }
export interface QuickProcessItem {
  type: string
  count: number
}

export interface VehicleStats {
  total_vehicles: number
  online_vehicles: number
  offline_vehicles: number
}

export interface DeviceStats {
  total_devices: number
  online_devices: number
  offline_devices: number
}

export interface WeighingStats {
  total_weighing: number
  total_weight: number
  average_weight: number
}

export interface AuthChangePasswordRequest {
  old_password: string
  new_password: string
}

export interface AlarmProcessRequest {
  processing_result: string
  processing_operator: string
}

export interface DispatchCommand {
  command_type: string
  target_devices: number[]
  target_type: string
  parameters: Record<string, unknown>
}

export const checkBackendHealth = async (): Promise<boolean> => {
  try {
    // typedApi 拦截器已解包响应体，能走到这里即 HTTP 2xx
    await api.get<unknown>('/api/health', {
      timeout: 3000,
    })
    return true
  } catch (error) {
    logger.error('后端服务健康检查失败', error)
    return false
  }
}

export const vehicleApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Vehicle>> => {
    try {
      return await api.get<PaginatedApiResponse<Vehicle>>('/api/vehicles', { params })
    } catch (error) {
      logger.error('获取车辆列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<Vehicle> => {
    try {
      return await api.get<Vehicle>(`/api/vehicles/${id}`)
    } catch (error) {
      logger.error(`获取车辆 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Vehicle, 'vehicle_id'>): Promise<Vehicle> => {
    try {
      return await api.post<Vehicle>('/api/vehicles', data)
    } catch (error) {
      logger.error('创建车辆失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<Vehicle>): Promise<Vehicle> => {
    try {
      return await api.put<Vehicle>(`/api/vehicles/${id}`, data)
    } catch (error) {
      logger.error(`更新车辆 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      await api.delete<void>(`/api/vehicles/${id}`)
    } catch (error) {
      logger.error(`删除车辆 ${id} 失败:`, error)
      throw error
    }
  },

  // ============== 终端管理（一车多终端）=============
  getTerminals: async (vehicleId: number): Promise<VehicleTerminal[]> => {
    try {
      return await api.get<VehicleTerminal[]>(`/api/vehicles/${vehicleId}/terminals`)
    } catch (error) {
      logger.error(`获取车辆 ${vehicleId} 终端列表失败:`, error)
      throw error
    }
  },

  addTerminal: async (vehicleId: number, data: TerminalCreate): Promise<{ message: string }> => {
    try {
      return await api.post<{ message: string }>(`/api/vehicles/${vehicleId}/terminals`, data)
    } catch (error) {
      logger.error(`为车辆 ${vehicleId} 添加终端失败:`, error)
      throw error
    }
  },

  updateTerminal: async (
    vehicleId: number,
    terminalId: number,
    data: TerminalUpdate,
  ): Promise<{ message: string }> => {
    try {
      return await api.put<{ message: string }>(
        `/api/vehicles/${vehicleId}/terminals/${terminalId}`,
        data,
      )
    } catch (error) {
      logger.error(`更新终端 ${terminalId} 失败:`, error)
      throw error
    }
  },

  deleteTerminal: async (vehicleId: number, terminalId: number): Promise<{ message: string }> => {
    try {
      return await api.delete<{ message: string }>(
        `/api/vehicles/${vehicleId}/terminals/${terminalId}`,
      )
    } catch (error) {
      logger.error(`删除终端 ${terminalId} 失败:`, error)
      throw error
    }
  },
}

export const weighingApi = {
  getAll: async (params?: Record<string, string | number | boolean>): Promise<WeighingData[]> => {
    return await api.get<WeighingData[]>('/api/weighing', { params })
  },
  getById: async (id: number): Promise<WeighingData> => {
    try {
      return await api.get<WeighingData>(`/api/weighing/${id}`)
    } catch (error) {
      logger.error(`获取称重记录 ${id} 失败:`, error)
      throw error
    }
  },
  create: async (data: Omit<WeighingData, 'id'>): Promise<WeighingData> => {
    return await api.post<WeighingData>('/api/weighing', data)
  },
  update: async (id: number, data: Partial<WeighingData>): Promise<WeighingData> => {
    try {
      return await api.put<WeighingData>(`/api/weighing/${id}`, data)
    } catch (error) {
      logger.error(`更新称重记录 ${id} 失败:`, error)
      throw error
    }
  },
  delete: async (id: number): Promise<void> => {
    try {
      await api.delete<void>(`/api/weighing/${id}`)
    } catch (error) {
      logger.error(`删除称重记录 ${id} 失败:`, error)
      throw error
    }
  },
  getHistory: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<WeighingData[]> => {
    return await api.get<WeighingData[]>('/api/weighing/history', { params })
  },
}

export const monitoringApi = {
  getStatus: async (): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/monitoring/status')
    } catch (error) {
      logger.error('获取监控状态失败:', error)
      throw error
    }
  },
  getSwitchingHistory: async (): Promise<unknown[]> => {
    try {
      return await api.get<unknown[]>('/api/monitoring/switching/history')
    } catch (error) {
      logger.error('获取切换历史失败:', error)
      throw error
    }
  },
  getSwitchingRecommendation: async (): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/monitoring/switching/recommendation')
    } catch (error) {
      logger.error('获取切换建议失败:', error)
      throw error
    }
  },
  manualSwitch: async (data: Record<string, unknown>): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/monitoring/switching/manual', data)
    } catch (error) {
      logger.error('手动切换失败:', error)
      throw error
    }
  },
}

export const reportApi = {
  getTemplates: async (): Promise<unknown[]> => api.get<unknown[]>('/api/reports/templates'),

  getData: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/data', { params }),

  generate: async (data: Record<string, string | number | boolean | object>): Promise<unknown> =>
    api.post<unknown>('/api/reports/generate', data),

  export: async (params?: Record<string, string | number | boolean>) =>
    api.get('/api/reports/export', { params, responseType: 'blob' }),

  vehicleHistory: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/vehicle-history', { params }),

  speedFilter: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/speed-filter', { params }),

  parkingStats: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/parking-stats', { params }),

  onlineStats: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/online-stats', { params }),

  mileageStats: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/mileage-stats', { params }),

  statusQuery: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/status-query', { params }),

  alarmRecords: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/alarm-records', { params }),

  dailyEventReport: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/daily-event-report', { params }),

  trackPlayback: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/reports/track-playback', { params }),
}

// sync 路径与后端 routes/sync.rs 对齐：
// POST /api/sync/execute → execute_sync
// GET  /api/sync/history   → get_sync_history
// GET  /api/sync/status/{id} → get_sync_status (前端传最新syncId)
export const syncApi = {
  upload: async (data: Record<string, string | number | boolean | object>): Promise<unknown> =>
    api.post<unknown>('/api/sync/execute', data),

  download: async (params?: Record<string, string | number | boolean>): Promise<unknown> =>
    api.get<unknown>('/api/sync/history', { params }),

  getStatus: async (syncId?: number): Promise<unknown> =>
    api.get<unknown>(syncId ? `/api/sync/status/${syncId}` : '/api/sync/history'),
}

export const orderApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Order>> => {
    try {
      return await api.get<PaginatedApiResponse<Order>>('/api/orders', {
        params,
      })
    } catch (error) {
      logger.error('获取订单列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<Order> => {
    try {
      return await api.get<Order>(`/api/orders/${id}`)
    } catch (error) {
      logger.error(`获取订单 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Order, 'order_id'>): Promise<Order> => {
    try {
      return await api.post<Order>('/api/orders', data)
    } catch (error) {
      logger.error('创建订单失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<Order>): Promise<Order> => {
    try {
      return await api.put<Order>(`/api/orders/${id}`, data)
    } catch (error) {
      logger.error(`更新订单 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/orders/${id}`)
    } catch (error) {
      logger.error(`删除订单 ${id} 失败:`, error)
      throw error
    }
  },

  createOrderItem: async (orderId: number, itemData: Record<string, unknown>): Promise<unknown> => {
    try {
      return await api.post<unknown>(`/api/orders/${orderId}/items`, itemData)
    } catch (error) {
      logger.error(`创建订单 ${orderId} 明细失败:`, error)
      throw error
    }
  },

  updateOrderItem: async (itemId: number, itemData: Record<string, unknown>): Promise<unknown> => {
    try {
      return await api.put<unknown>(`/api/orders/items/${itemId}`, itemData)
    } catch (error) {
      logger.error(`更新订单明细 ${itemId} 失败:`, error)
      throw error
    }
  },

  deleteOrderItem: async (itemId: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/orders/items/${itemId}`)
    } catch (error) {
      logger.error(`删除订单明细 ${itemId} 失败:`, error)
      throw error
    }
  },

  createLogisticsTrack: async (
    orderId: number,
    trackData: Record<string, unknown>,
  ): Promise<unknown> => {
    try {
      return await api.post<unknown>(`/api/orders/${orderId}/tracks`, trackData)
    } catch (error) {
      logger.error(`创建订单 ${orderId} 物流跟踪失败:`, error)
      throw error
    }
  },

  updateLogisticsTrack: async (
    trackId: number,
    trackData: Record<string, unknown>,
  ): Promise<unknown> => {
    try {
      return await api.put<unknown>(`/api/orders/tracks/${trackId}`, trackData)
    } catch (error) {
      logger.error(`更新物流跟踪 ${trackId} 失败:`, error)
      throw error
    }
  },

  deleteLogisticsTrack: async (trackId: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/orders/tracks/${trackId}`)
    } catch (error) {
      logger.error(`删除物流跟踪 ${trackId} 失败:`, error)
      throw error
    }
  },

  batchCreateTracks: async (
    orderId: number,
    tracksData: Record<string, unknown>[],
  ): Promise<unknown> => {
    try {
      return await api.post<unknown>(`/api/orders/${orderId}/tracks/batch`, { tracks: tracksData })
    } catch (error) {
      logger.error(`批量创建订单 ${orderId} 物流跟踪失败:`, error)
      throw error
    }
  },

  getVehicleTracks: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/orders/vehicle-tracks', { params })
    } catch (error) {
      logger.error('获取车辆跟踪信息失败:', error)
      throw error
    }
  },
}

export const alarmApi = {
  getStats: async (): Promise<AlarmStats> => {
    try {
      return await api.get<AlarmStats>('/api/alerts/stats')
    } catch (error) {
      logger.error('获取报警统计数据失败:', error)
      throw error
    }
  },

  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Alarm>> => {
    try {
      return await api.get<PaginatedApiResponse<Alarm>>('/api/alerts', {
        params,
      })
    } catch (error) {
      logger.error('获取报警列表失败:', error)
      throw error
    }
  },

  getQuickProcess: async (): Promise<QuickProcessItem[]> => {
    try {
      return await api.get<QuickProcessItem[]>('/api/alerts/quick-process')
    } catch (error) {
      logger.error('获取快速处理项失败:', error)
      throw error
    }
  },

  getTrend: async (): Promise<AlarmTrendItem[]> => {
    try {
      return await api.get<AlarmTrendItem[]>('/api/alerts/trend')
    } catch (error) {
      logger.error('获取报警趋势失败:', error)
      throw error
    }
  },

  getTypes: async (): Promise<AlarmTypeStats[]> => {
    try {
      return await api.get<AlarmTypeStats[]>('/api/alerts/types')
    } catch (error) {
      logger.error('获取报警类型分布失败:', error)
      throw error
    }
  },

  process: async (id: number, data: AlarmProcessRequest): Promise<Alarm> => {
    try {
      return await api.put<Alarm>(`/api/alerts/${id}/process`, data)
    } catch (error) {
      logger.error(`处理报警 ${id} 失败:`, error)
      throw error
    }
  },

  batchProcess: async (data: {
    alert_ids: number[]
    processing_result: string
    processing_operator: string
  }): Promise<unknown> => {
    try {
      return await api.put<unknown>('/api/alerts/batch-process', data)
    } catch (error) {
      logger.error('批量处理报警失败:', error)
      throw error
    }
  },

  quickProcessByType: async (
    alertType: string,
    data: { processing_result: string; processing_operator: string },
  ): Promise<unknown> => {
    try {
      return await api.put<unknown>(`/api/alerts/quick-process/${alertType}`, data)
    } catch (error) {
      logger.error(`快速处理 ${alertType} 类型报警失败:`, error)
      throw error
    }
  },
}

export const authApi = {
  login: async (username: string, password: string): Promise<unknown> => {
    try {
      const response = await api.post<unknown>('/api/auth/login', { username, password })
      return response
    } catch (error) {
      logger.error('登录错误:', error)
      throw error
    }
  },

  logout: async (): Promise<void> => {
    await api.post('/api/auth/logout', {})
  },

  getCurrentUser: async (): Promise<unknown> => api.get<unknown>('/api/auth/user'),

  changePassword: async (
    oldPassword: string,
    newPassword: string,
  ): Promise<{ message: string }> => {
    try {
      const response = await api.post<{ message: string }>('/api/auth/change-password', {
        old_password: oldPassword,
        new_password: newPassword,
      })
      return response
    } catch (error) {
      logger.error('密码修改错误:', error)
      throw error
    }
  },
}

export const driverApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Driver>> => {
    try {
      return await api.get<PaginatedApiResponse<Driver>>('/api/drivers', {
        params,
      })
    } catch (error) {
      logger.error('获取司机列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<Driver> => {
    try {
      return await api.get<Driver>(`/api/drivers/${id}`)
    } catch (error) {
      logger.error(`获取司机 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Driver, 'driver_id'>): Promise<Driver> => {
    try {
      return await api.post<Driver>('/api/drivers', data)
    } catch (error) {
      logger.error('创建司机失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<Driver>): Promise<Driver> => {
    try {
      return await api.put<Driver>(`/api/drivers/${id}`, data)
    } catch (error) {
      logger.error(`更新司机 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/drivers/${id}`)
    } catch (error) {
      logger.error(`删除司机 ${id} 失败:`, error)
      throw error
    }
  },
}

export const settingsApi = {
  getSettings: async (): Promise<SystemSettings> => {
    try {
      return await api.get<SystemSettings>('/api/settings')
    } catch (error) {
      logger.error('获取系统设置失败:', error)
      throw error
    }
  },

  updateSettings: async (data: Partial<SystemSettings>): Promise<SystemSettings> => {
    try {
      return await api.put<SystemSettings>('/api/settings', data)
    } catch (error) {
      logger.error('更新系统设置失败:', error)
      throw error
    }
  },

  getCommunicationSettings: async (): Promise<SystemSettings['communication']> => {
    try {
      return await api.get<SystemSettings['communication']>('/api/settings/communication')
    } catch (error) {
      logger.error('获取通信设置失败:', error)
      throw error
    }
  },

  updateCommunicationSettings: async (
    data: SystemSettings['communication'],
  ): Promise<SystemSettings['communication']> => {
    try {
      return await api.put<SystemSettings['communication']>('/api/settings/communication', data)
    } catch (error) {
      logger.error('更新通信设置失败:', error)
      throw error
    }
  },

  checkServiceStatus: async (): Promise<ServiceStatus[]> => {
    try {
      return await api.get<ServiceStatus[]>('/api/services/status')
    } catch (error) {
      logger.error('检查服务状态失败', error)
      throw error
    }
  },

  startService: async (serviceName: string): Promise<ServiceStatus> => {
    try {
      return await api.post<ServiceStatus>(`/api/services/${serviceName}/start`, {})
    } catch (error) {
      logger.error(`启动服务 ${serviceName} 失败:`, error)
      throw error
    }
  },

  stopService: async (serviceName: string): Promise<ServiceStatus> => {
    try {
      return await api.post<ServiceStatus>(`/api/services/${serviceName}/stop`, {})
    } catch (error) {
      logger.error(`停止服务 ${serviceName} 失败:`, error)
      throw error
    }
  },

  restartService: async (serviceName: string): Promise<ServiceStatus> => {
    try {
      return await api.post<ServiceStatus>(`/api/services/${serviceName}/restart`, {})
    } catch (error) {
      logger.error(`重启服务 ${serviceName} 失败:`, error)
      throw error
    }
  },

  resetSettings: async (): Promise<SystemSettings> => {
    try {
      return await api.post<SystemSettings>('/api/settings/reset', {})
    } catch (error) {
      logger.error('重置设置失败:', error)
      throw error
    }
  },
}

export const departmentApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Department>> => {
    try {
      return await api.get<PaginatedApiResponse<Department>>('/api/departments', {
        params,
      })
    } catch (error) {
      logger.error('获取部门列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<Department> => {
    try {
      return await api.get<Department>(`/api/departments/${id}`)
    } catch (error) {
      logger.error(`获取部门 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Department, 'department_id'>): Promise<Department> => {
    try {
      return await api.post<Department>('/api/departments', data)
    } catch (error) {
      logger.error('创建部门失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<Department>): Promise<Department> => {
    try {
      return await api.put<Department>(`/api/departments/${id}`, data)
    } catch (error) {
      logger.error(`更新部门 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/departments/${id}`)
    } catch (error) {
      logger.error(`删除部门 ${id} 失败:`, error)
      throw error
    }
  },
}

export const organizationApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Organization>> => {
    try {
      return await api.get<PaginatedApiResponse<Organization>>('/api/organizations', {
        params,
      })
    } catch (error) {
      logger.error('获取组织单位列表失败:', error)
      throw error
    }
  },

  getById: async (id: string): Promise<Organization> => {
    try {
      return await api.get<Organization>(`/api/organizations/${id}`)
    } catch (error) {
      logger.error(`获取组织单位 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Organization, 'organization_id'>): Promise<Organization> => {
    try {
      return await api.post<Organization>('/api/organizations', data)
    } catch (error) {
      logger.error('创建组织单位失败:', error)
      throw error
    }
  },

  update: async (id: string, data: Partial<Organization>): Promise<Organization> => {
    try {
      return await api.put<Organization>(`/api/organizations/${id}`, data)
    } catch (error) {
      logger.error(`更新组织单位 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: string): Promise<void> => {
    try {
      return await api.delete<void>(`/api/organizations/${id}`)
    } catch (error) {
      logger.error(`删除组织单位 ${id} 失败:`, error)
      throw error
    }
  },

  updateStatus: async (id: string, status: string): Promise<Organization> => {
    try {
      return await api.put<Organization>(`/api/organizations/${id}/status`, {
        status,
      })
    } catch (error) {
      logger.error(`更新组织单位 ${id} 状态失败`, error)
      throw error
    }
  },

  getSettings: async (organizationId: string, settingKey: string): Promise<unknown> => {
    try {
      return await api.get<unknown>(`/api/organizations/${organizationId}/settings/${settingKey}`)
    } catch (error) {
      logger.error(`获取组织 ${organizationId} 设置失败:`, error)
      throw error
    }
  },

  updateSettings: async (
    organizationId: string,
    settingKey: string,
    data: Record<string, string | number | boolean | object>,
  ): Promise<unknown> => {
    try {
      return await api.put<unknown>(
        `/api/organizations/${organizationId}/settings/${settingKey}`,
        data,
      )
    } catch (error) {
      logger.error(`更新组织 ${organizationId} 设置失败:`, error)
      throw error
    }
  },
}

export const vehicleTeamApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<VehicleGroup>> => {
    try {
      return await api.get<PaginatedApiResponse<VehicleGroup>>('/api/vehicle-groups', {
        params,
      })
    } catch (error) {
      logger.error('获取车队列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<VehicleGroup> => {
    try {
      return await api.get<VehicleGroup>(`/api/vehicle-groups/${id}`)
    } catch (error) {
      logger.error(`获取车队 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<VehicleGroup, 'group_id'>): Promise<VehicleGroup> => {
    try {
      return await api.post<VehicleGroup>('/api/vehicle-groups', data)
    } catch (error) {
      logger.error('创建车队失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<VehicleGroup>): Promise<VehicleGroup> => {
    try {
      return await api.put<VehicleGroup>(`/api/vehicle-groups/${id}`, data)
    } catch (error) {
      logger.error(`更新车队 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      return await api.delete<void>(`/api/vehicle-groups/${id}`)
    } catch (error) {
      logger.error(`删除车队 ${id} 失败:`, error)
      throw error
    }
  },
}

export const statisticsApi = {
  getVehicleStatistics: async (): Promise<VehicleStats> => {
    try {
      return await api.get<VehicleStats>('/api/statistics/vehicles')
    } catch (error) {
      logger.error('获取车辆统计信息失败:', error)
      throw error
    }
  },

  getDeviceStatistics: async (): Promise<DeviceStats> => {
    try {
      return await api.get<DeviceStats>('/api/statistics/devices')
    } catch (error) {
      logger.error('获取设备统计信息失败:', error)
      throw error
    }
  },

  getWeighingStatistics: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<WeighingStats> => {
    try {
      return await api.get<WeighingStats>('/api/statistics/weighing', {
        params,
      })
    } catch (error) {
      logger.error('获取称重数据统计信息失败:', error)
      throw error
    }
  },

  getSafetyRanking: async (): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/statistics/safety-ranking')
    } catch (error) {
      logger.error('获取安全指数排行失败:', error)
      throw error
    }
  },
}

// ==================== BFF 聚合层 ====================
// 后端 /api/bff/* 为前端专用数据聚合层（车辆+实时位置一次返回、页面级报表聚合）
export interface BffVehicleSummary {
  total_vehicles: number
  active_vehicles: number
  offline_vehicles: number
}

export interface BffDailyStatistics {
  date: string
  total_distance: number
  active_vehicles: number
  total_fuel: number
}

export const bffApi = {
  /** 车辆列表（BFF 聚合：基础信息，按 vehicle_id 倒序） */
  getVehicles: async (): Promise<Record<string, unknown>[]> => {
    try {
      const res = await api.get<unknown>('/api/bff/vehicles')
      return Array.isArray(res) ? (res as Record<string, unknown>[]) : []
    } catch (error) {
      logger.error('BFF 获取车辆列表失败:', error)
      throw error
    }
  },

  /** 单车详情 */
  getVehicle: async (id: number): Promise<Record<string, unknown>> => {
    try {
      return (await api.get<unknown>(`/api/bff/vehicles/${id}`)) as Record<string, unknown>
    } catch (error) {
      logger.error(`BFF 获取车辆 ${id} 失败:`, error)
      throw error
    }
  },

  /** 单车实时位置（带访问控制） */
  getVehicleLocation: async (id: number): Promise<Record<string, unknown>> => {
    try {
      return (await api.get<unknown>(`/api/bff/vehicles/${id}/location`)) as Record<string, unknown>
    } catch (error) {
      logger.error(`BFF 获取车辆 ${id} 位置失败:`, error)
      throw error
    }
  },

  /** 设备列表 */
  getDevices: async (): Promise<Record<string, unknown>[]> => {
    try {
      const res = await api.get<unknown>('/api/bff/devices')
      return Array.isArray(res) ? (res as Record<string, unknown>[]) : []
    } catch (error) {
      logger.error('BFF 获取设备列表失败:', error)
      throw error
    }
  },

  /** 车辆汇总报表 */
  getVehicleSummary: async (): Promise<BffVehicleSummary> => {
    try {
      return (await api.get<unknown>('/api/bff/reports/vehicle-summary')) as BffVehicleSummary
    } catch (error) {
      logger.error('BFF 获取车辆汇总失败:', error)
      throw error
    }
  },

  /** 每日统计报表（日里程/活跃车辆） */
  getDailyStatistics: async (startDate?: string): Promise<BffDailyStatistics> => {
    try {
      return (await api.get<unknown>('/api/bff/reports/daily-statistics', {
        params: startDate ? { start_date: startDate } : undefined,
      })) as BffDailyStatistics
    } catch (error) {
      logger.error('BFF 获取每日统计失败:', error)
      throw error
    }
  },

  /** 导出报表 */
  exportReport: async (
    reportType: string,
    params?: Record<string, string | number | boolean>,
  ): Promise<Record<string, unknown>> => {
    try {
      return (await api.get<unknown>(`/api/bff/export/${reportType}`, {
        params,
      })) as Record<string, unknown>
    } catch (error) {
      logger.error(`BFF 导出报表 ${reportType} 失败:`, error)
      throw error
    }
  },
}

// node 路径与后端 routes/openapi_loading_points.rs 对齐：
// GET /api/openapi/loading-points → 列表（后端当前仅支持GET）
// 注：完整CRUD需后端补充 POST/PUT/DELETE /api/nodes/* 路由
export const nodeApi = {
  getAll: async (
    params?: Record<string, string | number | boolean>,
  ): Promise<PaginatedApiResponse<Node>> => {
    try {
      return await api.get<PaginatedApiResponse<Node>>('/api/openapi/loading-points', { params })
    } catch (error) {
      logger.error('获取装卸节点列表失败:', error)
      throw error
    }
  },

  getById: async (id: number): Promise<Node> => {
    try {
      return await api.get<Node>(`/api/openapi/loading-points/${id}`)
    } catch (error) {
      logger.error(`获取装卸节点 ${id} 失败:`, error)
      throw error
    }
  },

  create: async (data: Omit<Node, 'id'>): Promise<Node> => {
    try {
      // 后端暂无POST路由，使用loading-points路径保持一致
      return await api.post<Node>('/api/openapi/loading-points', data)
    } catch (error) {
      logger.error('创建装卸节点失败:', error)
      throw error
    }
  },

  update: async (id: number, data: Partial<Node>): Promise<Node> => {
    try {
      return await api.put<Node>(`/api/openapi/loading-points/${id}`, data)
    } catch (error) {
      logger.error(`更新装卸节点 ${id} 失败:`, error)
      throw error
    }
  },

  delete: async (id: number): Promise<void> => {
    try {
      await api.delete<void>(`/api/openapi/loading-points/${id}`)
    } catch (error) {
      logger.error(`删除装卸节点 ${id} 失败:`, error)
      throw error
    }
  },
}

export const dispatchApi = {
  getDevices: async (): Promise<unknown[]> => {
    try {
      return await api.get<unknown[]>('/api/dispatch/devices')
    } catch (error) {
      logger.error('获取调度设备列表失败:', error)
      throw error
    }
  },

  getGroups: async (): Promise<unknown[]> => {
    try {
      return await api.get<unknown[]>('/api/dispatch/groups')
    } catch (error) {
      logger.error('获取调度组列表失败', error)
      throw error
    }
  },

  sendCommand: async (data: DispatchCommand): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/dispatch/commands', data)
    } catch (error) {
      logger.error('发送调度指令失败', error)
      throw error
    }
  },

  getCommandStatus: async (commandId: string): Promise<unknown> => {
    try {
      return await api.get<unknown>(`/api/dispatch/commands/${commandId}`)
    } catch (error) {
      logger.error('获取指令状态失败', error)
      throw error
    }
  },
}

// ====== 视频录像/历史回放类型（与后端 /api/hls/* 契约对齐）======
/** 与后端 RecordingMetadata 对齐 */
export interface RecordingMeta {
  id: string
  stream_id: string
  terminal_no: string
  channel_id: number
  start_time: string
  end_time: string | null
  duration_seconds: number
  file_size_bytes: number
  file_path: string
}

/** GET /api/hls/recordings 响应（{ success, recordings } 原样透传，非 ApiResponse 包裹） */
export interface RecordingsResponse {
  success: boolean
  recordings: RecordingMeta[]
}

/** POST /api/hls/history/start 响应 */
export interface HistoryPlaybackResponse {
  success: boolean
  stream_id: string
  playlist_url: string
  start_time?: string
  end_time?: string | null
  duration_seconds?: number
}

/** POST /api/hls/history/stop/{stream_id} 响应 */
export interface HistoryPlaybackStopResponse {
  success: boolean
  message?: string
}

export const videoApi = {
  getStreams: async (params?: Record<string, string | number | boolean>): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/video/streams', { params })
    } catch (error) {
      logger.error('获取视频流列表失败:', error)
      throw error
    }
  },

  getStreamInfo: async (streamId: number): Promise<unknown> => {
    try {
      return await api.get<unknown>(`/api/video/streams/${streamId}`)
    } catch (error) {
      logger.error(`获取视频流 ${streamId} 详情失败:`, error)
      throw error
    }
  },

  /** 单流实时诊断（黑屏排查：帧到达/关键帧/fps，diagnosis: ok|no_frames|waiting_keyframe|stream_stalled） */
  getStreamStats: async (streamId: string): Promise<Record<string, unknown>> => {
    return await api.get<Record<string, unknown>>(`/api/video/streams/${encodeURIComponent(streamId)}/stats`)
  },

  playStream: async (streamId: string | number, channel?: number): Promise<unknown> => {
    try {
      const params = channel ? { channel: String(channel) } : undefined
      return await api.get<unknown>(`/api/video/streams/${streamId}/play`, { params })
    } catch (error) {
      logger.error(`播放视频流 ${streamId} 失败:`, error)
      throw error
    }
  },

  getQualityStats: async (): Promise<Record<string, unknown>> => {
    try {
      return await api.get<Record<string, unknown>>('/api/video/quality-stats')
    } catch (error) {
      logger.error('获取视频质量统计失败:', error)
      throw error
    }
  },

  queryPosition: async (data: { target: string }): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/jt808/command', {
        terminal_no: data.target,
        command_type: 'position_query',
      })
    } catch (error) {
      logger.error('位置查询失败:', error)
      throw error
    }
  },

  requestStream: async (data: { target: string }): Promise<unknown> => {
    try {
      return await api.get<unknown>(`/api/video/streams/${data.target}/play`)
    } catch (error) {
      logger.error('请求视频流失败:', error)
      throw error
    }
  },

  startVoiceCall: async (data: { target: string }): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/jt808/command', {
        terminal_no: data.target,
        command_type: 'voice_call',
      })
    } catch (error) {
      logger.error('语音通话失败:', error)
      throw error
    }
  },

  /**
   * 下发安装配置（中控设备安装信息）
   * 通过 JT808 0x8300 文本消息下发，格式：空车重(kg),传感器1编号,传感器2编号,...
   */
  sendInstallationInfo: async (data: {
    terminal_no: string
    installation_info: string
  }): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/jt808/command', {
        terminal_no: data.terminal_no,
        command_type: 'text_message',
        parameters: {
          text: data.installation_info,
          flags: 0,
        },
      })
    } catch (error) {
      logger.error('下发安装配置失败:', error)
      throw error
    }
  },

  sendTextMessage: async (data: { target: string; message: string }): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/devices/terminal/led', {
        vehicle_ids: [data.target],
        content: data.message,
      })
    } catch (error) {
      logger.error('发送文本消息失败:', error)
      throw error
    }
  },

  setParameters: async (data: { target: string }): Promise<unknown> => {
    try {
      return await api.post<unknown>('/api/devices/terminal/params', {
        vehicle_ids: [data.target],
        heartbeat_interval: 60,
        location_interval: 30,
        tcp_timeout: 300,
      })
    } catch (error) {
      logger.error('设置参数失败:', error)
      throw error
    }
  },

  /**
   * 查询录像列表（GET /api/hls/recordings）
   * 后端按 stream_id 精确过滤（可选），时间参数要求 RFC3339 格式
   */
  getRecordings: async (params?: {
    stream_id?: string
    start_time?: string
    end_time?: string
    limit?: number
  }): Promise<RecordingsResponse> => {
    try {
      return await api.get<RecordingsResponse>('/api/hls/recordings', { params })
    } catch (error) {
      logger.error('获取录像列表失败:', error)
      throw error
    }
  },

  /** 启动历史回放 HLS 流（POST /api/hls/history/start），返回 playlist_url */
  startHistoryPlayback: async (data: {
    recording_id: string
    start_time?: string
    end_time?: string
  }): Promise<HistoryPlaybackResponse> => {
    try {
      return await api.post<HistoryPlaybackResponse>('/api/hls/history/start', data)
    } catch (error) {
      logger.error('启动历史回放失败:', error)
      throw error
    }
  },

  /** 停止历史回放（POST /api/hls/history/stop/{stream_id}） */
  stopHistoryPlayback: async (streamId: string): Promise<HistoryPlaybackStopResponse> => {
    try {
      return await api.post<HistoryPlaybackStopResponse>(`/api/hls/history/stop/${streamId}`)
    } catch (error) {
      logger.error('停止历史回放失败:', error)
      throw error
    }
  },
}

export const trackingApi = {
  getTrackData: async (params?: Record<string, string | number | boolean>): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/tracking/track-data', { params })
    } catch (error) {
      logger.error('获取轨迹数据失败:', error)
      throw error
    }
  },

  getPlayback: async (params?: Record<string, string | number | boolean>): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/tracking/playback', { params })
    } catch (error) {
      logger.error('获取轨迹回放数据失败:', error)
      throw error
    }
  },

  getGpsRealtime: async (params?: Record<string, string | number | boolean>): Promise<unknown> => {
    try {
      return await api.get<unknown>('/api/gps/realtime', { params })
    } catch (error) {
      logger.error('获取GPS实时位置失败:', error)
      throw error
    }
  },
}

export const getDispatchDevices = async (): Promise<unknown[]> => {
  return dispatchApi.getDevices()
}

export const sendDispatchCommand = async (data: DispatchCommand): Promise<unknown> => {
  return dispatchApi.sendCommand(data)
}

export default api
