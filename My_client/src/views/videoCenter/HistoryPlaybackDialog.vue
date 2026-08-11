<template>
  <el-dialog v-model="visible" :title="`${vehicleName} - 历史回放`" width="680px">
    <el-form :inline="true" label-width="80px" style="margin-bottom: 16px">
      <el-form-item label="开始时间">
        <el-date-picker
          v-model="startTime"
          type="datetime"
          format="YYYY-MM-DD HH:mm:ss"
          value-format="YYYY-MM-DD HH:mm:ss"
          placeholder="选择开始时间"
        />
      </el-form-item>
      <el-form-item label="结束时间">
        <el-date-picker
          v-model="endTime"
          type="datetime"
          format="YYYY-MM-DD HH:mm:ss"
          value-format="YYYY-MM-DD HH:mm:ss"
          placeholder="选择结束时间"
        />
      </el-form-item>
      <el-form-item>
        <el-button type="primary" @click="loadHistoryRecordings">查询录像</el-button>
      </el-form-item>
    </el-form>

    <div v-if="recordings.length > 0" style="max-height: 350px; overflow-y: auto">
      <el-table :data="recordings" :highlight-current-row="true" @row-click="selectRecording">
        <el-table-column prop="start_time" label="开始时间" width="180" />
        <el-table-column prop="end_time" label="结束时间" width="180" />
        <el-table-column prop="duration_seconds" label="时长(秒)" width="100" />
        <el-table-column
          label="大小(MB)"
          width="100"
          :formatter="(row: RecordingMeta) => (row.file_size_bytes / 1024 / 1024).toFixed(2)"
        />
        <el-table-column label="操作" width="80">
          <template #default="scope">
            <el-button
              type="primary"
              size="small"
              @click="selectAndPlay(scope.row as RecordingMeta)"
            >
              播放
            </el-button>
          </template>
        </el-table-column>
      </el-table>
    </div>
    <div v-else class="empty-tip">
      <el-icon :size="48" style="color: #ccc">
        <VideoCamera />
      </el-icon>
      <p>暂无录像文件</p>
    </div>

    <template #footer>
      <el-button @click="visible = false">关闭</el-button>
      <el-button type="primary" :disabled="!selectedRecording" @click="playRecording">
        开始播放
      </el-button>
    </template>
  </el-dialog>
</template>

<script setup lang="ts">
import { ref, computed } from 'vue'
import { ElMessage } from 'element-plus'
import { VideoCamera } from '@element-plus/icons-vue'
import { videoApi, type RecordingMeta } from '@/api'
import logger from '@/utils/logger'

/** 从 VideoCenter 抽离的历史回放对话框（巨型文件治理第三轮） */

interface Props {
  modelValue: boolean
  /** 目标车辆显示名 */
  vehicleName: string
  /** 录像所属流 ID（后端按 stream_id 精确过滤；未知时不传，退化为时间过滤） */
  streamId?: string
}

const props = withDefaults(defineProps<Props>(), {
  streamId: '',
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  /** 请求父组件在视频槽位中播放该 HLS 流 */
  (e: 'play', payload: { playlistUrl: string; streamId: string; name: string }): void
}>()

const visible = computed({
  get: () => props.modelValue,
  set: (value: boolean) => emit('update:modelValue', value),
})

const startTime = ref('')
const endTime = ref('')
const recordings = ref<RecordingMeta[]>([])
const selectedRecording = ref<RecordingMeta | null>(null)

/** 打开对话框时重置查询状态 */
function reset() {
  startTime.value = ''
  endTime.value = ''
  recordings.value = []
  selectedRecording.value = null
}

/** 'YYYY-MM-DD HH:mm:ss' → RFC3339（后端 DateTime::parse_from_rfc3339 要求） */
function toRfc3339(local: string): string | undefined {
  if (!local) return undefined
  const date = new Date(local.replace(' ', 'T'))
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString()
}

async function loadHistoryRecordings() {
  try {
    const params: { stream_id?: string; start_time?: string; end_time?: string } = {}
    if (props.streamId) {
      params.stream_id = props.streamId
    }
    const start = toRfc3339(startTime.value)
    const end = toRfc3339(endTime.value)
    if (start) params.start_time = start
    if (end) params.end_time = end

    const response = await videoApi.getRecordings(params)
    recordings.value = response?.recordings || []
    if (recordings.value.length === 0) {
      ElMessage.info('该车辆暂无录像文件')
    }
  } catch (error) {
    logger.error('获取录像列表失败:', error)
    ElMessage.error('获取录像列表失败')
  }
}

function selectRecording(recording: RecordingMeta) {
  selectedRecording.value = recording
}

/** 选中并播放（原内联双语句在 prettier 换行格式化后丢失分号，收敛为方法） */
function selectAndPlay(recording: RecordingMeta) {
  selectRecording(recording)
  playRecording()
}

async function playRecording() {
  if (!selectedRecording.value) {
    ElMessage.warning('请选择录像文件')
    return
  }

  try {
    const response = await videoApi.startHistoryPlayback({
      recording_id: selectedRecording.value.id,
    })

    if (response?.playlist_url) {
      visible.value = false
      emit('play', {
        playlistUrl: response.playlist_url,
        streamId: response.stream_id,
        name: props.vehicleName,
      })
    }
  } catch (error) {
    logger.error('播放录像失败:', error)
    ElMessage.error('播放录像失败')
  }
}

defineExpose({ reset })
</script>

<style scoped>
.empty-tip {
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 24px 0;
  color: #999;
}
</style>
