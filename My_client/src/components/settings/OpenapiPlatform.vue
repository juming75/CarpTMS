<template>
  <el-card style="margin-top: 20px">
    <template #header>
      <div class="card-header">
        <span>OpenAPI开放平台</span>
        <el-button type="primary" size="small" @click="addPlatform">添加平台</el-button>
      </div>
    </template>

    <div class="openapi-section">
      <div
        v-for="(platform, index) in openapiSettings.platforms"
        :key="platform.id"
        class="platform-item"
        style="margin-bottom: 20px; padding: 16px; border: 1px solid #e4e7ed; border-radius: 8px"
      >
        <div
          class="platform-header"
          style="
            display: flex;
            justify-content: space-between;
            align-items: center;
            margin-bottom: 16px;
          "
        >
          <h3>平台 {{ index + 1 }}</h3>
          <el-button type="danger" size="small" @click="removePlatform(platform.id)">
            删除平台
          </el-button>
        </div>

        <el-form label-width="140px" style="max-width: 700px">
          <el-form-item label="平台名称">
            <el-input v-model="platform.name" placeholder="请输入平台名称" />
          </el-form-item>

          <el-form-item label="外部平台URL">
            <el-input
              v-model="platform.url"
              placeholder="请输入外部平台URL，如 https://api.example.com"
            />
          </el-form-item>

          <el-form-item label="API Key / App Key">
            <el-input v-model="platform.apiKey" placeholder="请输入API Key或App Key" />
          </el-form-item>

          <el-form-item label="App Secret">
            <el-input v-model="platform.appSecret" placeholder="请输入应用密钥，用于MD5签名认证" />
          </el-form-item>

          <el-form-item label="认证类型">
            <el-select v-model="platform.authType" placeholder="请选择认证类型">
              <el-option label="Bearer认证" value="bearer" />
              <el-option label="MD5签名认证" value="md5_signature" />
            </el-select>
          </el-form-item>

          <el-form-item label="推送端点">
            <el-input
              v-model="platform.pushEndpoint"
              placeholder="自定义推送端点URL，留空则使用默认 /api/webhook"
            />
          </el-form-item>

          <el-form-item label="推送模式">
            <el-select
              v-model="platform.pushMode"
              placeholder="请选择推送模式"
              @change="onPushModeChange(platform)"
            >
              <el-option label="定时推送" value="scheduled" />
              <el-option label="测试模式" value="test" />
              <el-option label="实时推送" value="realtime" />
            </el-select>
          </el-form-item>

          <el-form-item v-if="platform.pushMode === 'scheduled'" label="推送时间">
            <el-time-picker
              v-model="platform.pushTime"
              format="HH:mm"
              value-format="HH:mm"
              placeholder="请选择推送时间"
            />
          </el-form-item>

          <el-form-item v-if="platform.pushMode === 'test'" label="测试间隔(分钟)">
            <el-input-number
              v-model="platform.pushIntervalMinutes"
              :min="1"
              :max="1440"
              placeholder="推送间隔"
            />
          </el-form-item>

          <el-form-item v-if="platform.pushMode === 'test'" label="测试天数">
            <el-input-number
              v-model="platform.testDays"
              :min="1"
              :max="30"
              placeholder="测试天数"
            />
          </el-form-item>

          <el-form-item v-if="platform.pushMode !== 'realtime'" label="推送车辆">
            <el-select
              v-model="platform.vehicleIds"
              multiple
              filterable
              remote
              :remote-method="fetchVehicles"
              :loading="vehicleLoading"
              placeholder="请选择推送车辆，留空则推送所有车辆"
              style="width: 100%"
            >
              <el-option
                v-for="vehicle in vehicleOptions"
                :key="vehicle.value"
                :label="vehicle.label"
                :value="vehicle.value"
              />
            </el-select>
          </el-form-item>

          <el-form-item label="订阅事件类型">
            <el-select
              v-model="platform.eventTypes"
              multiple
              placeholder="请选择订阅的事件类型，留空则订阅所有事件"
            >
              <el-option label="车辆位置" value="vehicle_location" />
              <el-option label="清运信息" value="delivery_info" />
              <el-option label="报警信息" value="alarm" />
              <el-option label="称重数据" value="weighing_data" />
            </el-select>
          </el-form-item>

          <el-form-item label="平台状态">
            <el-select v-model="platform.status" placeholder="请选择状态">
              <el-option label="启用" value="active" />
              <el-option label="禁用" value="inactive" />
            </el-select>
          </el-form-item>

          <!-- 推送状态与最近推送记录 -->
          <el-form-item label="推送状态">
            <div style="display: flex; align-items: center; gap: 12px; width: 100%">
              <el-tag :type="pushStatusTagType(platform.pushStatus)" size="default">
                {{ pushStatusLabel(platform.pushStatus) }}
              </el-tag>
              <span v-if="platform.lastPushTime" class="push-time-hint">
                最近推送: {{ formatPushTime(platform.lastPushTime) }}
              </span>
              <span v-else class="push-time-hint" style="color: #909399">暂无推送记录</span>
            </div>
          </el-form-item>

          <el-form-item>
            <el-button type="primary" @click="savePlatform(platform)">保存配置</el-button>
            <el-button type="success" style="margin-left: 10px" @click="testConnection(platform)">
              测试连接
            </el-button>
            <el-button type="warning" style="margin-left: 10px" @click="manualPush(platform)">
              手动推送
            </el-button>
          </el-form-item>
        </el-form>

        <div class="openapi-apis" style="margin-top: 20px">
          <h4 style="margin-bottom: 12px">API接口信息</h4>

          <el-table :data="openapiApis" style="width: 100%">
            <el-table-column width="50">
              <template #default="scope">
                <el-checkbox
                  v-model="platform.selectedApis"
                  :label="scope.row.id"
                  :disabled="scope.row.required"
                >
                  {{ scope.row.required ? '必选' : '' }}
                </el-checkbox>
              </template>
            </el-table-column>

            <el-table-column prop="name" label="接口名称" width="200" />
            <el-table-column prop="path" label="API路径" />
            <el-table-column prop="method" label="请求方法" width="100" />
            <el-table-column prop="required" label="是否必选" width="100">
              <template #default="scope">
                <el-tag :type="scope.row.required ? 'danger' : 'success'">
                  {{ scope.row.required ? '必选' : '可选' }}
                </el-tag>
              </template>
            </el-table-column>
            <el-table-column prop="description" label="接口描述" />
          </el-table>
        </div>
      </div>

      <div
        class="output-format"
        style="margin-top: 20px; padding: 16px; border: 1px solid #e4e7ed; border-radius: 8px"
      >
        <h3 style="margin-bottom: 16px">输出文件格式</h3>

        <el-form label-width="120px" style="max-width: 600px">
          <el-form-item label="文件格式">
            <el-select v-model="openapiSettings.outputFormat" placeholder="请选择输出文件格式">
              <el-option label="JSON" value="json" />
              <el-option label="YAML" value="yaml" />
              <el-option label="XML" value="xml" />
            </el-select>
          </el-form-item>

          <el-form-item>
            <el-button type="primary" @click="generateOpenapiSpec">生成OpenAPI规范文件</el-button>
          </el-form-item>
        </el-form>
      </div>
    </div>
  </el-card>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import logger from '@/utils/logger'
import api from '@/api'

interface OpenapiPlatform {
  id: number
  name: string
  url: string
  apiKey: string
  appSecret: string
  authType: string
  pushEndpoint: string
  pushMode: string
  pushTime: string
  pushIntervalMinutes: number
  testDays: number
  vehicleIds: number[]
  eventTypes: string[]
  status: string
  selectedApis: number[]
  pushStatus: string
  lastPushTime: string | null
  [key: string]: unknown
}

interface OpenapiApi {
  id: number
  name: string
  path: string
  method: string
  required: boolean
  description: string
  [key: string]: unknown
}

interface OpenapiSettings {
  platforms: OpenapiPlatform[]
  outputFormat: string
  [key: string]: unknown
}

const openapiSettings = reactive<OpenapiSettings>({
  platforms: [
    {
      id: 1,
      name: '市容绿化一网统管',
      url: 'https://ywtg.lhsr.sh.gov.cn/ywtg/api',
      apiKey: 'd890001fb7b2405f8f0461905e0ad694',
      appSecret: '3OVBLxW9Gzm0yyiTCYhVLGRNdUNVBYpbULc8lOfXJm6mHICSIiKa8RaRr2UVXwbl',
      authType: 'md5_signature',
      pushEndpoint: 'https://ywtg.lhsr.sh.gov.cn/ywtg/api/ywtg-base/deliveryInfo/save',
      pushMode: 'scheduled',
      pushTime: '23:00',
      pushIntervalMinutes: 60,
      testDays: 1,
      vehicleIds: [],
      eventTypes: ['delivery_info'],
      status: 'active',
      selectedApis: [],
      pushStatus: 'idle',
      lastPushTime: null,
    },
  ],
  outputFormat: 'json',
})

const vehicleOptions = ref<{ value: number; label: string }[]>([])
const vehicleLoading = ref(false)

const loadPlatforms = async () => {
  try {
    const response = (await api.get('/api/openapi/platforms', {
      params: { page: 1, page_size: 100 },
    })) as Record<string, unknown>
    if (response && response.data) {
      const data = response.data as Record<string, unknown>
      if (data && data.list) {
        const list = data.list as Array<Record<string, unknown>>
        openapiSettings.platforms = list.map((item) => ({
          id: item.id as number,
          name: item.name as string,
          url: item.url as string,
          apiKey: item.api_key as string,
          appSecret: item.app_secret as string,
          authType: item.auth_type as string,
          pushEndpoint: item.push_endpoint as string,
          pushMode: item.push_mode as string,
          pushTime: item.push_time as string,
          pushIntervalMinutes: item.push_interval_minutes as number,
          testDays: item.test_days as number,
          vehicleIds: (item.vehicle_ids as string) ? JSON.parse(item.vehicle_ids as string) : [],
          eventTypes: (item.event_types as string) ? JSON.parse(item.event_types as string) : [],
          status: item.status as string,
          selectedApis: [],
          // 推送状态字段
          pushStatus: (item.push_status as string) || 'idle',
          lastPushTime: (item.last_push_time as string) || null,
        }))
      }
    }
  } catch (error) {
    logger.error('加载平台配置失败:', error)
  }
}

const openapiApis = ref<OpenapiApi[]>([
  {
    id: 1,
    name: '指定车辆信息查询',
    path: '/api/openapi/vehicles/{vehicle_id}',
    method: 'GET',
    required: true,
    description:
      '查询指定车辆的基础信息（必选），包括车牌号、所属公司(operatingCompany)、司机姓名、联系电话、保险等基础信息',
  },
  {
    id: 2,
    name: '指定车辆轨迹信息查询',
    path: '/api/openapi/vehicles/{vehicle_id}/track',
    method: 'GET',
    required: false,
    description: '查询指定车辆的轨迹信息（可选），包括GPS时间、经纬度、速度、方向、重量',
  },
  {
    id: 3,
    name: '在线车辆信息查询',
    path: '/api/openapi/vehicles/online',
    method: 'GET',
    required: false,
    description: '查询所有在线车辆的信息',
  },
  {
    id: 4,
    name: '装卸点信息查询',
    path: '/api/openapi/loading-points',
    method: 'GET',
    required: false,
    description: '查询所有装卸点的信息（名称、地址、经纬度）',
  },
  {
    id: 5,
    name: '车辆汇总报表',
    path: '/api/openapi/reports/vehicles',
    method: 'GET',
    required: false,
    description: '获取车辆汇总报表',
  },
  {
    id: 6,
    name: '车队汇总报表',
    path: '/api/openapi/reports/vehicle-groups',
    method: 'GET',
    required: false,
    description: '获取车队汇总报表',
  },
  {
    id: 7,
    name: '区域汇总报表',
    path: '/api/openapi/reports/areas',
    method: 'GET',
    required: false,
    description: '获取区域汇总报表',
  },
  {
    id: 8,
    name: '装载点作业报表',
    path: '/api/openapi/reports/loading-points',
    method: 'GET',
    required: false,
    description:
      '获取所选车辆的装载点作业报表，包含收运地点(collectionPointName)、收运时间(deliveryTime)、净重、毛重等数据',
  },
  {
    id: 9,
    name: '卸载点作业报表',
    path: '/api/openapi/reports/unloading-points',
    method: 'GET',
    required: false,
    description: '获取卸载点作业报表',
  },
  {
    id: 10,
    name: '运输任务报表',
    path: '/api/openapi/reports/tasks',
    method: 'GET',
    required: false,
    description: '获取运输任务报表',
  },
])

const fetchVehicles = async (keyword: string) => {
  if (vehicleLoading.value) return
  vehicleLoading.value = true

  try {
    const response = (await api.get('/api/vehicles', {
      params: { page: 1, page_size: 100, keyword },
    })) as Record<string, unknown>
    let data = response as Record<string, unknown>
    if (response && response.data) {
      data = response.data as Record<string, unknown>
    }
    if (data && data.list) {
      const list = data.list as Array<Record<string, unknown>>
      vehicleOptions.value = list.map((item) => ({
        value: item.vehicle_id as number,
        label: `${item.license_plate} (${item.vehicle_name || '未知车辆'})`,
      }))
    }
  } catch (error) {
    logger.error('获取车辆列表失败:', error)
  } finally {
    vehicleLoading.value = false
  }
}

const addPlatform = () => {
  const newId =
    openapiSettings.platforms.length > 0
      ? Math.max(...openapiSettings.platforms.map((p) => p.id)) + 1
      : 1

  openapiSettings.platforms.push({
    id: newId,
    name: `平台${openapiSettings.platforms.length + 1}`,
    url: '',
    apiKey: '',
    appSecret: '',
    authType: 'bearer',
    pushEndpoint: '',
    pushMode: 'scheduled',
    pushTime: '23:00',
    pushIntervalMinutes: 60,
    testDays: 1,
    vehicleIds: [],
    eventTypes: [],
    status: 'active',
    selectedApis: [],
    pushStatus: 'idle',
    lastPushTime: null,
  })
}

const removePlatform = (id: number) => {
  const index = openapiSettings.platforms.findIndex((p) => p.id === id)
  if (index > -1) {
    openapiSettings.platforms.splice(index, 1)
  }
}

const onPushModeChange = (platform: OpenapiPlatform) => {
  if (platform.pushMode === 'test') {
    platform.pushIntervalMinutes = 60
    platform.testDays = 1
  } else if (platform.pushMode === 'scheduled') {
    platform.pushTime = '23:00'
  }
}

const savePlatform = async (platform: OpenapiPlatform) => {
  try {
    const vehicleIdsArray = Array.isArray(platform.vehicleIds) ? platform.vehicleIds : []
    const eventTypesArray = Array.isArray(platform.eventTypes) ? platform.eventTypes : []

    const payload = {
      id: platform.id,
      name: platform.name,
      url: platform.url,
      api_key: platform.apiKey,
      app_secret: platform.appSecret,
      auth_type: platform.authType,
      push_endpoint: platform.pushEndpoint,
      push_mode: platform.pushMode,
      push_time: platform.pushTime,
      push_interval_minutes: platform.pushIntervalMinutes,
      test_days: platform.testDays,
      vehicle_ids: JSON.stringify(vehicleIdsArray),
      event_types: JSON.stringify(eventTypesArray),
      status: platform.status,
    }

    if (platform.id && platform.id > 0) {
      await api.put(`/api/openapi/platforms/${platform.id}`, payload)
    } else {
      await api.post('/api/openapi/platforms', payload)
    }

    ElMessage.success('平台配置保存成功')
    loadPlatforms()
  } catch (error) {
    logger.error('保存平台配置失败:', error)
    ElMessage.error('保存平台配置失败')
  }
}

const testConnection = async (platform: OpenapiPlatform) => {
  try {
    // 调用后端专用测试接口 /api/openapi/platforms/{id}/test
    const response = (await api.post(`/api/openapi/platforms/${platform.id}/test`, {})) as Record<
      string,
      unknown
    >
    if (response) {
      const connected = response.connected as boolean
      const statusCode = response.status_code as number | undefined
      const errorMsg = response.error as string | undefined
      if (connected) {
        ElMessage.success(`${platform.name} 连接测试成功 (HTTP ${statusCode || 200})`)
      } else {
        ElMessage.error(`${platform.name} 连接失败: ${errorMsg || `HTTP ${statusCode || '未知'}`}`)
      }
    }
  } catch (error) {
    logger.error('平台连接测试失败:', error)
    ElMessage.error('连接测试失败，请检查URL和认证信息是否正确')
  }
}

// ===== 推送状态辅助函数 =====

const pushStatusLabel = (status: string): string => {
  const map: Record<string, string> = {
    idle: '空闲',
    running: '推送中',
    completed: '已完成',
    failed: '推送失败',
  }
  return map[status] || status
}

const pushStatusTagType = (status: string): '' | 'success' | 'warning' | 'danger' | 'info' => {
  const map: Record<string, '' | 'success' | 'warning' | 'danger' | 'info'> = {
    idle: 'info',
    running: 'warning',
    completed: 'success',
    failed: 'danger',
  }
  return map[status] || 'info'
}

const formatPushTime = (timeStr: string): string => {
  try {
    const d = new Date(timeStr)
    if (isNaN(d.getTime())) return timeStr
    return d.toLocaleString('zh-CN', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  } catch {
    return timeStr
  }
}

const manualPush = async (platform: OpenapiPlatform) => {
  try {
    const response = (await api.post(`/api/openapi/platforms/${platform.id}/push`, {
      event_type: 'delivery_info',
      data: {
        type: 'manual_test',
        message: '手动推送测试',
      },
    })) as Record<string, unknown>
    if (response && response.success) {
      ElMessage.success('手动推送成功')
    }
  } catch (error) {
    logger.error('手动推送失败:', error)
    ElMessage.error('手动推送失败')
  }
}

const generateOpenapiSpec = () => {
  try {
    const spec: {
      openapi: string
      info: { title: string; version: string; description: string }
      servers: { url: string; description: string }[]
      paths: Record<string, Record<string, unknown>>
      components: { schemas: Record<string, Record<string, unknown>> }
    } = {
      openapi: '3.0.0',
      info: {
        title: 'CarpTMS OpenAPI',
        version: '1.0.0',
        description: 'CarpTMS 开放平台API规范',
      },
      servers: openapiSettings.platforms.map((platform) => ({
        url:
          platform.url ||
          `http://${platform.externalIp || 'localhost'}:${platform.externalPort || 8080}`,
        description: platform.name,
      })),
      paths: {},
      components: {
        schemas: {},
      },
    }

    openapiSettings.platforms.forEach((platform) => {
      platform.selectedApis.forEach((apiId) => {
        const apiDef = openapiApis.value.find((a) => a.id === apiId)
        if (apiDef) {
          const path = apiDef.path
          if (!spec.paths[path]) {
            spec.paths[path] = {}
          }

          spec.paths[path][apiDef.method.toLowerCase()] = {
            summary: apiDef.name,
            description: apiDef.description,
            responses: {
              '200': {
                description: '成功',
              },
            },
          }
        }
      })
    })

    let content = ''
    let filename = 'openapi'

    switch (openapiSettings.outputFormat) {
      case 'json':
        content = JSON.stringify(spec, null, 2)
        filename += '.json'
        break
      case 'yaml':
        content = JSON.stringify(spec, null, 2)
        filename += '.yaml'
        break
      case 'xml':
        content = JSON.stringify(spec, null, 2)
        filename += '.xml'
        break
      default:
        content = JSON.stringify(spec, null, 2)
        filename += '.json'
    }

    const blob = new Blob([content], { type: 'application/json' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = filename
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
    URL.revokeObjectURL(url)

    ElMessage.success('OpenAPI规范文件生成成功')
  } catch (error) {
    logger.error('生成OpenAPI规范文件失败:', error)
    ElMessage.error('生成OpenAPI规范文件失败')
  }
}

onMounted(() => {
  loadPlatforms()
})
</script>

<style scoped>
.push-time-hint {
  font-size: 12px;
  color: #909399;
}
</style>
