<template>
  <div class="role-manage">
    <el-card>
      <template #header>
        <div class="card-header">
          <span>角色管理</span>
          <el-button type="primary" size="small" @click="showAddRoleDialog = true">
            <el-icon><Plus /></el-icon>
            添加角色
          </el-button>
        </div>
      </template>

      <!-- 角色列表 -->
      <el-table :data="roles" style="margin-top: 20px">
        <el-table-column prop="role_id" label="角色ID" width="80" />
        <el-table-column prop="role_name" label="角色名称" />
        <el-table-column prop="description" label="描述" min-width="200" />
        <el-table-column prop="create_time" label="创建时间" width="180" />
        <el-table-column label="操作" width="150" fixed="right">
          <template #default="scope">
            <el-button size="small" @click="handleEdit(scope.row)">
              <el-icon><Edit /></el-icon>
              编辑
            </el-button>
            <el-button size="small" type="danger" @click="handleDelete(scope.row)">
              <el-icon><Delete /></el-icon>
              删除
            </el-button>
          </template>
        </el-table-column>
      </el-table>

      <!-- 分页 -->
      <div class="pagination" style="margin-top: 20px; text-align: right">
        <el-pagination
          v-model:current-page="pagination.currentPage"
          v-model:page-size="pagination.pageSize"
          :page-sizes="[10, 20, 50, 100]"
          layout="total, sizes, prev, pager, next, jumper"
          :total="roles.length"
          @size-change="handleSizeChange"
          @current-change="handleCurrentChange"
        />
      </div>
    </el-card>

    <!-- 添加/编辑角色对话框 -->
    <el-dialog
      v-model="showAddRoleDialog"
      :title="editingRole ? '编辑角色' : '添加角色'"
      width="680px"
    >
      <el-form ref="roleFormRef" :model="editingRole" label-width="120px">
        <el-form-item label="角色名称" required>
          <el-input v-model="editingRole.role_name" placeholder="请输入角色名称" />
        </el-form-item>
        <el-form-item label="描述">
          <el-input
            v-model="editingRole.description"
            type="textarea"
            placeholder="请输入角色描述"
            :rows="3"
          />
        </el-form-item>

        <!-- 权限设置（纵向列表式，匹配实际侧边栏菜单） -->
        <el-form-item label="权限设置">
          <div class="permission-tree">
            <div v-for="group in permissionGroups" :key="group.name" class="perm-group">
              <div class="perm-group-header">
                <el-checkbox
                  :model-value="isGroupFullyChecked(group)"
                  :indeterminate="isGroupIndeterminate(group)"
                  @change="(val: boolean) => toggleGroup(group, val)"
                >
                  <span class="group-label">{{ group.name }}</span>
                </el-checkbox>
              </div>
              <div class="perm-group-items">
                <el-checkbox
                  v-for="item in group.items"
                  :key="item.key"
                  :model-value="editingRole.permissions.includes(item.key)"
                  :label="item.key"
                  @change="(val: boolean) => togglePermission(item.key, val)"
                >
                  {{ item.label }}
                </el-checkbox>
              </div>
            </div>
          </div>
        </el-form-item>
      </el-form>
      <template #footer>
        <span class="dialog-footer">
          <el-button @click="showAddRoleDialog = false">取消</el-button>
          <el-button type="primary" @click="handleSave">保存</el-button>
        </span>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Plus, Edit, Delete } from '@element-plus/icons-vue'
import api from '@/api'
import type { FormInstance } from 'element-plus'
import logger from '@/utils/logger'

// 角色类型定义
interface Role {
  role_id: number
  role_name: string
  description: string
  permissions: string[]
  create_time: string
}

// 角色数据
const roles = ref<Role[]>([])

// 分页配置
const pagination = reactive({
  currentPage: 1,
  pageSize: 10,
})

// 添加/编辑对话框
const showAddRoleDialog = ref(false)
const roleFormRef = ref<FormInstance>()
const editingRole = ref<Role>({
  role_id: 0,
  role_name: '',
  description: '',
  permissions: [],
  create_time: '',
})

// 编辑角色
const handleEdit = (role: Role) => {
  editingRole.value = { ...role, permissions: [...role.permissions] }
  showAddRoleDialog.value = true
}

// 从后端获取角色数据
const fetchRoles = async () => {
  try {
    const response: Record<string, unknown> = await api.get('/api/roles')
    let roleList: Record<string, unknown>[] = []
    if (Array.isArray(response)) {
      roleList = response
    } else if (response && Array.isArray(response.list)) {
      roleList = response.list
    } else if (response && Array.isArray(response.items)) {
      roleList = response.items
    } else if (response && Array.isArray(response.data)) {
      roleList = response.data
    }
    roles.value = roleList.map((role: Record<string, unknown>) => ({
      role_id: role.role_id as number,
      role_name: role.role_name as string,
      description: (role.description as string) || '',
      permissions: (role.permissions as string[]) || [],
      create_time: (role.created_at || role.create_time || '') as string,
    }))
  } catch (error) {
    logger.error('获取角色列表失败:', error)
    ElMessage.error('获取角色列表失败')
  }
}

// 保存角色
const handleSave = async () => {
  try {
    const roleData = {
      role_name: editingRole.value.role_name,
      description: editingRole.value.description || null,
      permissions: editingRole.value.permissions,
    }

    if (editingRole.value.role_id) {
      // 更新现有角色
      await api.put(`/api/roles/${editingRole.value.role_id}`, roleData)
      ElMessage.success('更新成功')
    } else {
      // 添加新角色
      await api.post('/api/roles', roleData)
      ElMessage.success('添加成功')
    }

    // 重新获取角色列表
    await fetchRoles()
    showAddRoleDialog.value = false
  } catch (error) {
    logger.error('保存角色失败:', error)
    ElMessage.error('保存角色失败')
  }
}

// 删除角色
const handleDelete = async (role: Role) => {
  ElMessageBox.confirm('确定要删除该角色吗？', '警告', {
    confirmButtonText: '确定',
    cancelButtonText: '取消',
    type: 'warning',
  })
    .then(async () => {
      try {
        await api.delete(`/api/roles/${role.role_id}`)
        ElMessage.success('删除成功')
        // 重新获取角色列表
        await fetchRoles()
      } catch (error) {
        logger.error('删除角色失败:', error)
        ElMessage.error('删除角色失败')
      }
    })
    .catch(() => {
      // 取消删除
    })
}

// 权限分组定义（与 MainLayout.vue 侧边栏菜单完全一致）
interface PermItem {
  key: string
  label: string
}
interface PermGroup {
  name: string
  items: PermItem[]
}

const permissionGroups: PermGroup[] = [
  {
    name: '首页',
    items: [{ key: 'home', label: '首页' }],
  },
  {
    name: '数据大屏',
    items: [
      { key: 'realtime', label: '货运运输数据大屏' },
      { key: 'safety-dashboard', label: '企业运营安全大屏' },
      { key: 'global-dashboard', label: '全域安全数据大屏' },
      { key: 'dashboard', label: '业务管理数据大屏' },
    ],
  },
  {
    name: '业务管理',
    items: [
      { key: 'business/orders', label: '订单管理' },
      { key: 'business/logistics', label: '物流跟踪' },
      { key: 'business/drivers', label: '司机管理' },
      { key: 'business/finance', label: '财务管理' },
    ],
  },
  {
    name: '运营中心',
    items: [
      { key: 'dispatch-center', label: '调度中心' },
      { key: 'alarm-center', label: '处警中心' },
    ],
  },
  {
    name: '监管中心',
    items: [
      { key: 'supervision/track-playback', label: '轨迹回放' },
      { key: 'supervision/video-center', label: '视频中心' },
      { key: 'supervision/vehicle-jobs', label: '车辆作业' },
      { key: 'supervision/transport-statistics', label: '运输统计' },
      { key: 'supervision/event-query', label: '事件查询' },
    ],
  },
  {
    name: '数据报表',
    items: [
      { key: 'reports', label: '报表中心' },
      { key: 'reports/status', label: '状态查询' },
    ],
  },
  {
    name: '系统设置 - 设备',
    items: [
      { key: 'settings/location', label: '位置管理' },
      { key: 'settings/devices/vehicles', label: '车辆管理' },
      { key: 'settings/devices/port-status', label: '端口状态' },
      { key: 'settings/devices/terminal-tools', label: '终端工具' },
      { key: 'settings/devices/calibration', label: '标定管理' },
    ],
  },
  {
    name: '系统设置 - 组织',
    items: [
      { key: 'settings/organization/users', label: '用户管理' },
      { key: 'settings/organization/roles', label: '角色管理' },
      { key: 'settings/organization/departments', label: '部门管理' },
      { key: 'settings/organization/vehicle-teams', label: '车队管理' },
      { key: 'settings/organization/units', label: '组织单位' },
    ],
  },
  {
    name: '系统设置 - 其他',
    items: [
      { key: 'settings', label: '基础设置' },
      { key: 'settings/disaster-recovery', label: '灾备管理' },
    ],
  },
  {
    name: '其他',
    items: [
      { key: 'help', label: '帮助' },
      { key: 'history', label: '历史数据' },
    ],
  },
]

// 权限操作辅助函数
const isGroupFullyChecked = (group: PermGroup): boolean => {
  return group.items.every((item) => editingRole.value.permissions.includes(item.key))
}

const isGroupIndeterminate = (group: PermGroup): boolean => {
  const checkedCount = group.items.filter((item) =>
    editingRole.value.permissions.includes(item.key),
  ).length
  return checkedCount > 0 && checkedCount < group.items.length
}

const togglePermission = (key: string, checked: boolean) => {
  if (checked) {
    if (!editingRole.value.permissions.includes(key)) {
      editingRole.value.permissions.push(key)
    }
  } else {
    editingRole.value.permissions = editingRole.value.permissions.filter((p) => p !== key)
  }
}

const toggleGroup = (group: PermGroup, checked: boolean) => {
  group.items.forEach((item) => {
    togglePermission(item.key, checked)
  })
}

// 组件加载时获取角色数据
onMounted(() => {
  fetchRoles()
})

// 分页处理
const handleSizeChange = (size: number) => {
  pagination.pageSize = size
}

const handleCurrentChange = (current: number) => {
  pagination.currentPage = current
}
</script>

<style scoped>
.role-manage {
  padding: 20px;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.permission-tree {
  border: 1px solid #e4e7ed;
  border-radius: 6px;
  max-height: 400px;
  overflow-y: auto;
  padding: 8px 0;
}

.perm-group {
  border-bottom: 1px solid #f0f0f0;
}

.perm-group:last-child {
  border-bottom: none;
}

.perm-group-header {
  background-color: #f5f7fa;
  padding: 8px 16px;
  font-weight: 600;
  font-size: 13px;
  color: #303133;
}

.group-label {
  color: #409eff;
}

.perm-group-items {
  padding: 8px 16px 8px 32px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.perm-group-items .el-checkbox {
  margin-right: 0;
}
</style>
