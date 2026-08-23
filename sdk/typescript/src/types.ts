/**
 * CarpTMS SDK 类型定义
 *
 * 与后端 My_server 的领域实体 / API 响应对齐。
 */

/** 分页查询参数 */
export interface PaginationParams {
  /** 页码，从 1 开始 */
  page?: number;
  /** 每页数量 */
  page_size?: number;
  /** 车辆名称（模糊匹配） */
  vehicle_name?: string;
  /** 车牌号（模糊匹配） */
  license_plate?: string;
  /** 车辆类型 */
  vehicle_type?: string;
  /** 状态 */
  status?: number;
}

/** 分页响应（与后端 schemas::PagedResponse 对齐，使用 list 字段） */
export interface PaginatedResponse<T> {
  list: T[];
  total: number;
  page: number;
  page_size: number;
  pages: number;
}

/** 统一响应信封（后端 ApiResponse：{ code, message, data }） */
export interface ApiResponseEnvelope<T> {
  code: number;
  message: string;
  data: T;
}

/** 登录用户信息 */
export interface AuthUser {
  id: number;
  username: string;
  role: string;
}

/** 登录响应 */
export interface AuthResponse {
  access_token: string;
  refresh_token: string;
  /** 是否需要修改密码（首次登录或密码过期） */
  password_required: boolean;
  user: AuthUser;
}

/** 车辆实体（与后端 domain::entities::vehicle::Vehicle 对齐） */
export interface Vehicle {
  vehicle_id: number;
  vehicle_name: string;
  license_plate: string;
  vehicle_type: string;
  vehicle_color: string;
  plate_color?: string;
  fuel_type?: string;
  vehicle_brand: string;
  vehicle_model: string;
  engine_no?: string;
  frame_no?: string;
  register_date: string;
  inspection_date: string;
  insurance_date: string;
  seating_capacity: number;
  load_capacity: number;
  vehicle_length: number;
  vehicle_width: number;
  vehicle_height: number;
  terminal_no?: string;
  terminal_type?: string;
  communication_type?: string;
  sim_card_no?: string;
  protocol_version?: string;
  group_id: number;
  operation_status: number;
  operation_route?: string;
  operation_area?: string;
  operation_company?: string;
  driver_name?: string;
  driver_phone?: string;
  driver_license_no?: string;
  video_channel_count: number;
  enabled_channels?: string;
  remark?: string;
  last_gps_time?: string;
  status: number;
  create_time: string;
  update_time?: string;
  /** 终端绑定数量（列表查询时填充） */
  terminal_count?: number;
  /** 主终端编号（列表查询时填充） */
  primary_terminal_no?: string;
  /** 在线状态：online / offline */
  online_status?: string;
  is_simulation: boolean;
  mileage?: number;
  is_active: boolean;
}

/** 车辆更新请求（所有字段可选，对应后端 VehicleUpdate） */
export interface UpdateVehicleRequest {
  vehicle_name?: string;
  license_plate?: string;
  vehicle_type?: string;
  vehicle_color?: string;
  plate_color?: string;
  fuel_type?: string;
  vehicle_brand?: string;
  vehicle_model?: string;
  engine_no?: string;
  frame_no?: string;
  terminal_no?: string;
  terminal_type?: string;
  communication_type?: string;
  sim_card_no?: string;
  group_id?: number;
  operation_status?: number;
  operation_route?: string;
  operation_area?: string;
  operation_company?: string;
  driver_name?: string;
  driver_phone?: string;
  driver_license_no?: string;
  video_channel_count?: number;
  enabled_channels?: string;
  remark?: string;
  status?: number;
}

/** 实时位置信息 */
export interface Location {
  vehicle_id: number;
  terminal_no?: string;
  latitude: number;
  longitude: number;
  /** 速度（km/h） */
  speed?: number;
  /** 方向（度，0-359） */
  direction?: number;
  /** 海拔（米） */
  altitude?: number;
  /** GPS 上报时间（ISO 8601） */
  gps_time?: string;
  /** 在线状态 */
  online_status?: string;
  /** 地址（逆地理编码，可选） */
  address?: string;
}

/** 视频流地址 */
export interface StreamUrl {
  /** 流 ID */
  stream_id: string;
  /** 播放地址（HLS / FLV / WebRTC） */
  url: string;
  /** 流类型 */
  stream_type?: string;
  /** 视频编码 */
  video_codec?: string;
  /** 通道 ID */
  channel_id?: number;
  terminal_no?: string;
}

/** JT808 指令（与后端 /api/jt808/command 请求体对齐） */
export interface Jt808Command {
  /** 终端手机号 */
  terminal_no: string;
  /**
   * 命令类型：支持字符串（position_query / text_message / param_set /
   * query_params / take_photo / video_stream / voice_call）或数字（0x8201 等）
   */
  command_type: string | number;
  /** 命令参数 */
  parameters?: Record<string, unknown>;
}

/** 指令响应 */
export interface CommandResponse {
  /** 是否成功 */
  success: boolean;
  /** 指令流水号 */
  flow_no?: number;
  /** JT808 消息 ID */
  cmd_id?: number;
  /** 终端手机号 */
  terminal_no?: string;
  /** 提示消息 */
  message?: string;
}

/** 轨迹点（与后端 infrastructure::cache::TrajectoryPoint 对齐） */
export interface TrajectoryPoint {
  terminal_no: string;
  latitude: number;
  longitude: number;
  altitude?: number;
  speed?: number;
  direction?: number;
  /** 时间戳（ISO 8601） */
  timestamp: string;
  address?: string;
  /** 是否停车点 */
  is_parking: boolean;
  /** 停车时长（秒） */
  parking_duration?: number;
}

/** 轨迹查询结果（与后端 TrajectoryResult 对齐） */
export interface TrajectoryResult {
  terminal_no: string;
  trajectory_type: string;
  start_time: string;
  end_time: string;
  total_distance: number;
  total_duration: number;
  points_count: number;
  points: TrajectoryPoint[];
}

/** WebSocket 实时位置消息 */
export interface RealtimePosition {
  terminal_no: string;
  latitude: number;
  longitude: number;
  speed?: number;
  direction?: number;
  gps_time?: string;
  online_status?: string;
}

/** WebSocket 实时报警消息 */
export interface RealtimeAlarm {
  terminal_no: string;
  alarm_type: string;
  alarm_time: string;
  latitude?: number;
  longitude?: number;
  description?: string;
  level?: string;
}
