/**
 * CarpTMS TypeScript SDK 入口
 *
 * 导出客户端、实时追踪器及所有类型定义。
 */

export { CarpTMSClient, CarpTMSError } from './client';
export { RealtimeTracker } from './realtime';
export type {
  PositionCallback,
  AlarmCallback,
  GenericCallback,
} from './realtime';
export type {
  PaginationParams,
  PaginatedResponse,
  ApiResponseEnvelope,
  AuthUser,
  AuthResponse,
  Vehicle,
  UpdateVehicleRequest,
  Location,
  StreamUrl,
  Jt808Command,
  CommandResponse,
  TrajectoryPoint,
  TrajectoryResult,
  RealtimePosition,
  RealtimeAlarm,
} from './types';
