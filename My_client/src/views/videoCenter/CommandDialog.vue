<template>
  <el-dialog v-model="visible" title="发送指令" width="420px">
    <el-form label-width="80px">
      <el-form-item label="目标">
        <el-input :model-value="target" disabled />
      </el-form-item>
      <el-form-item label="指令类型">
        <el-select v-model="commandType" style="width: 100%">
          <el-option label="位置查询" value="position_query" />
          <el-option label="视频流请求" value="video_stream" />
          <el-option label="语音通话" value="voice_call" />
          <el-option label="文本消息" value="message" />
          <el-option label="参数设置" value="param_set" />
        </el-select>
      </el-form-item>
    </el-form>
    <template #footer>
      <el-button @click="visible = false">取消</el-button>
      <el-button type="primary" @click="confirmCommand">发送</el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { ref, computed } from 'vue'
import { ElMessage } from 'element-plus'
import { videoApi } from '@/api'
import logger from '@/utils/logger'

/** 从 VideoCenter 抽离的指令下发对话框（巨型文件治理第三轮） */

interface Props {
  modelValue: boolean
  /** 指令目标（终端号/车辆标识，用于展示与非视频类指令） */
  target: string
  /** 车辆数字 ID（视频流请求必须使用，后端据此查询终端手机号） */
  vehicleId?: number | null
}

const props = withDefaults(defineProps<Props>(), {
  vehicleId: null,
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
}>()

const visible = computed({
  get: () => props.modelValue,
  set: (value: boolean) => emit('update:modelValue', value),
})

const commandType = ref('position_query')

async function confirmCommand() {
  visible.value = false

  try {
    let apiCall: Promise<unknown>

    switch (commandType.value) {
      case 'position_query':
        apiCall = videoApi.queryPosition({ target: props.target })
        break
      case 'video_stream':
        // [P0 全链路贯通] 视频流请求必须传 vehicle_id（数字），后端据此查询终端手机号
        // 禁止 fallback 到 target（可能是手机号），否则后端无法正确查库
        if (!props.vehicleId) {
          ElMessage.error('无法获取车辆ID，请选择车辆后重试')
          return
        }
        apiCall = videoApi.requestStream({ target: String(props.vehicleId) })
        break
      case 'voice_call':
        apiCall = videoApi.startVoiceCall({ target: props.target })
        break
      case 'message':
        apiCall = videoApi.sendTextMessage({ target: props.target, message: '测试消息' })
        break
      case 'param_set':
        apiCall = videoApi.setParameters({ target: props.target })
        break
      default:
        ElMessage.error('未知指令类型')
        return
    }

    const response = (await apiCall) as { message?: string } | null
    ElMessage.success(`指令已发送: ${response?.message || '成功'}`)
  } catch (error) {
    logger.error('发送指令失败:', error)
    ElMessage.error('发送指令失败')
  }
}
</script>
