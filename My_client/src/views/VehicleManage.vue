<template>
  <div class="vehicle-manage">
    <el-card>
      <!-- 工具栏 -->
      <div class="toolbar">
        <el-input
          v-model="searchKeyword"
          placeholder="搜索车辆"
          clearable
          style="width: 200px"
          @input="handleSearch"
        >
          <template #prefix>
            <el-icon><Search /></el-icon>
          </template>
        </el-input>
        <el-button type="primary" @click="handleAdd">
          <el-icon><Plus /></el-icon>
          添加车辆
        </el-button>
        <el-button type="danger" :disabled="selectedIds.length === 0" @click="handleBatchDelete">
          <el-icon><Delete /></el-icon>
          批量删除
        </el-button>
        <div style="flex: 1"></div>
        <el-button @click="handleRefresh">
          <el-icon><Refresh /></el-icon>
          刷新
        </el-button>
        <el-button type="success" :loading="syncing" @click="handleSync">
          <el-icon><Upload /></el-icon>
          同步数据
        </el-button>
      </div>

      <!-- 视图切换标签 -->
      <div class="view-tabs">
        <el-tabs v-model="activeView" @tab-change="handleViewChange">
          <el-tab-pane label="列表视图" name="list">
            <div v-loading="loading" class="table-container">
              <VirtualTable
                :data="vehicleList"
                :columns="columns"
                :height="500"
                :row-height="48"
                :row-key="'vehicle_id'"
                :show-pagination="false"
                @row-click="handleRowClick"
              >
                <template #column-selection="{ row }">
                  <el-checkbox
                    :checked="selectedIds.includes(row.vehicle_id as number)"
                    @change="(e: Event) => handleRowSelection(row, e)"
                  />
                </template>
                <template #column-sync_status="{ row }">
                  <el-tag
                    :type="
                      row.online_status === 'moving' ||
                      row.online_status === 'stopped' ||
                      row.online_status === 'online'
                        ? 'success'
                        : 'warning'
                    "
                    size="small"
                  >
                    {{
                      row.online_status === 'moving'
                        ? '行驶中'
                        : row.online_status === 'stopped'
                          ? '在线(停车)'
                          : row.online_status === 'online'
                            ? '在线'
                            : '离线'
                    }}
                  </el-tag>
                </template>
                <template #column-terminal_info="{ row }">
                  <div
                    v-if="row.terminal_count && row.terminal_count > 0"
                    class="terminal-info-cell"
                  >
                    <el-tag v-if="row.primary_terminal_no" type="danger" size="small">
                      主{{ row.primary_terminal_no.slice(-8) }}
                    </el-tag>
                    <el-tag v-if="row.terminal_count > 1" type="info" size="small">
                      +{{ row.terminal_count - 1 }}
                    </el-tag>
                  </div>
                  <span v-else style="color: #c0c4cc">未绑定</span>
                </template>
                <template #column-actions="{ row }">
                  <el-button size="small" @click="handleEdit(row)">编辑</el-button>
                  <el-button size="small" type="danger" @click="handleDelete(row)">删除</el-button>
                </template>
              </VirtualTable>
            </div>
            <div class="pagination">
              <el-pagination
                v-model:current-page="currentPage"
                v-model:page-size="pageSize"
                :total="total"
                :page-sizes="[10, 20, 50, 100]"
                layout="total, sizes, prev, pager, next, jumper"
                @current-change="handlePageChange"
                @size-change="handleSizeChange"
              />
            </div>
          </el-tab-pane>
          <el-tab-pane label="地图视图" name="map">
            <div class="map-view-container">
              <div ref="mapRef" class="map-view"></div>
              <div class="map-legend">
                <div class="legend-item">
                  <span class="legend-dot online"></span>
                  <span>在线</span>
                </div>
                <div class="legend-item">
                  <span class="legend-dot offline"></span>
                  <span>离线</span>
                </div>
                <div class="legend-item">
                  <span class="legend-dot moving"></span>
                  <span>行驶中</span>
                </div>
              </div>
              <div v-if="selectedVehicleOnMap" class="vehicle-popup">
                <div class="popup-title">{{ selectedVehicleOnMap.license_plate }}</div>
                <div class="popup-row">
                  状态:
                  <span :class="selectedVehicleOnMap.status">
                    {{ selectedVehicleOnMap.status_text }}
                  </span>
                </div>
                <div class="popup-row">速度: {{ selectedVehicleOnMap.speed || 0 }} km/h</div>
                <div class="popup-row">方向: {{ selectedVehicleOnMap.direction || '静止' }}</div>
                <div class="popup-row">
                  纬度: {{ selectedVehicleOnMap.latitude?.toFixed(6) || '-' }}
                </div>
                <div class="popup-row">
                  经度: {{ selectedVehicleOnMap.longitude?.toFixed(6) || '-' }}
                </div>
                <div class="popup-close" @click="selectedVehicleOnMap = null">✕</div>
              </div>
            </div>
          </el-tab-pane>
        </el-tabs>
      </div>
    </el-card>

    <!-- 添加/编辑对话框 -->
    <el-dialog
      v-model="dialogVisible"
      :title="dialogTitle"
      width="900px"
      @close="handleDialogClose"
    >
      <el-form
        ref="formRef"
        :model="formData"
        :rules="formRules"
        label-width="120px"
        size="default"
      >
        <el-tabs v-model="activeTab" type="card">
          <!-- 基本资料（*必填） -->
          <el-tab-pane label="基本资料（*必填）" name="basic">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-form-item label="车辆名称" prop="vehicle_name">
                  <el-input v-model="formData.vehicle_name" placeholder="请输入车辆名称（选填）" />
                </el-form-item>
                <el-form-item label="车牌号码" prop="license_plate" required>
                  <el-input v-model="formData.license_plate" placeholder="请输入车牌号码" />
                </el-form-item>
                <el-form-item label="车辆类型" prop="vehicle_type" required>
                  <el-input v-model="formData.vehicle_type" placeholder="请输入车辆类型" />
                </el-form-item>
                <el-form-item label="车辆颜色" prop="vehicle_color">
                  <el-input v-model="formData.vehicle_color" placeholder="请输入车辆颜色" />
                </el-form-item>
                <el-form-item label="车牌颜色" prop="plate_color">
                  <el-select
                    v-model="formData.plate_color"
                    placeholder="请选择车牌颜色"
                    style="width: 100%"
                  >
                    <el-option label="蓝" :value="'蓝'" />
                    <el-option label="黄" :value="'黄'" />
                    <el-option label="绿" :value="'绿'" />
                    <el-option label="白" :value="'白'" />
                    <el-option label="黑" :value="'黑'" />
                    <el-option label="其他" :value="'其他'" />
                  </el-select>
                </el-form-item>
                <el-form-item label="动力类型" prop="fuel_type">
                  <el-select
                    v-model="formData.fuel_type"
                    placeholder="请选择动力类型"
                    style="width: 100%"
                  >
                    <el-option label="汽油" :value="'汽油'" />
                    <el-option label="柴油" :value="'柴油'" />
                    <el-option label="电动" :value="'电动'" />
                    <el-option label="混合动力" :value="'混合动力'" />
                    <el-option label="CNG" :value="'CNG'" />
                    <el-option label="LNG" :value="'LNG'" />
                  </el-select>
                </el-form-item>
                <el-form-item label="车辆品牌" prop="vehicle_brand">
                  <el-input v-model="formData.vehicle_brand" placeholder="请输入车辆品牌" />
                </el-form-item>
                <el-form-item label="车辆型号" prop="vehicle_model">
                  <el-input v-model="formData.vehicle_model" placeholder="请输入车辆型号" />
                </el-form-item>
                <el-form-item label="发动机号" prop="engine_no">
                  <el-input v-model="formData.engine_no" placeholder="请输入发动机号" />
                </el-form-item>
                <el-form-item label="车架编号" prop="frame_no">
                  <el-input v-model="formData.frame_no" placeholder="请输入车架编号" />
                </el-form-item>
              </el-col>
              <el-col :span="12">
                <el-form-item label="注册日期" prop="register_date">
                  <el-date-picker
                    v-model="formData.register_date"
                    type="datetime"
                    placeholder="选择注册日期"
                    style="width: 100%"
                  />
                </el-form-item>
                <el-form-item label="年检日期" prop="inspection_date">
                  <el-date-picker
                    v-model="formData.inspection_date"
                    type="datetime"
                    placeholder="选择年检日期"
                    style="width: 100%"
                  />
                </el-form-item>
                <el-form-item label="保险日期" prop="insurance_date">
                  <el-date-picker
                    v-model="formData.insurance_date"
                    type="datetime"
                    placeholder="选择保险日期"
                    style="width: 100%"
                  />
                </el-form-item>
                <el-form-item label="座位数" prop="seating_capacity">
                  <el-input v-model.number="formData.seating_capacity" placeholder="请输入座位数" />
                </el-form-item>
                <el-form-item label="载重（吨）" prop="load_capacity">
                  <el-input v-model.number="formData.load_capacity" placeholder="请输入载重" />
                </el-form-item>
                <el-form-item label="车长（米）" prop="vehicle_length">
                  <el-input v-model.number="formData.vehicle_length" placeholder="请输入车长" />
                </el-form-item>
                <el-form-item label="车宽（米）" prop="vehicle_width">
                  <el-input v-model.number="formData.vehicle_width" placeholder="请输入车宽" />
                </el-form-item>
                <el-form-item label="车高（米）" prop="vehicle_height">
                  <el-input v-model.number="formData.vehicle_height" placeholder="请输入车高" />
                </el-form-item>
              </el-col>
            </el-row>
          </el-tab-pane>

          <!-- 终端信息（支持一车多终端，仅编辑已有车辆时可用） -->
          <el-tab-pane label="终端信息" name="terminal" :disabled="!formData.vehicle_id">
            <div class="terminal-section">
              <div class="terminal-header">
                <span style="font-weight: bold; color: #409eff">
                  已绑定终端 ({{ terminalList.length }}/2)
                </span>
                <el-button
                  type="primary"
                  size="small"
                  :disabled="terminalList.length >= 2 || !formData.vehicle_id"
                  @click="handleAddTerminal"
                >
                  <el-icon><Plus /></el-icon>
                  添加终端
                </el-button>
              </div>

              <el-table
                v-if="terminalList.length > 0"
                :data="terminalList"
                border
                size="small"
                style="width: 100%; margin-top: 10px"
              >
                <el-table-column prop="terminal_no" label="终端手机号" width="150" />
                <el-table-column prop="install_position" label="安装位置" width="100">
                  <template #default="{ row }">
                    <el-tag
                      :type="row.install_position === '车头' ? 'primary' : 'success'"
                      size="small"
                    >
                      {{ row.install_position || '车头' }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column prop="is_primary" label="主终端" width="80" align="center">
                  <template #default="{ row }">
                    <el-tag :type="row.is_primary ? 'danger' : 'info'" size="small">
                      {{ row.is_primary ? '是' : '否' }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column prop="terminal_type" label="终端类型" width="140" />
                <el-table-column prop="sim_card_no" label="SIM卡号" width="140" />
                <el-table-column prop="protocol_version" label="协议版本" width="130" />
                <el-table-column prop="status" label="状态" width="80" align="center">
                  <template #default="{ row }">
                    <el-tag :type="row.status === 1 ? 'success' : 'danger'" size="small">
                      {{ row.status === 1 ? '启用' : '停用' }}
                    </el-tag>
                  </template>
                </el-table-column>
                <el-table-column label="操作" width="200" fixed="right">
                  <template #default="{ row }">
                    <el-button size="small" type="primary" @click="handleEditTerminal(row)">
                      编辑
                    </el-button>
                    <el-button
                      size="small"
                      type="warning"
                      :disabled="row.is_primary"
                      @click="handleSetPrimary(row)"
                    >
                      主终端
                    </el-button>
                    <el-button size="small" type="danger" @click="handleDeleteTerminal(row)">
                      删除
                    </el-button>
                  </template>
                </el-table-column>
              </el-table>

              <el-empty
                v-if="terminalList.length === 0 && !terminalDialogVisible"
                description="暂未绑定终端，请点击上方按钮添加"
              />
            </div>
          </el-tab-pane>

          <!-- 车主信息 -->
          <el-tab-pane label="车主信息" name="owner">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-form-item label="车主名称" prop="own_name">
                  <el-input v-model="formData.own_name" placeholder="请输入车主名称" />
                </el-form-item>
                <el-form-item label="车主性别" prop="own_gender">
                  <el-select
                    v-model="formData.own_gender"
                    placeholder="请选择车主性别"
                    style="width: 100%"
                  >
                    <el-option label="先生" :value="'先生'" />
                    <el-option label="女士" :value="'女士'" />
                  </el-select>
                </el-form-item>
                <el-form-item label="联系电话" prop="own_phone">
                  <el-input v-model="formData.own_phone" placeholder="请输入联系电话" />
                </el-form-item>
                <el-form-item label="联系人2电话" prop="contact2_phone">
                  <el-input v-model="formData.contact2_phone" placeholder="请输入联系人2电话" />
                </el-form-item>
                <el-form-item label="证件号码" prop="own_id_card">
                  <el-input v-model="formData.own_id_card" placeholder="请输入证件号码" />
                </el-form-item>
                <el-form-item label="工作单位" prop="work_unit">
                  <el-input v-model="formData.work_unit" placeholder="请输入工作单位" />
                </el-form-item>
              </el-col>
              <el-col :span="12">
                <el-form-item label="联系地址" prop="own_address">
                  <el-input
                    v-model="formData.own_address"
                    placeholder="请输入联系地址"
                    type="textarea"
                    rows="3"
                  />
                </el-form-item>
                <el-form-item label="电子邮箱" prop="own_email">
                  <el-input v-model="formData.own_email" placeholder="请输入电子邮箱" />
                </el-form-item>
              </el-col>
            </el-row>
          </el-tab-pane>

          <!-- 运营信息 -->
          <el-tab-pane label="运营信息" name="operation">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-form-item label="隶属车队" prop="group_id" required>
                  <el-select
                    v-model="formData.group_id"
                    placeholder="请选择隶属车队"
                    style="width: 100%"
                  >
                    <el-option label="默认车组" :value="1" />
                    <el-option label="中川油" :value="2" />
                  </el-select>
                </el-form-item>
                <el-form-item label="运营状态" prop="operation_status">
                  <el-select
                    v-model="formData.operation_status"
                    placeholder="请选择运营状态"
                    style="width: 100%"
                  >
                    <el-option label="正常" :value="1" />
                    <el-option label="停运" :value="0" />
                  </el-select>
                </el-form-item>
                <el-form-item label="运营路线" prop="operation_route">
                  <el-input v-model="formData.operation_route" placeholder="请输入运营路线" />
                </el-form-item>
                <el-form-item label="运营区域" prop="operation_area">
                  <el-input v-model="formData.operation_area" placeholder="请输入运营区域" />
                </el-form-item>
              </el-col>
              <el-col :span="12">
                <el-form-item label="运营公司" prop="operation_company">
                  <el-input v-model="formData.operation_company" placeholder="请输入运营公司" />
                </el-form-item>
                <el-form-item label="司机姓名" prop="driver_name">
                  <el-input v-model="formData.driver_name" placeholder="请输入司机姓名" />
                </el-form-item>
                <el-form-item label="司机电话" prop="driver_phone">
                  <el-input v-model="formData.driver_phone" placeholder="请输入司机电话" />
                </el-form-item>
                <el-form-item label="驾驶证号" prop="driver_license_no">
                  <el-input v-model="formData.driver_license_no" placeholder="请输入驾驶证号" />
                </el-form-item>
                <el-form-item label="服务费" prop="service_fee">
                  <el-input v-model.number="formData.service_fee" placeholder="请输入服务费金额" />
                </el-form-item>
              </el-col>
            </el-row>
          </el-tab-pane>

          <!-- 财务信息 -->
          <el-tab-pane label="财务信息" name="finance">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-form-item label="购车价格" prop="purchase_price">
                  <el-input v-model.number="formData.purchase_price" placeholder="请输入购车价格" />
                </el-form-item>
                <el-form-item label="年度费用" prop="annual_fee">
                  <el-input v-model.number="formData.annual_fee" placeholder="请输入年度费用" />
                </el-form-item>
                <el-form-item label="保险费用" prop="insurance_fee">
                  <el-input v-model.number="formData.insurance_fee" placeholder="请输入保险费用" />
                </el-form-item>
              </el-col>
            </el-row>
          </el-tab-pane>

          <!-- 其他信息 -->
          <el-tab-pane label="其他信息" name="other">
            <el-row :gutter="20">
              <el-col :span="24">
                <el-form-item label="备注" prop="remark">
                  <el-input
                    v-model="formData.remark"
                    placeholder="请输入备注信息"
                    type="textarea"
                    rows="3"
                  />
                </el-form-item>
              </el-col>
            </el-row>
          </el-tab-pane>
        </el-tabs>
      </el-form>
      <template #footer>
        <el-button @click="dialogVisible = false">取消</el-button>
        <el-button type="primary" @click="handleSubmit">确定</el-button>
      </template>
    </el-dialog>

    <!-- 终端添加/编辑对话框 -->
    <el-dialog
      v-model="terminalDialogVisible"
      :title="terminalDialogTitle"
      width="600px"
      append-to-body
      @close="handleTerminalDialogClose"
    >
      <el-form
        ref="terminalFormRef"
        :model="terminalForm"
        :rules="terminalFormRules"
        label-width="120px"
        size="default"
      >
        <el-form-item label="终端编号" prop="terminal_no" required>
          <el-input
            v-model="terminalForm.terminal_no"
            placeholder="请输入终端编号（11-19位纯数字卡号）"
            @blur="handleTerminalNoBlur"
          />
        </el-form-item>
        <el-form-item label="厂商代码" prop="vendor_code">
          <el-input v-model="terminalForm.vendor_code" placeholder="请输入厂商代码" />
        </el-form-item>
        <el-row :gutter="20">
          <el-col :span="12">
            <el-form-item label="安装位置" prop="install_position">
              <el-select
                v-model="terminalForm.install_position"
                placeholder="请选择安装位置"
                style="width: 100%"
              >
                <el-option label="车头" value="车头" />
                <el-option label="挂车" value="挂车" />
              </el-select>
            </el-form-item>
            <el-form-item label="终端类型" prop="terminal_type">
              <el-select
                v-model="terminalForm.terminal_type"
                placeholder="请选择终端类型"
                style="width: 100%"
              >
                <el-option label="GPRS_GB北斗型" value="GPRS_GB北斗型" />
              </el-select>
            </el-form-item>
            <el-form-item label="通信方式" prop="communication_type">
              <el-select
                v-model="terminalForm.communication_type"
                placeholder="请选择通信方式"
                style="width: 100%"
              >
                <el-option label="TCP" value="TCP" />
              </el-select>
            </el-form-item>
            <el-form-item label="SIM卡号" prop="sim_card_no">
              <el-input v-model="terminalForm.sim_card_no" placeholder="请输入SIM卡号" />
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="协议版本" prop="protocol_version">
              <el-select
                v-model="terminalForm.protocol_version"
                placeholder="请选择协议版本"
                style="width: 100%"
              >
                <el-option label="JT808-2011" value="JT808-2011" />
                <el-option label="JT808-2013" value="JT808-2013" />
                <el-option label="JT808-2019" value="JT808-2019" />
                <el-option label="GB28181" value="GB28181" />
              </el-select>
            </el-form-item>
            <el-form-item label="是否主终端" prop="is_primary">
              <el-switch v-model="terminalForm.is_primary" />
            </el-form-item>
            <el-form-item label="安装日期" prop="install_date">
              <el-date-picker
                v-model="terminalForm.install_date"
                type="datetime"
                placeholder="选择安装日期"
                style="width: 100%"
              />
            </el-form-item>
            <el-form-item label="安装地址" prop="install_address">
              <el-input v-model="terminalForm.install_address" placeholder="请输入安装地址" />
            </el-form-item>
          </el-col>
        </el-row>
      </el-form>
      <template #footer>
        <el-button @click="terminalDialogVisible = false">取消</el-button>
        <el-button type="primary" @click="handleSubmitTerminal">确定</el-button>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted, onUnmounted, nextTick } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Search, Plus, Delete, Refresh, Upload } from '@element-plus/icons-vue'
import type { Vehicle, VehicleTerminal, TerminalCreate, TerminalUpdate } from '@/types/vehicle'
import type { FormInstance } from 'element-plus'
import VirtualTable, { type VirtualTableColumn } from '@/components/crud/VirtualTable.vue'
import logger from '@/utils/logger'
import api from '@/api'

// 地图相关导入
import Map from 'ol/Map'
import View from 'ol/View'
import TileLayer from 'ol/layer/Tile'
import XYZ from 'ol/source/XYZ'
import VectorLayer from 'ol/layer/Vector'
import VectorSource from 'ol/source/Vector'
import { fromLonLat } from 'ol/proj'
import { Point } from 'ol/geom'
import Feature from 'ol/Feature'
import { Style, Circle, Fill, Stroke } from 'ol/style'
import { getVecTileUrl, getCvaTileUrl } from '@/utils/mapConfig'

// 视图切换
const activeView = ref('list')
const mapRef = ref<HTMLElement>()
let olMap: Map | null = null
let vehicleLayer: VectorLayer | null = null

// 地图车辆数据类型
interface MapVehicleData {
  vehicle_id: number
  license_plate: string
  latitude: number
  longitude: number
  speed: number
  direction: number
  status: string
  status_text: string
}

const selectedVehicleOnMap = ref<MapVehicleData | null>(null)

// GPS实时位置数据类型
interface GpsPositionData {
  vehicle_id: number
  license_plate: string
  vehicle_name: string
  latitude: number
  longitude: number
  speed: number
  direction: number
  gps_time: string
  status: string
  // 后端 /api/gps/realtime 关联 vehicles 表返回的在线状态
  online_status?: 'online' | 'offline' | 'moving' | 'stopped'
  address?: string | null
}

// 视图切换处理
const handleViewChange = async (view: string) => {
  if (view === 'map') {
    await nextTick()
    initMap()
    await fetchGpsData()
  }
}

// 获取GPS实时数据
const fetchGpsData = async () => {
  try {
    const response = (await api.get('/api/gps/realtime')) as Record<string, unknown>
    const positions = (response.positions as GpsPositionData[]) || []
    updateVehicleMarkers(positions)
  } catch (error) {
    logger.error('加载GPS实时位置失败:', error)
  }
}

// 初始化地图
const initMap = () => {
  if (!mapRef.value) return

  const container = mapRef.value
  container.style.width = '100%'
  container.style.height = '600px'

  if (olMap) {
    olMap.dispose()
    olMap = null
  }

  const layers: TileLayer[] = []

  const vecUrl = getVecTileUrl()
  if (vecUrl) {
    layers.push(
      new TileLayer({
        source: new XYZ({
          url: vecUrl,
        }),
      }),
    )
  }

  const cvaUrl = getCvaTileUrl()
  if (cvaUrl) {
    const labelLayer = new TileLayer({
      source: new XYZ({
        url: cvaUrl,
      }),
    })
    labelLayer.set('isLabelLayer', true)
    layers.push(labelLayer)
  }

  olMap = new Map({
    target: container,
    layers,
    view: new View({
      center: fromLonLat([121.4737, 31.2304]),
      zoom: 10,
      maxZoom: 18,
      minZoom: 2,
    }),
  })

  olMap.on('rendercomplete', () => {
    if (vehicleList.value.length > 0) {
      fetchGpsData()
    }
  })

  // 点击地图标记显示车辆信息
  olMap.on('click', (evt) => {
    let found = false
    olMap!.forEachFeatureAtPixel(evt.pixel, (feature) => {
      const vd = feature.get('vehicleData') as MapVehicleData | undefined
      if (vd && !found) {
        found = true
        selectedVehicleOnMap.value = vd
        return true
      }
      return false
    })
    if (!found) {
      selectedVehicleOnMap.value = null
    }
  })
}

// 存储当前GPS数据供点击查找
let currentGpsData: GpsPositionData[] = []

// 更新车辆标记
const updateVehicleMarkers = (gpsData: GpsPositionData[]) => {
  if (!olMap) return

  currentGpsData = gpsData

  if (vehicleLayer) {
    olMap.removeLayer(vehicleLayer)
  }

  const vectorSource = new VectorSource()

  const isInChinaRange = (lng: number, lat: number): boolean => {
    return lng >= 73 && lng <= 136 && lat >= 18 && lat <= 54
  }

  gpsData.forEach((pos) => {
    const lng = pos.longitude
    const lat = pos.latitude
    if (!lng || !lat || lng === 0 || lat === 0) return
    if (!isInChinaRange(lng, lat)) return

    const markerGeometry = new Point(fromLonLat([lng, lat]))
    const markerPoint = new Feature({
      geometry: markerGeometry,
      properties: {
        id: pos.vehicle_id,
        name: pos.license_plate,
      },
    })

    let color = '#909399'
    let statusText = '离线'
    let statusClass = 'offline'

    if (pos.online_status === 'moving') {
      color = '#67c23a'
      statusText = '行驶中'
      statusClass = 'moving'
    } else if (pos.online_status === 'stopped') {
      color = '#e6a23c'
      statusText = '在线(停车)'
      statusClass = 'online'
    } else if (pos.online_status === 'online') {
      color = '#67c23a'
      statusText = '在线'
      statusClass = 'online'
    }

    const markerStyle = new Style({
      image: new Circle({
        radius: 6,
        fill: new Fill({ color }),
        stroke: new Stroke({ color: '#fff', width: 2 }),
      }),
    })

    markerPoint.setStyle(markerStyle)
    markerPoint.set('vehicleData', {
      vehicle_id: pos.vehicle_id,
      license_plate: pos.license_plate,
      latitude: pos.latitude,
      longitude: pos.longitude,
      speed: pos.speed,
      direction: pos.direction,
      status: statusClass,
      status_text: statusText,
    })
    vectorSource.addFeature(markerPoint)
  })

  vehicleLayer = new VectorLayer({
    source: vectorSource,
    zIndex: 10,
  })

  olMap.addLayer(vehicleLayer)

  // 自动调整地图视野
  if (gpsData.length > 0) {
    const validVehicles = gpsData.filter(
      (pos) => pos.longitude && pos.latitude && isInChinaRange(pos.longitude, pos.latitude),
    )
    if (validVehicles.length > 0) {
      const coords = validVehicles.map((pos) => fromLonLat([pos.longitude, pos.latitude]))
      const extent = new VectorSource({
        features: coords.map((c) => new Feature({ geometry: new Point(c) })),
      }).getExtent()
      if (extent) {
        olMap.getView().fit(extent, { padding: [50, 50, 50, 50], maxZoom: 14 })
      }
    }
  }
}

// 居中到指定车辆
const centerToVehicle = (licensePlate: string) => {
  if (!olMap) return

  const vehicle = currentGpsData.find((pos) => pos.license_plate === licensePlate)
  if (vehicle && vehicle.longitude && vehicle.latitude) {
    const coord = fromLonLat([vehicle.longitude, vehicle.latitude])
    olMap.getView().animate({
      center: coord,
      zoom: 14,
      duration: 1000,
    })

    selectedVehicleOnMap.value = {
      vehicle_id: vehicle.vehicle_id,
      license_plate: vehicle.license_plate,
      latitude: vehicle.latitude,
      longitude: vehicle.longitude,
      speed: vehicle.speed,
      direction: vehicle.direction,
      status:
        vehicle.online_status === 'moving'
          ? 'moving'
          : vehicle.online_status === 'stopped'
            ? 'online'
            : 'offline',
      status_text:
        vehicle.online_status === 'moving'
          ? '行驶中'
          : vehicle.online_status === 'stopped'
            ? '在线(停车)'
            : '离线',
    }
  } else {
    ElMessage.warning(`未找到车辆 ${licensePlate} 的位置信息`)
  }
}

// 列表行点击事件
const handleRowClick = (row: Vehicle) => {
  if (activeView.value === 'map') {
    centerToVehicle(row.license_plate)
  } else {
    activeView.value = 'map'
    setTimeout(() => {
      centerToVehicle(row.license_plate)
    }, 500)
  }
}

import { vehicleApi } from '@/api'

const loading = ref(false)
const syncing = ref(false)
const dialogVisible = ref(false)
const searchKeyword = ref('')
const vehicleList = ref<Vehicle[]>([])
const selectedIds = ref<number[]>([])
const currentPage = ref(1)
const pageSize = ref(20)
const total = ref(0)
const activeTab = ref('basic')

// 终端管理
const terminalList = ref<VehicleTerminal[]>([])
const terminalDialogVisible = ref(false)
const terminalFormRef = ref<FormInstance>()
const terminalForm = reactive<Partial<VehicleTerminal>>({
  id: undefined,
  terminal_no: '',
  vendor_code: '',
  terminal_type: 'GPRS_GB北斗型',
  communication_type: 'TCP',
  sim_card_no: '',
  protocol_version: 'JT808-2019',
  install_position: '车头',
  is_primary: false,
  install_date: new Date().toISOString(),
  install_address: '',
})
const terminalFormRules = {
  terminal_no: [
    { required: true, message: '请输入终端手机号', trigger: 'blur' },
    {
      validator: (_rule: unknown, value: string, callback: (error?: string | Error) => void) => {
        if (!value) {
          callback()
          return
        }
        if (!/^\d+$/.test(value)) {
          callback(new Error('终端手机号必须为纯数字'))
          return
        }
        if (value.length < 11 || value.length > 19) {
          callback(new Error('终端手机号必须为11-19位纯数字卡号'))
          return
        }
        callback()
      },
      trigger: 'blur',
    },
  ],
}

// VirtualTable 列配置
const columns = ref<VirtualTableColumn<Vehicle>[]>([
  { prop: 'selection', label: '', width: 55, align: 'center' },
  { prop: 'vehicle_id', label: 'ID', width: 80, align: 'center' },
  { prop: 'vehicle_name', label: '车辆名称', minWidth: 150 },
  { prop: 'terminal_no', label: '终端手机号', width: 150 },
  { prop: 'license_plate', label: '车牌号', width: 120 },
  { prop: 'terminal_info', label: '终端信息', minWidth: 180 },
  { prop: 'own_name', label: '车主', width: 120 },
  { prop: 'own_phone', label: '联系电话', width: 130 },
  { prop: 'online_status', label: '同步状态', width: 100, align: 'center' },
  { prop: 'actions', label: '操作', width: 200 },
])

const formRef = ref<FormInstance>()
const formData = reactive<Partial<Vehicle>>({
  // 基本资料
  vehicle_name: '',
  license_plate: '',
  vehicle_type: '',
  vehicle_color: '',
  plate_color: '',
  fuel_type: '',
  vehicle_brand: '',
  vehicle_model: '',
  engine_no: '',
  frame_no: '',
  register_date: new Date().toISOString(),
  inspection_date: new Date(new Date().setFullYear(new Date().getFullYear() + 1)).toISOString(),
  insurance_date: new Date(new Date().setFullYear(new Date().getFullYear() + 1)).toISOString(),
  seating_capacity: 2,
  load_capacity: 0,
  vehicle_length: 0,
  vehicle_width: 0,
  vehicle_height: 0,

  // 终端信息
  terminal_no: '',
  terminal_type: 'GPRS_GB北斗型',
  communication_type: 'TCP',
  sim_card_no: '',
  protocol_version: 'JT808-2019',
  install_date: new Date().toISOString(),
  install_address: '',
  install_technician: '',

  // 车主信息
  own_name: '',
  own_gender: '',
  own_phone: '',
  contact2_phone: '',
  own_id_card: '',
  work_unit: '',
  own_address: '',
  own_email: '',

  // 运营信息
  group_id: 1,
  operation_status: 1,
  operation_route: '',
  operation_area: '',
  operation_company: '',
  driver_name: '',
  driver_phone: '',
  driver_license_no: '',
  service_fee: 0,

  // 财务信息
  purchase_price: 0,
  annual_fee: 0,
  insurance_fee: 0,

  // 其他信息
  remark: '',
  status: 1,
  create_user_id: 1,
})

const formRules = {
  // 基本资料
  vehicle_name: [{ required: false, message: '请输入车辆名称', trigger: 'blur' }],
  license_plate: [
    { required: true, message: '请输入车牌号码', trigger: 'blur' },
    {
      pattern:
        /^[京津沪渝冀豫云辽黑湘皖鲁新苏浙赣鄂桂甘晋蒙陕吉闽贵粤青藏川宁琼使领A-Z]{1}[A-Z]{1}[A-Z0-9]{4,7}[A-Z0-9挂学警港澳]{0,1}$/,
      message: '请输入正确的车牌号格式（支持蓝牌7位/黄牌8位/绿牌8位/环卫车等特种车辆）',
      trigger: 'blur',
    },
  ],
  vehicle_type: [{ required: true, message: '请输入车辆类型', trigger: 'blur' }],
  own_name: [{ required: false, message: '请输入车主姓名', trigger: 'blur' }],
  own_phone: [
    { required: false, message: '请输入联系电话', trigger: 'blur' },
    { pattern: /^1[3-9]\d{9}$/, message: '请输入正确的手机号码格式', trigger: 'blur' },
  ],
  own_id_card: [
    {
      pattern: /^[1-9]\d{5}(18|19|20)\d{2}(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])\d{3}[\dXx]$/,
      message: '请输入正确的身份证号码格式',
      trigger: 'blur',
    },
  ],
  own_email: [
    { pattern: /^[^\s@]+@[^\s@]+\.[^\s@]+$/, message: '请输入正确的邮箱格式', trigger: 'blur' },
  ],
  sim_card_no: [
    { pattern: /^\d{11,19}$/, message: '请输入正确的SIM卡号（11-19位数字）', trigger: 'blur' },
  ],
}

const dialogTitle = computed(() => {
  return formData.vehicle_id ? '编辑车辆' : '添加车辆'
})

const terminalDialogTitle = computed(() => {
  return terminalForm.id ? '编辑终端' : '添加终端'
})

// 加载车辆列表
const loadVehicles = async () => {
  loading.value = true
  try {
    // 动态导入并调用后端 API 获取车辆列表
    // 使用顶部导入的 vehicleApi

    const params: Record<string, string | number | boolean> = {
      page: currentPage.value,
      page_size: pageSize.value,
    }

    if (searchKeyword.value) {
      params.vehicle_name = searchKeyword.value
    }

    const response = await vehicleApi.getAll(params)

    // 拦截器已自动解包 ApiResponse.data，response 直接是 PagedResponse
    const vehicleData = response as { list?: Vehicle[]; items?: Vehicle[]; total?: number }

    // 检查是否是分页响应格式
    if (vehicleData && ('list' in vehicleData || 'items' in vehicleData)) {
      // 分页响应格式 - 后端 PagedResponse 使用 list
      vehicleList.value = vehicleData.list || vehicleData.items || []
      total.value = vehicleData.total || 0
    } else {
      // 直接返回数据数组（向后兼容）
      const directResponse = vehicleData as unknown as Vehicle[]
      vehicleList.value = Array.isArray(directResponse) ? directResponse : []
      total.value = directResponse.length || 0
    }
  } catch (error) {
    logger.error('加载车辆列表失败:', error)
    // 显示错误信息
    ElMessage.error('加载车辆列表失败')
  } finally {
    loading.value = false
  }
}

// 搜索
const handleSearch = () => {
  // 实现搜索逻辑
  logger.debug('搜索:', searchKeyword.value)
  currentPage.value = 1
  loadVehicles()
}

// 添加
const handleAdd = () => {
  activeTab.value = 'basic'
  // 关键：必须清除 vehicle_id，否则 handleSubmit 会误走 UPDATE 路径
  delete formData.vehicle_id
  Object.assign(formData, {
    // 基本资料
    vehicle_name: '',
    license_plate: '',
    vehicle_type: '',
    vehicle_color: '',
    plate_color: '',
    fuel_type: '',
    vehicle_brand: '',
    vehicle_model: '',
    engine_no: '',
    frame_no: '',
    register_date: new Date().toISOString(),
    inspection_date: new Date(new Date().setFullYear(new Date().getFullYear() + 1)).toISOString(),
    insurance_date: new Date(new Date().setFullYear(new Date().getFullYear() + 1)).toISOString(),
    seating_capacity: 2,
    load_capacity: 0,
    vehicle_length: 0,
    vehicle_width: 0,
    vehicle_height: 0,

    // 终端信息
    terminal_no: '',
    terminal_type: 'GPRS_GB北斗型',
    communication_type: 'TCP',
    sim_card_no: '',
    protocol_version: 'JT808-2019',
    install_date: new Date().toISOString(),
    install_address: '',
    install_technician: '',

    // 车主信息
    own_name: '',
    own_gender: '',
    own_phone: '',
    contact2_phone: '',
    own_id_card: '',
    work_unit: '',
    own_address: '',
    own_email: '',

    // 运营信息
    group_id: 1,
    operation_status: 1,
    operation_route: '',
    operation_area: '',
    operation_company: '',
    driver_name: '',
    driver_phone: '',
    driver_license_no: '',
    service_fee: 0,

    // 财务信息
    purchase_price: 0,
    annual_fee: 0,
    insurance_fee: 0,

    // 其他信息
    remark: '',
    status: 1,
    create_user_id: 1,
  })
  dialogVisible.value = true
}

// 编辑
const handleEdit = (row: Vehicle) => {
  // 编辑时默认展开终端信息标签页
  activeTab.value = 'terminal'
  // 只复制后端 snake_case 字段，避免 Vehicle 接口的 camelCase 字段污染
  const fields: (keyof typeof formData)[] = [
    'vehicle_id',
    'vehicle_name',
    'license_plate',
    'vehicle_type',
    'vehicle_color',
    'plate_color',
    'fuel_type',
    'vehicle_brand',
    'vehicle_model',
    'engine_no',
    'frame_no',
    'register_date',
    'inspection_date',
    'insurance_date',
    'seating_capacity',
    'load_capacity',
    'vehicle_length',
    'vehicle_width',
    'vehicle_height',
    'terminal_no',
    'terminal_type',
    'communication_type',
    'sim_card_no',
    'protocol_version',
    'install_date',
    'install_address',
    'install_technician',
    'own_no',
    'own_name',
    'own_gender',
    'own_phone',
    'contact1_phone',
    'contact2_phone',
    'contact2_name',
    'own_id_card',
    'work_unit',
    'own_address',
    'own_email',
    'group_id',
    'operation_status',
    'operation_route',
    'operation_area',
    'operation_company',
    'service_start_time',
    'service_end_time',
    'secondary_maintenance_time',
    'approved_total_weight',
    'manufacturer_code',
    'custom_no',
    'service_password',
    'correction_factor',
    'driver_name',
    'driver_phone',
    'driver_license_no',
    'service_fee',
    'purchase_price',
    'annual_fee',
    'insurance_fee',
    'remark',
    'status',
    'create_user_id',
  ]
  for (const f of fields) {
    if ((row as Record<string, unknown>)[f] !== undefined) {
      ;(formData as Record<string, unknown>)[f] = (row as Record<string, unknown>)[f]
    }
  }
  // 日期归一化：保证 register_date/inspection_date/insurance_date/install_date 是完整 ISO 格式
  // 注意：后端 SchemaVehicleUpdate 的 DateTime<Utc> 要求时区后缀（Z）。
  //       后端 NaiveDateTime 字段（service_*）不能有 Z —— 由后端自定义反序列化器自动去除 Z。
  //       统一加 Z 是最可靠的策略。
  const normalizeDate = (v: unknown): string => {
    if (!v) return new Date().toISOString()
    const s = String(v)
    // 'YYYY-MM-DDTHH:mm:ss' 以上格式（含微秒、时区）
    if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}/.test(s)) {
      // 已有时区后缀 → 原样返回（如 "2026-06-17T22:00:00.000Z" 或 "2026-06-17T22:00:00+08:00"）
      if (/[Z+-]\d{0,2}:?\d{0,2}$/.test(s.trim())) return s
      // 无时区 → 补 Z（后端 DateTime<Utc> 必须）
      return s + 'Z'
    }
    // 'YYYY-MM-DDTHH:mm' 短格式 → 补秒和Z
    if (/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(s)) return s + ':00.000Z'
    // 'YYYY-MM-DD' 纯日期 → 当天00:00
    if (/^\d{4}-\d{2}-\d{2}$/.test(s)) return s + 'T00:00:00.000Z'
    return new Date().toISOString()
  }
  formData.register_date = normalizeDate((row as Record<string, unknown>)['register_date'])
  formData.inspection_date = normalizeDate((row as Record<string, unknown>)['inspection_date'])
  formData.insurance_date = normalizeDate((row as Record<string, unknown>)['insurance_date'])
  formData.install_date = normalizeDate((row as Record<string, unknown>)['install_date'])
  dialogVisible.value = true
  // 异步加载终端列表（不阻塞UI）
  loadTerminals(row.vehicle_id as number)
}

// 删除
const handleDelete = async (row: Vehicle) => {
  try {
    await ElMessageBox.confirm('确定要删除该车辆吗？', '提示', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning',
    })

    // 动态导入并调用后端 API 删除车辆
    if (row.vehicle_id !== undefined) {
      // 使用顶部导入的 vehicleApi
      ;(await vehicleApi.delete(row.vehicle_id as number)) as unknown
      ElMessage.success('删除成功')
      loadVehicles()
    } else {
      ElMessage.error('车辆ID无效')
    }
  } catch (error: unknown) {
    if (error !== 'cancel') {
      ElMessage.error('删除失败')
    }
  }
}

// 批量删除
const handleBatchDelete = async () => {
  try {
    await ElMessageBox.confirm(`确定要删除选中的 ${selectedIds.value.length} 个车辆吗？`, '提示', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning',
    })

    // 动态导入并调用后端 API 批量删除车辆
    // 使用顶部导入的 vehicleApi
    for (const id of selectedIds.value) {
      ;(await vehicleApi.delete(id)) as unknown
    }
    ElMessage.success('批量删除成功')
    loadVehicles()
  } catch (error: unknown) {
    if (error !== 'cancel') {
      ElMessage.error('批量删除失败')
    }
  }
}

// 同步 — 从服务器拉取最新 GPS 状态
const handleSync = async () => {
  syncing.value = true
  try {
    // 调用后端 API 获取最新车辆数据（含 GPS 同步状态）
    await loadVehicles()
    ElMessage.success('数据同步成功')
  } catch {
    ElMessage.error('数据同步失败')
  } finally {
    syncing.value = false
  }
}

// 提交表单
const handleSubmit = async () => {
  if (!formRef.value) return

  await formRef.value.validate(async (valid: boolean) => {
    if (!valid) return

    try {
      // 动态导入vehicleApi
      // 使用顶部导入的 vehicleApi
      // 清洗数据：只保留后端 snake_case 字段，排除 Vehicle 接口的 camelCase 污染
      const cleanData: Record<string, unknown> = {}
      const allowedFields = [
        'vehicle_id',
        'vehicle_name',
        'license_plate',
        'vehicle_type',
        'vehicle_color',
        'plate_color',
        'fuel_type',
        'vehicle_brand',
        'vehicle_model',
        'engine_no',
        'frame_no',
        'register_date',
        'inspection_date',
        'insurance_date',
        'seating_capacity',
        'load_capacity',
        'vehicle_length',
        'vehicle_width',
        'vehicle_height',
        'terminal_no',
        'terminal_type',
        'communication_type',
        'sim_card_no',
        'protocol_version',
        'install_date',
        'install_address',
        'install_technician',
        'own_no',
        'own_name',
        'own_gender',
        'own_phone',
        'contact1_phone',
        'contact2_phone',
        'contact2_name',
        'own_id_card',
        'work_unit',
        'own_address',
        'own_email',
        'group_id',
        'operation_status',
        'operation_route',
        'operation_area',
        'operation_company',
        'service_start_time',
        'service_end_time',
        'secondary_maintenance_time',
        'approved_total_weight',
        'manufacturer_code',
        'custom_no',
        'service_password',
        'correction_factor',
        'driver_name',
        'driver_phone',
        'driver_license_no',
        'service_fee',
        'purchase_price',
        'annual_fee',
        'insurance_fee',
        'remark',
        'status',
        'create_user_id',
      ]
      for (const f of allowedFields) {
        const v = (formData as Record<string, unknown>)[f]
        // 清洗：空字符串转为 undefined，避免后端 Option 字段反序列化失败
        if (v !== undefined && v !== null && v !== '') {
          cleanData[f] = v
        }
      }
      if (cleanData['vehicle_id']) {
        const vid = cleanData['vehicle_id'] as number
        delete cleanData['vehicle_id'] // update 不需要在 body 中传 id
        await vehicleApi.update(vid, cleanData as unknown as Partial<Vehicle>)
        ElMessage.success('更新成功')
      } else {
        await vehicleApi.create(cleanData as unknown as Omit<Vehicle, 'vehicle_id'>)
        ElMessage.success('添加成功')
      }
      dialogVisible.value = false
      loadVehicles()
      // 如果有 vehicle_id，刷新终端列表
      if (formData.vehicle_id) {
        loadTerminals(formData.vehicle_id as number)
      }
    } catch (e) {
      logger.error('保存车辆失败:', e)
      ElMessage.error('操作失败')
    }
  })
}

// 刷新
const handleRefresh = () => {
  loadVehicles()
}

// 行选择处理
const handleRowSelection = (row: Vehicle, event: Event) => {
  const checkbox = event.target as HTMLInputElement
  const id = row.vehicle_id as number
  if (id === undefined) return

  if (checkbox.checked) {
    if (!selectedIds.value.includes(id)) {
      selectedIds.value.push(id)
    }
  } else {
    selectedIds.value = selectedIds.value.filter((selectedId) => selectedId !== id)
  }
}

// 分页
const handlePageChange = (page: number) => {
  currentPage.value = page
  loadVehicles()
}

const handleSizeChange = (size: number) => {
  pageSize.value = size
  currentPage.value = 1
  loadVehicles()
}

// ============== 终端管理方法 ==============
const loadTerminals = async (vehicleId: number) => {
  if (!vehicleId) return
  try {
    terminalList.value = await vehicleApi.getTerminals(vehicleId)
  } catch (error) {
    logger.error('加载终端列表失败:', error)
  }
}

const handleAddTerminal = () => {
  Object.assign(terminalForm, {
    id: undefined,
    terminal_no: '',
    vendor_code: '',
    terminal_type: 'GPRS_GB北斗型',
    communication_type: 'TCP',
    sim_card_no: '',
    protocol_version: 'JT808-2019',
    install_position: terminalList.value.length === 0 ? '车头' : '挂车',
    is_primary: terminalList.value.length === 0,
    install_date: new Date().toISOString(),
    install_address: '',
  })
  terminalDialogVisible.value = true
}

const handleEditTerminal = (row: VehicleTerminal) => {
  Object.assign(terminalForm, {
    id: row.id,
    terminal_no: row.terminal_no,
    vendor_code: row.vendor_code || '',
    terminal_type: row.terminal_type || 'GPRS_GB北斗型',
    communication_type: row.communication_type || 'TCP',
    sim_card_no: row.sim_card_no || '',
    protocol_version: row.protocol_version || 'JT808-2019',
    install_position: row.install_position || '车头',
    is_primary: row.is_primary,
    install_date: row.install_date || new Date().toISOString(),
    install_address: row.install_address || '',
  })
  terminalDialogVisible.value = true
}

const handleSubmitTerminal = async () => {
  if (!terminalFormRef.value) return
  if (!formData.vehicle_id) {
    ElMessage.error('请先保存车辆信息')
    return
  }

  await terminalFormRef.value.validate(async (valid: boolean) => {
    if (!valid) return
    try {
      const cleanData: Record<string, unknown> = {}
      const fields = [
        'terminal_no',
        'vendor_code',
        'terminal_type',
        'communication_type',
        'sim_card_no',
        'protocol_version',
        'install_position',
        'is_primary',
        'install_date',
        'install_address',
      ] as const
      for (const f of fields) {
        const v = (terminalForm as Record<string, unknown>)[f]
        if (v !== undefined && v !== null && v !== '') {
          cleanData[f] = v
        }
      }

      if (terminalForm.id) {
        await vehicleApi.updateTerminal(
          formData.vehicle_id as number,
          terminalForm.id,
          cleanData as TerminalUpdate,
        )
        ElMessage.success('终端更新成功')
      } else {
        await vehicleApi.addTerminal(
          formData.vehicle_id as number,
          cleanData as unknown as TerminalCreate,
        )
        ElMessage.success('终端添加成功')
      }
      terminalDialogVisible.value = false
      await loadTerminals(formData.vehicle_id as number)
    } catch (e) {
      const err = e as { response?: { data?: { message?: string } }; message?: string }
      const errMsg = err.response?.data?.message || err.message || '操作失败'
      logger.error('保存终端失败:', errMsg)
      ElMessage.error(errMsg)
    }
  })
}

const handleDeleteTerminal = async (row: VehicleTerminal) => {
  if (!formData.vehicle_id) return
  try {
    await ElMessageBox.confirm(`确定要删除终端 ${row.terminal_no} 吗？`, '提示', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning',
    })
    await vehicleApi.deleteTerminal(formData.vehicle_id as number, row.id)
    ElMessage.success('终端删除成功')
    await loadTerminals(formData.vehicle_id as number)
  } catch (error: unknown) {
    if (error !== 'cancel') {
      ElMessage.error('删除失败')
    }
  }
}

const handleSetPrimary = async (row: VehicleTerminal) => {
  if (!formData.vehicle_id) return
  try {
    await vehicleApi.updateTerminal(formData.vehicle_id as number, row.id, { is_primary: true })
    ElMessage.success(`已将 ${row.terminal_no} 设为主终端`)
    await loadTerminals(formData.vehicle_id as number)
  } catch (e) {
    logger.error('设置主终端失败:', e)
    ElMessage.error('设置失败')
  }
}

const handleTerminalDialogClose = () => {
  terminalFormRef.value?.resetFields()
  terminalForm.vendor_code = ''
}

// handleTerminalNoBlur: 录入端只做纯数字提取+trim，不做任何补零/去零/协议版本判断。
// 归一化操作全部交给后端 protocol 层处理，用户不关心也不需要看到归一化结果。
const handleTerminalNoBlur = () => {
  const val = terminalForm.terminal_no
  if (!val) return

  const digitsOnly = val.trim().replace(/\D/g, '')
  if (digitsOnly.length === 0) {
    ElMessage.warning('终端编号必须为纯数字卡号，请勿输入中文、字母或特殊符号')
    terminalForm.terminal_no = ''
    return
  }

  if (digitsOnly !== terminalForm.terminal_no) {
    terminalForm.terminal_no = digitsOnly
  }
}

const handleDialogClose = () => {
  formRef.value?.resetFields()
}

const pollTimer = ref<number | null>(null)

onMounted(() => {
  loadVehicles()
  // 自动刷新：每10秒轮询车辆列表，与GPS上报频率匹配
  pollTimer.value = window.setInterval(() => loadVehicles(), 10000)
})

onUnmounted(() => {
  if (pollTimer.value !== null) {
    clearInterval(pollTimer.value)
  }
})
</script>

<style scoped lang="scss" src="./vehicleManage/vehicleManage.scss"></style>
