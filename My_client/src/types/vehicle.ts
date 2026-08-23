// 车辆相关类型定义
// 注意：所有字段采用 snake_case 以匹配后端 API 实际响应格式

// 车辆状态
export type VehicleStatus = 1 | 0

// 车辆查询表单
export interface VehicleQueryForm {
  vehicle_name?: string
  license_plate?: string
  vehicle_type?: string
  status?: number
}

// 车辆详情（与后端 domain::entities::vehicle::Vehicle 对齐）
export interface Vehicle {
  vehicle_id: number
  vehicle_name: string
  license_plate: string
  vehicle_type: string
  vehicle_color: string
  vehicle_brand: string
  vehicle_model: string
  engine_no: string
  frame_no: string
  register_date: string
  inspection_date: string
  insurance_date: string
  seating_capacity: number
  load_capacity: number
  vehicle_length: number
  vehicle_width: number
  vehicle_height: number
  terminal_no?: string
  terminal_type?: string
  communication_type?: string
  sim_card_no?: string
  install_date?: string
  install_address?: string
  install_technician?: string
  own_no?: string
  own_name?: string
  own_phone?: string
  contact1_phone?: string
  contact2_name?: string
  own_id_card?: string
  own_address?: string
  own_email?: string
  group_id: number
  operation_status: number
  terminals?: VehicleTerminal[] // 该车辆绑定的终端列表
  terminal_count?: number // 终端数量（列表展示用）
  primary_terminal_no?: string // 主终端编号（列表展示用）
  operation_route?: string
  operation_area?: string
  operation_company?: string
  service_start_time?: string
  service_end_time?: string
  secondary_maintenance_time?: string
  approved_total_weight?: number
  manufacturer_code?: string
  custom_no?: string
  service_password?: string
  correction_factor?: number
  driver_name?: string
  driver_phone?: string
  driver_license_no?: string
  purchase_price?: number
  annual_fee?: number
  insurance_fee?: number
  remark?: string
  is_synced: boolean
  last_gps_time: string | null
  online_status: 'online' | 'offline' | 'moving' | 'stopped'
  // 视频通道信息
  video_channel_count: number
  enabled_channels?: string
  // 中控配置
  installation_info?: string
  // 实时GPS数据（来自 vehicle_locations JOIN，后端 VehicleResponse 填充）
  speed?: number
  latitude?: number
  longitude?: number
  gps_timestamp?: string
  status: number
  create_time: string
  update_time?: string
  create_user_id: number
  update_user_id?: number
  [key: string]: unknown
}

// 车辆表单（创建/更新用，所有字段可选）
export interface VehicleForm {
  vehicle_name?: string
  license_plate?: string
  vehicle_type?: string
  vehicle_color?: string
  plate_color?: string
  fuel_type?: string
  vehicle_brand?: string
  vehicle_model?: string
  engine_no?: string
  frame_no?: string
  register_date?: string
  inspection_date?: string
  insurance_date?: string
  seating_capacity?: number
  load_capacity?: number
  vehicle_length?: number
  vehicle_width?: number
  vehicle_height?: number
  terminal_no?: string
  terminal_type?: string
  communication_type?: string
  sim_card_no?: string
  install_date?: string
  install_address?: string
  install_technician?: string
  own_no?: string
  own_name?: string
  own_gender?: string
  own_phone?: string
  own_id_card?: string
  own_address?: string
  own_email?: string
  contact1_phone?: string
  contact2_name?: string
  contact2_phone?: string
  work_unit?: string
  group_id?: number
  operation_status?: number
  operation_route?: string
  operation_area?: string
  operation_company?: string
  service_start_time?: string
  service_end_time?: string
  secondary_maintenance_time?: string
  approved_total_weight?: number
  manufacturer_code?: string
  custom_no?: string
  service_password?: string
  correction_factor?: number
  driver_name?: string
  driver_phone?: string
  driver_license_no?: string
  purchase_price?: number
  annual_fee?: number
  insurance_fee?: number
  service_fee?: number
  remark?: string
  status?: number
  create_user_id?: number
  // 视频通道信息
  video_channel_count?: number
  enabled_channels?: string
  // 中控配置
  installation_info?: string
}

// 车辆API响应（与后端 ApiResponse<Vehicle> 对齐）
export interface VehicleResponse {
  code: number
  message: string
  data?: Vehicle
}

// 车辆列表API响应（与后端 PagedResponse<Vehicle> 对齐）
export interface VehicleListResponse {
  list: Vehicle[]
  total: number
  page: number
  page_size: number
  pages: number
}

// ============== 车辆终端（一车多终端）=============
export interface VehicleTerminal {
  id: number
  vehicle_id: number
  terminal_no: string
  vendor_code?: string // 厂商代码
  terminal_type?: string // 终端类型
  communication_type?: string // 通信方式
  sim_card_no?: string // SIM卡号
  protocol_version?: string // 协议版本
  install_position?: string // 安装位置：车头/挂车
  is_primary: boolean // 是否主终端
  status: number // 状态 1=启用 0=停用
  install_date?: string
  install_address?: string
  install_technician?: string
  remark?: string
  create_time: string
  update_time?: string
}

export interface TerminalCreate {
  terminal_no: string
  vendor_code?: string
  terminal_type?: string
  communication_type?: string
  sim_card_no?: string
  protocol_version?: string
  install_position?: string
  is_primary?: boolean
  install_date?: string
  install_address?: string
  install_technician?: string
  remark?: string
}

export interface TerminalUpdate {
  terminal_no?: string
  vendor_code?: string
  terminal_type?: string
  communication_type?: string
  sim_card_no?: string
  protocol_version?: string
  install_position?: string
  is_primary?: boolean
  status?: number
  install_date?: string
  install_address?: string
  install_technician?: string
  remark?: string
}
