<template>
  <el-dialog
    :model-value="visible"
    :title="getDialogTitle()"
    width="700px"
    @update:model-value="$emit('update:visible', $event)"
  >
    <!-- 电子围栏表单 -->
    <el-form v-if="type === 'fence'" ref="formRef" :model="formData" label-width="120px">
      <el-form-item label="围栏名称" required>
        <el-input v-model="formData.fence_name" placeholder="请输入围栏名称" />
      </el-form-item>
      <el-form-item label="围栏类型" required>
        <el-select v-model="formData.fence_type" placeholder="请选择围栏类型">
          <el-option label="圆形" value="circle" />
          <el-option label="多边形" value="polygon" />
          <el-option label="矩形" value="rectangle" />
        </el-select>
      </el-form-item>
      <!-- 圆形围栏：地图选点 -->
      <el-form-item v-if="formData.fence_type === 'circle'" label="围栏范围">
        <MapPicker
          mode="circle"
          :initial-lat="formData.center_latitude"
          :initial-lng="formData.center_longitude"
          :initial-radius="formData.radius"
          height="320px"
          :show-search="true"
          @update="onFenceUpdate"
        />
        <div v-if="formData.center_latitude && formData.center_longitude" class="coord-readonly">
          纬度: {{ formData.center_latitude?.toFixed(7) }} 经度:
          {{ formData.center_longitude?.toFixed(7) }} 半径: {{ formData.radius || 0 }}m
        </div>
      </el-form-item>
      <el-form-item v-if="formData.fence_type === 'circle'" label="围栏地址">
        <el-input
          v-model="formData.address"
          placeholder="点击地图选点后自动填充，或手动输入围栏所在地址"
        />
      </el-form-item>
      <!-- 多边形/矩形：提示暂用坐标输入（后续可扩展地图画图） -->
      <el-form-item v-if="formData.fence_type !== 'circle'" label="顶点坐标">
        <el-alert type="info" :closable="false" show-icon style="margin-bottom: 8px">
          多边形/矩形模式请在下方手动输入顶点坐标，或切换为「圆形」使用地图画图
        </el-alert>
        <el-input
          v-model="formData.polygon_points"
          type="textarea"
          :rows="3"
          placeholder="[[lng1,lat1],[lng2,lat2],...]"
        />
      </el-form-item>
      <el-form-item label="状态">
        <el-switch v-model="formData.status" active-value="active" inactive-value="inactive" />
      </el-form-item>
      <el-form-item label="描述">
        <el-input v-model="formData.description" type="textarea" :rows="3" />
      </el-form-item>
    </el-form>

    <!-- 位置表单：地图选点 -->
    <el-form v-else-if="type === 'position'" ref="formRef" :model="formData" label-width="120px">
      <el-form-item label="位置名称" required>
        <el-input v-model="formData.place_name" placeholder="请输入位置名称" />
      </el-form-item>
      <el-form-item label="选择位置" required>
        <MapPicker
          mode="point"
          :initial-lat="formData.latitude"
          :initial-lng="formData.longitude"
          height="300px"
          @update="onPositionUpdate"
        />
      </el-form-item>
      <el-form-item label="地址">
        <el-input v-model="formData.address" placeholder="点击地图后自动填充，也可手动输入" />
      </el-form-item>
      <el-form-item label="描述">
        <el-input v-model="formData.description" type="textarea" :rows="3" />
      </el-form-item>
    </el-form>

    <!-- 地点表单：地图选点 -->
    <el-form v-else-if="type === 'place'" ref="formRef" :model="formData" label-width="120px">
      <el-form-item label="地点名称" required>
        <el-input v-model="formData.place_name" placeholder="请输入地点名称" />
      </el-form-item>
      <el-form-item label="地址" required>
        <el-input v-model="formData.address" placeholder="请输入详细地址" />
      </el-form-item>
      <el-form-item label="联系人">
        <el-input v-model="formData.contact_person" placeholder="请输入联系人姓名" />
      </el-form-item>
      <el-form-item label="联系电话">
        <el-input v-model="formData.contact_phone" placeholder="请输入联系电话" />
      </el-form-item>
      <el-form-item label="联系邮箱">
        <el-input v-model="formData.contact_email" placeholder="请输入联系邮箱" />
      </el-form-item>
      <el-form-item label="选择位置">
        <MapPicker
          mode="point"
          :initial-lat="formData.latitude"
          :initial-lng="formData.longitude"
          height="280px"
          @update="onPlaceUpdate"
        />
      </el-form-item>
      <el-form-item label="描述">
        <el-input v-model="formData.description" type="textarea" :rows="3" />
      </el-form-item>
    </el-form>

    <!-- 路线表单：地图画线 -->
    <el-form v-else-if="type === 'route'" ref="formRef" :model="formData" label-width="120px">
      <el-form-item label="路线名称" required>
        <el-input v-model="formData.route_name" placeholder="请输入路线名称" />
      </el-form-item>
      <el-form-item label="起点" required>
        <el-row :gutter="12">
          <el-col :span="16">
            <el-input v-model="formData.start_point" placeholder="起点名称" />
          </el-col>
          <el-col :span="4">
            <el-input-number
              v-model="formData.start_latitude"
              :precision="7"
              :min="-90"
              :max="90"
              placeholder="纬度"
            />
          </el-col>
          <el-col :span="4">
            <el-input-number
              v-model="formData.start_longitude"
              :precision="7"
              :min="-180"
              :max="180"
              placeholder="经度"
            />
          </el-col>
        </el-row>
      </el-form-item>
      <el-form-item label="终点" required>
        <el-row :gutter="12">
          <el-col :span="16">
            <el-input v-model="formData.end_point" placeholder="终点名称" />
          </el-col>
          <el-col :span="4">
            <el-input-number
              v-model="formData.end_latitude"
              :precision="7"
              :min="-90"
              :max="90"
              placeholder="纬度"
            />
          </el-col>
          <el-col :span="4">
            <el-input-number
              v-model="formData.end_longitude"
              :precision="7"
              :min="-180"
              :max="180"
              placeholder="经度"
            />
          </el-col>
        </el-row>
      </el-form-item>
      <el-form-item label="绘制路线">
        <MapPicker
          mode="line"
          :initial-waypoints="parsedWaypoints"
          height="320px"
          @update="onRouteUpdate"
        />
      </el-form-item>
      <el-form-item v-show="false" label="途经点(JSON)">
        <el-input
          v-model="formData.waypoints"
          type="textarea"
          :rows="3"
          placeholder="自动从地图生成"
        />
      </el-form-item>
      <el-form-item label="距离 (km)">
        <el-input-number v-model="formData.distance" :min="0" :precision="2" />
      </el-form-item>
      <el-form-item label="预计耗时 (分钟)">
        <el-input-number v-model="formData.estimated_duration" :min="0" />
      </el-form-item>
      <el-form-item label="描述">
        <el-input v-model="formData.description" type="textarea" :rows="3" />
      </el-form-item>
    </el-form>

    <template #footer>
      <span class="dialog-footer">
        <el-button @click="$emit('update:visible', false)">取消</el-button>
        <el-button type="primary" @click="handleSave">保存</el-button>
      </span>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { ref, watch, computed } from 'vue'
import type { TypeMap } from '../../types/location'
import MapPicker, { type PickerResult } from '@/components/MapPicker.vue'

/**
 * 四种位置模式的合并表单类型
 * 原 LocationFormData 联合类型成员均带 [key: string]: unknown，
 * 属性访问会退化为 unknown，模板绑定无法通过类型检查，故在此统一建模
 */
interface UnifiedLocationFormData {
  fence_name?: string
  fence_type?: 'circle' | 'polygon' | 'rectangle'
  center_latitude?: number | null
  center_longitude?: number | null
  radius?: number | null
  place_name?: string
  latitude?: number | null
  longitude?: number | null
  address?: string
  contact_person?: string
  contact_phone?: string
  contact_email?: string
  polygon_points?: string
  route_name?: string
  start_point?: string
  start_latitude?: number | null
  start_longitude?: number | null
  end_point?: string
  end_latitude?: number | null
  end_longitude?: number | null
  waypoints?: string | null
  distance?: number | null
  estimated_duration?: number | null
  status?: 'active' | 'inactive'
  description?: string
  [key: string]: unknown
}

const props = defineProps({
  visible: Boolean,
  type: String,
  data: Object,
})

const emit = defineEmits(['update:visible', 'save'])

// 表单数据
const formData = ref<UnifiedLocationFormData>({})
const formRef = ref()

// 路线模式：解析已有途经点为 MapPicker 格式
const parsedWaypoints = computed(() => {
  if (!formData.value.waypoints) return []
  try {
    const arr = JSON.parse(formData.value.waypoints)
    return Array.isArray(arr)
      ? arr.map((wp: Record<string, unknown>) => ({
          lat: Number(wp.lat ?? wp.latitude) || 0,
          lng: Number(wp.lng ?? wp.longitude) || 0,
        }))
      : []
  } catch {
    return []
  }
})

// --- 地图选点事件处理 ---

function onPositionUpdate(result: PickerResult) {
  formData.value.latitude = result.latitude
  formData.value.longitude = result.longitude
}

function onPlaceUpdate(result: PickerResult) {
  formData.value.latitude = result.latitude
  formData.value.longitude = result.longitude
}

function onFenceUpdate(result: PickerResult) {
  formData.value.center_latitude = result.latitude
  formData.value.center_longitude = result.longitude
  if (result.radius !== undefined) {
    formData.value.radius = result.radius
  }
}

function onRouteUpdate(result: PickerResult) {
  if (result.waypoints && result.waypoints.length > 0) {
    // 将地图绘制的路线点转为 JSON 存入 waypoints 字段
    formData.value.waypoints = JSON.stringify(
      result.waypoints.map((wp) => ({ latitude: wp.lat, longitude: wp.lng })),
    )
  }
}

// 监听数据和类型变化
watch(
  () => props.data,
  (newData) => {
    if (newData) {
      formData.value = { ...newData } as UnifiedLocationFormData
    } else {
      // 初始化空表单
      if (props.type === 'fence') {
        formData.value = {
          fence_name: '',
          fence_type: 'circle',
          center_latitude: null,
          center_longitude: null,
          radius: null,
          address: '',
          status: 'active',
          description: '',
        }
      } else if (props.type === 'position') {
        formData.value = {
          place_name: '',
          latitude: 39.9042,
          longitude: 116.4074,
          address: '',
          description: '',
        }
      } else if (props.type === 'place') {
        formData.value = {
          place_name: '',
          address: '',
          contact_person: '',
          contact_phone: '',
          contact_email: '',
          latitude: null,
          longitude: null,
          description: '',
        }
      } else if (props.type === 'route') {
        formData.value = {
          route_name: '',
          start_point: '',
          start_latitude: null,
          start_longitude: null,
          end_point: '',
          end_latitude: null,
          end_longitude: null,
          waypoints: null,
          distance: null,
          estimated_duration: null,
          description: '',
        }
      }
    }
  },
  { immediate: true },
)

// 获取对话框标题
const getDialogTitle = () => {
  const prefix = props.data ? '编辑' : '新建'
  const typeMap: TypeMap = {
    fence: '电子围栏',
    position: '位置',
    place: '地点',
    route: '路线',
  }
  return `${prefix}${typeMap[props.type as keyof TypeMap] || ''}`
}

// 保存处理
const handleSave = () => {
  emit('save', props.type, formData.value)
}
</script>

<style scoped>
.dialog-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
.coord-readonly {
  font-size: 12px;
  color: #909399;
  padding: 4px 0;
}
</style>
