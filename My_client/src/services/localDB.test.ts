import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import {
  isElectron,
  localVehicleService,
  localWeighingService,
  localSyncService,
  getDbInfo,
  getAppVersion,
  getElectronVersion,
} from './localDB'

// 类型定义
interface MockElectronAPI {
  getLocalVehicles?: () => Promise<unknown>
  saveLocalVehicle?: (vehicle: unknown) => Promise<unknown>
  deleteLocalVehicle?: (vehicleId: number) => Promise<unknown>
  getLocalWeighingData?: (limit?: number) => Promise<unknown>
  getUnsyncedData?: () => Promise<unknown>
  markAsSynced?: (data: unknown) => Promise<unknown>
  logSync?: (log: unknown) => Promise<unknown>
  getDbInfo?: () => Promise<unknown>
  getAppVersion?: () => Promise<string>
  getElectronVersion?: () => Promise<string>
  on?: (channel: string, callback: (...args: unknown[]) => void) => void
  removeListener?: (channel: string, callback: (...args: unknown[]) => void) => void
}

// 类型断言函数
function getMockWindow() {
  return window as unknown as { electronAPI?: MockElectronAPI }
}

describe('localDB services', () => {
  beforeEach(() => {
    // 在每个测试前删除electronAPI，确保测试环境干净
    const mockWindow = getMockWindow()
    delete mockWindow.electronAPI
  })

  afterEach(() => {
    // 清理所有模拟
    vi.restoreAllMocks()
  })

  describe('isElectron', () => {
    it('should return false when not in Electron environment', () => {
      // 确保window.electronAPI未定义
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      expect(isElectron()).toBe(false)
    })

    it('should return true when in Electron environment', () => {
      // 模拟Electron环境
      const mockWindow = getMockWindow()
      mockWindow.electronAPI = {
        getLocalVehicles: vi.fn(),
      }
      expect(isElectron()).toBe(true)
    })
  })

  describe('localVehicleService', () => {
    it('should return empty array when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await localVehicleService.getAll()
      expect(result).toEqual([])
    })

    it('should call electronAPI.getLocalVehicles when in Electron environment', async () => {
      // 模拟Electron环境
      const mockVehicles = [{ vehicle_id: 1, vehicle_name: 'Test Vehicle' }]
      const mockWindow = getMockWindow()
      mockWindow.electronAPI = {
        getLocalVehicles: vi.fn().mockResolvedValue(mockVehicles),
      }

      const result = await localVehicleService.getAll()
      expect(mockWindow.electronAPI.getLocalVehicles).toHaveBeenCalled()
      expect(result).toEqual(mockVehicles)
    })

    it('should call electronAPI.saveLocalVehicle when in Electron environment', async () => {
      // mock 数据必须与 @/types 的 Vehicle 契约对齐（save 入参类型）
      const mockVehicle = {
        vehicle_id: 1,
        vehicle_name: 'Test Vehicle',
        license_plate: '浙A12345',
        vehicle_type: 'truck',
        vehicle_color: 'white',
        vehicle_brand: 'TestBrand',
        vehicle_model: 'TestModel',
        engine_no: '456',
        frame_no: '123',
        register_date: '2026-01-01',
        inspection_date: '2026-01-01',
        insurance_date: '2026-06-01',
        seating_capacity: 2,
        load_capacity: 1000,
        vehicle_length: 6,
        vehicle_width: 2,
        vehicle_height: 2.5,
        video_channel_count: 4,
        group_id: 0,
        operation_status: 1,
        is_synced: false,
        last_gps_time: null,
        online_status: 'offline' as const,
        status: 1,
        create_time: '2026-01-01 00:00:00',
        create_user_id: 1,
      }
      const mockResult = { success: true }

      const mockWindow = getMockWindow()
      mockWindow.electronAPI = {
        saveLocalVehicle: vi.fn().mockResolvedValue(mockResult),
      }

      const result = await localVehicleService.save(mockVehicle)
      expect(mockWindow.electronAPI.saveLocalVehicle).toHaveBeenCalledWith(mockVehicle)
      expect(result).toEqual(mockResult)
    })

    it('should call electronAPI.deleteLocalVehicle when in Electron environment', async () => {
      const mockResult = { success: true }

      const mockWindow = getMockWindow()
      mockWindow.electronAPI = {
        deleteLocalVehicle: vi.fn().mockResolvedValue(mockResult),
      }

      const result = await localVehicleService.delete(1)
      expect(mockWindow.electronAPI.deleteLocalVehicle).toHaveBeenCalledWith(1)
      expect(result).toEqual(mockResult)
    })
  })

  describe('localWeighingService', () => {
    it('should return empty array when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await localWeighingService.getAll()
      expect(result).toEqual([])
    })

    it('should call electronAPI.getLocalWeighingData when in Electron environment', async () => {
      const mockWeighingData = [{ id: 1, vehicle_id: 1, weighing_time: '2023-01-01' }]

      const mockWindow = getMockWindow()
      mockWindow.electronAPI = {
        getLocalWeighingData: vi.fn().mockResolvedValue(mockWeighingData),
      }

      const result = await localWeighingService.getAll(50)
      expect(mockWindow.electronAPI.getLocalWeighingData).toHaveBeenCalledWith(50)
      expect(result).toEqual(mockWeighingData)
    })
  })

  describe('localSyncService', () => {
    it('should return default values when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await localSyncService.getUnsynced()
      expect(result).toEqual({ vehicles: [], weighingData: [] })
    })
  })

  describe('getDbInfo', () => {
    it('should return default values when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await getDbInfo()
      expect(result).toEqual({ path: 'unknown', vehicleCount: 0, weighingCount: 0 })
    })
  })

  describe('version functions', () => {
    it('should return default app version when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await getAppVersion()
      expect(result).toBe('1.0.0')
    })

    it('should return default electron version when not in Electron environment', async () => {
      const mockWindow = getMockWindow()
      delete mockWindow.electronAPI
      const result = await getElectronVersion()
      expect(result).toBe('unknown')
    })
  })
})
