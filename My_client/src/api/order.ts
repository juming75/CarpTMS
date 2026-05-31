import { api } from './config';
import type { ApiResponse, Order } from '@/types';

export const orderApi = {
  getAll: async (params?: Record<string, string | number | boolean>) => {
    try {
      return await api.get<ApiResponse<{ list: Order[]; total: number; page: number; page_size: number }>>(
        '/api/orders',
        { params }
      );
    } catch (error) {
      console.error('获取订单列表失败:', error);
      throw error;
    }
  },

  getById: async (id: number) => {
    try {
      return await api.get<ApiResponse<Order>>(`/api/orders/${id}`);
    } catch (error) {
      console.error(`获取订单 ${id} 失败:`, error);
      throw error;
    }
  },

  create: async (data: Omit<Order, 'order_id'>) => {
    try {
      return await api.post<ApiResponse<Order>>('/api/orders', data);
    } catch (error) {
      console.error('创建订单失败:', error);
      throw error;
    }
  },

  update: async (id: number, data: Partial<Order>) => {
    try {
      return await api.put<ApiResponse<Order>>(`/api/orders/${id}`, data);
    } catch (error) {
      console.error(`更新订单 ${id} 失败:`, error);
      throw error;
    }
  },

  delete: async (id: number) => {
    try {
      return await api.delete<ApiResponse<void>>(`/api/orders/${id}`);
    } catch (error) {
      console.error(`删除订单 ${id} 失败:`, error);
      throw error;
    }
  },

  createOrderItem: async (orderId: number, itemData: Record<string, unknown>) => {
    try {
      return await api.post<ApiResponse<unknown>>(`/api/orders/${orderId}/items`, itemData);
    } catch (error) {
      console.error(`创建订单 ${orderId} 明细失败:`, error);
      throw error;
    }
  },

  updateOrderItem: async (itemId: number, itemData: Record<string, unknown>) => {
    try {
      return await api.put<ApiResponse<unknown>>(`/api/orders/items/${itemId}`, itemData);
    } catch (error) {
      console.error(`更新订单明细 ${itemId} 失败:`, error);
      throw error;
    }
  },

  deleteOrderItem: async (itemId: number) => {
    try {
      return await api.delete<ApiResponse<void>>(`/api/orders/items/${itemId}`);
    } catch (error) {
      console.error(`删除订单明细 ${itemId} 失败:`, error);
      throw error;
    }
  },

  createLogisticsTrack: async (orderId: number, trackData: Record<string, unknown>) => {
    try {
      return await api.post<ApiResponse<unknown>>(`/api/orders/${orderId}/tracks`, trackData);
    } catch (error) {
      console.error(`创建订单 ${orderId} 物流跟踪失败:`, error);
      throw error;
    }
  },

  updateLogisticsTrack: async (trackId: number, trackData: Record<string, unknown>) => {
    try {
      return await api.put<ApiResponse<unknown>>(`/api/orders/tracks/${trackId}`, trackData);
    } catch (error) {
      console.error(`更新物流跟踪 ${trackId} 失败:`, error);
      throw error;
    }
  },

  deleteLogisticsTrack: async (trackId: number) => {
    try {
      return await api.delete<ApiResponse<void>>(`/api/orders/tracks/${trackId}`);
    } catch (error) {
      console.error(`删除物流跟踪 ${trackId} 失败:`, error);
      throw error;
    }
  },

  batchCreateTracks: async (orderId: number, tracksData: Record<string, unknown>[]) => {
    try {
      return await api.post<ApiResponse<unknown>>(`/api/orders/${orderId}/tracks/batch`, { tracks: tracksData });
    } catch (error) {
      console.error(`批量创建订单 ${orderId} 物流跟踪失败:`, error);
      throw error;
    }
  },

  getVehicleTracks: async (params?: Record<string, string | number | boolean>) => {
    try {
      return await api.get<ApiResponse<unknown>>('/api/orders/vehicle-tracks', { params });
    } catch (error) {
      console.error('获取车辆跟踪信息失败:', error);
      throw error;
    }
  },
};


