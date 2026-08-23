<template>
  <el-container class="main-layout">
    <!-- 顶部导航栏 -->
    <el-header :class="['top-header', { 'top-nav-mode': layoutMode === 'topnav' }]">
      <div class="header-content">
        <!-- Logo + 布局切换 -->
        <div class="header-left">
          <div class="logo">
            <el-icon class="logo-icon"><Van /></el-icon>
            <span class="logo-text">CarpTMS</span>
          </div>

          <!-- 布局模式切换按钮 -->
          <el-tooltip
            :content="layoutMode === 'sidebar' ? '切换到顶部导航' : '切换到侧边栏'"
            placement="bottom"
          >
            <el-button circle size="small" class="layout-toggle-btn" @click="toggleLayoutMode">
              <el-icon>
                <Fold v-if="layoutMode === 'sidebar'" />
                <Expand v-else />
              </el-icon>
            </el-button>
          </el-tooltip>

          <!-- 顶部导航菜单（仅 topnav 模式显示） -->
          <nav v-if="layoutMode === 'topnav'" class="top-nav-menu">
            <el-menu
              :default-active="currentRoute"
              mode="horizontal"
              :ellipsis="false"
              class="horizontal-menu"
              @select="handleMenuSelect"
            >
              <el-menu-item index="/home">
                <el-icon><Monitor /></el-icon>
                首页
              </el-menu-item>

              <el-sub-menu index="dashboards">
                <template #title>数据大屏</template>
                <el-menu-item index="/realtime">货运运输数据大屏</el-menu-item>
                <el-menu-item index="/safety-dashboard">企业运营安全大屏</el-menu-item>
                <el-menu-item index="/global-dashboard">全域安全数据大屏</el-menu-item>
                <el-menu-item index="/dashboard">业务管理数据大屏</el-menu-item>
                <el-menu-item index="/system-monitor">系统监控</el-menu-item>
              </el-sub-menu>

              <el-sub-menu index="business-group">
                <template #title>业务管理</template>
                <el-menu-item index="/business/orders">
                  <el-icon><Operation /></el-icon>
                  订单管理
                </el-menu-item>
                <el-menu-item index="/business/logistics">物流跟踪</el-menu-item>
                <el-menu-item index="/business/drivers">司机管理</el-menu-item>
                <el-menu-item index="/business/finance">财务管理</el-menu-item>
                <el-menu-item index="/business/scheduling">排班管理</el-menu-item>
              </el-sub-menu>

              <el-sub-menu index="operation-group">
                <template #title>运营中心</template>
                <el-menu-item index="/dispatch-center">调度中心</el-menu-item>
                <el-menu-item index="/alarm-center">处警中心</el-menu-item>
              </el-sub-menu>

              <el-sub-menu index="supervision-group">
                <template #title>监管中心</template>
                <el-menu-item index="/supervision/track-playback">轨迹回放</el-menu-item>
                <el-menu-item index="/supervision/video-center">视频中心</el-menu-item>
                <el-menu-item index="/supervision/vehicle-jobs">车辆作业</el-menu-item>
                <el-menu-item index="/supervision/transport-statistics">运输统计</el-menu-item>
                <el-menu-item index="/supervision/event-query">事件查询</el-menu-item>
              </el-sub-menu>

              <el-sub-menu index="reports-group">
                <template #title>数据报表</template>
                <el-menu-item index="/reports">报表中心</el-menu-item>
                <el-menu-item index="/reports/status">状态查询</el-menu-item>
                <el-sub-menu index="reports-special-group">
                  <template #title>专项报表</template>
                  <el-menu-item index="/reports/vehicle-operation">车辆运营</el-menu-item>
                  <el-menu-item index="/reports/speeding">超速报表</el-menu-item>
                  <el-menu-item index="/reports/overload">超载报表</el-menu-item>
                  <el-menu-item index="/reports/area-statistics">区域统计</el-menu-item>
                  <el-menu-item index="/reports/vehicle-job">车辆作业</el-menu-item>
                  <el-menu-item index="/reports/transport-job">运输作业</el-menu-item>
                  <el-menu-item index="/reports/loading-job">装载作业</el-menu-item>
                  <el-menu-item index="/reports/unloading-job">卸载作业</el-menu-item>
                  <el-menu-item index="/reports/fleet-job">车队作业</el-menu-item>
                  <el-menu-item index="/reports/fuel-consumption">油耗报表</el-menu-item>
                  <el-menu-item index="/reports/file-records">文件记录</el-menu-item>
                </el-sub-menu>
              </el-sub-menu>

              <el-sub-menu index="settings-group">
                <template #title>系统设置</template>
                <!-- Group 1: Device & Vehicle (core operational assets) -->
                <el-sub-menu index="settings-devices">
                  <template #title>车辆设备</template>
                  <el-menu-item index="/settings/devices/vehicles">车辆管理</el-menu-item>
                  <el-menu-item index="/settings/location">位置管理</el-menu-item>
                  <el-menu-item index="/settings/devices/port-status">端口状态</el-menu-item>
                  <el-menu-item index="/settings/devices/terminal-tools">终端工具</el-menu-item>
                  <el-menu-item index="/settings/devices/calibration">标定管理</el-menu-item>
                </el-sub-menu>
                <!-- Group 2: Organization (permission foundation) -->
                <el-sub-menu index="settings-org">
                  <template #title>组织机构</template>
                  <el-menu-item index="/settings/organization/users">用户管理</el-menu-item>
                  <el-menu-item index="/settings/organization/roles">角色管理</el-menu-item>
                  <el-menu-item index="/settings/organization/departments">部门管理</el-menu-item>
                  <el-menu-item index="/settings/organization/vehicle-teams">车队管理</el-menu-item>
                  <el-menu-item index="/settings/organization/units">组织单位</el-menu-item>
                </el-sub-menu>
                <!-- Group 3: System Config (global settings) -->
                <el-sub-menu index="settings-system">
                  <template #title>系统配置</template>
                  <el-menu-item index="/settings">基础设置</el-menu-item>
                  <el-menu-item index="/settings/disaster-recovery">灾备管理</el-menu-item>
                </el-sub-menu>
              </el-sub-menu>

              <el-menu-item index="/help">
                <el-icon><Document /></el-icon>
                帮助
              </el-menu-item>
            </el-menu>
          </nav>
        </div>

        <!-- 用户信息和操作 -->
        <div class="header-right">
          <el-tooltip content="刷新数据" placement="bottom">
            <el-button circle @click="handleRefresh">
              <el-icon><Refresh /></el-icon>
            </el-button>
          </el-tooltip>
          <el-dropdown>
            <div class="user-dropdown">
              <el-avatar :size="32" :src="userAvatar" />
              <span class="username">{{ username }}</span>
            </div>
            <template #dropdown>
              <el-dropdown-menu>
                <el-dropdown-item>个人信息</el-dropdown-item>
                <el-dropdown-item divided @click="handleUserMenuLogout">退出登录</el-dropdown-item>
              </el-dropdown-menu>
            </template>
          </el-dropdown>
        </div>
      </div>
    </el-header>

    <el-container class="body-container">
      <!-- 左侧边栏菜单（仅 sidebar 模式显示） -->
      <el-aside v-if="layoutMode === 'sidebar'" width="200px" class="sidebar-menu">
        <el-menu
          :default-active="currentRoute"
          class="side-menu"
          mode="vertical"
          background-color="#304156"
          text-color="#bfcbd9"
          active-text-color="#409eff"
          :collapse-transition="false"
          @select="handleMenuSelect"
        >
          <!-- 首页 -->
          <el-menu-item v-if="hasPermission('dashboard')" index="/home">
            <el-icon><Monitor /></el-icon>
            <span>首页</span>
          </el-menu-item>

          <!-- 数据大屏（平铺子项） -->
          <el-menu-item v-if="hasPermission('dashboard')" index="/realtime">
            <el-icon><Monitor /></el-icon>
            <span>货运运输数据大屏</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('dashboard')" index="/safety-dashboard">
            <span>企业运营安全大屏</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('dashboard')" index="/global-dashboard">
            <span>全域安全数据大屏</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('dashboard')" index="/dashboard">
            <span>业务管理数据大屏</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('dashboard')" index="/system-monitor">
            <el-icon><Monitor /></el-icon>
            <span>系统监控</span>
          </el-menu-item>

          <!-- 业务管理（平铺子项） -->
          <el-menu-item v-if="hasPermission('order_manage')" index="/business/orders">
            <el-icon><Operation /></el-icon>
            <span>订单管理</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('order_manage')" index="/business/logistics">
            <span>物流跟踪</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('driver_manage')" index="/business/drivers">
            <span>司机管理</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('finance_manage')" index="/business/finance">
            <span>财务管理</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('driver_manage')" index="/business/scheduling">
            <span>排班管理</span>
          </el-menu-item>

          <!-- 运营中心（平铺子项） -->
          <el-menu-item v-if="hasPermission('dashboard')" index="/dispatch-center">
            <el-icon><Operation /></el-icon>
            <span>调度中心</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('dashboard')" index="/alarm-center">
            <span>处警中心</span>
          </el-menu-item>

          <!-- 监管中心（平铺子项） -->
          <el-menu-item v-if="hasPermission('vehicle_manage')" index="/supervision/track-playback">
            <el-icon><Monitor /></el-icon>
            <span>轨迹回放</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('vehicle_manage')" index="/supervision/video-center">
            <span>视频中心</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('vehicle_manage')" index="/supervision/vehicle-jobs">
            <span>车辆作业</span>
          </el-menu-item>
          <el-menu-item
            v-if="hasPermission('vehicle_manage')"
            index="/supervision/transport-statistics"
          >
            <span>运输统计</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('vehicle_manage')" index="/supervision/event-query">
            <span>事件查询</span>
          </el-menu-item>

          <!-- 数据报表（平铺子项） -->
          <el-menu-item v-if="hasPermission('reports')" index="/reports">
            <el-icon><Document /></el-icon>
            <span>报表中心</span>
          </el-menu-item>
          <el-menu-item v-if="hasPermission('reports')" index="/reports/status">
            <span>状态查询</span>
          </el-menu-item>
          <el-sub-menu v-if="hasPermission('reports')" index="sidebar-reports-special">
            <template #title><span>专项报表</span></template>
            <el-menu-item index="/reports/vehicle-operation">车辆运营</el-menu-item>
            <el-menu-item index="/reports/speeding">超速报表</el-menu-item>
            <el-menu-item index="/reports/overload">超载报表</el-menu-item>
            <el-menu-item index="/reports/area-statistics">区域统计</el-menu-item>
            <el-menu-item index="/reports/vehicle-job">车辆作业</el-menu-item>
            <el-menu-item index="/reports/transport-job">运输作业</el-menu-item>
            <el-menu-item index="/reports/loading-job">装载作业</el-menu-item>
            <el-menu-item index="/reports/unloading-job">卸载作业</el-menu-item>
            <el-menu-item index="/reports/fleet-job">车队作业</el-menu-item>
            <el-menu-item index="/reports/fuel-consumption">油耗报表</el-menu-item>
            <el-menu-item index="/reports/file-records">文件记录</el-menu-item>
          </el-sub-menu>

          <!-- System Settings (grouped by stability & routing efficiency) -->
          <!-- Group 1: Device & Vehicle -->
          <el-sub-menu v-if="hasPermission('vehicle_manage')" index="sidebar-settings-devices">
            <template #title>
              <el-icon><Setting /></el-icon>
              <span>车辆设备</span>
            </template>
            <el-menu-item index="/settings/devices/vehicles">车辆管理</el-menu-item>
            <el-menu-item index="/settings/location">位置管理</el-menu-item>
            <el-menu-item index="/settings/devices/port-status">端口状态</el-menu-item>
            <el-menu-item index="/settings/devices/terminal-tools">终端工具</el-menu-item>
            <el-menu-item index="/settings/devices/calibration">标定管理</el-menu-item>
          </el-sub-menu>
          <!-- Group 2: Organization -->
          <el-sub-menu v-if="hasPermission('organization_manage')" index="sidebar-settings-org">
            <template #title><span>组织机构</span></template>
            <el-menu-item index="/settings/organization/users">用户管理</el-menu-item>
            <el-menu-item index="/settings/organization/roles">角色管理</el-menu-item>
            <el-menu-item index="/settings/organization/departments">部门管理</el-menu-item>
            <el-menu-item index="/settings/organization/vehicle-teams">车队管理</el-menu-item>
            <el-menu-item index="/settings/organization/units">组织单位</el-menu-item>
          </el-sub-menu>
          <!-- Group 3: System Config -->
          <el-sub-menu v-if="hasPermission('system_settings')" index="sidebar-settings-system">
            <template #title><span>系统配置</span></template>
            <el-menu-item index="/settings">基础设置</el-menu-item>
            <el-menu-item index="/settings/disaster-recovery">灾备管理</el-menu-item>
          </el-sub-menu>

          <!-- 帮助 -->
          <el-menu-item index="/help">
            <el-icon><Document /></el-icon>
            <span>帮助</span>
          </el-menu-item>
        </el-menu>
      </el-aside>

      <!-- 右侧主内容 -->
      <el-container class="content-container">
        <!-- 面包屑导航 -->
        <el-breadcrumb class="breadcrumb" separator-class="el-icon-arrow-right">
          <el-breadcrumb-item v-for="(item, index) in breadcrumbItems" :key="index">
            <router-link v-if="item.path" :to="item.path">{{ item.title }}</router-link>
            <span v-else>{{ item.title }}</span>
          </el-breadcrumb-item>
        </el-breadcrumb>

        <!-- 主内容区 -->
        <el-main class="main-content">
          <router-view />
        </el-main>
      </el-container>
    </el-container>

    <!-- 页脚信息（含 WebSocket 状态） -->
    <el-footer height="36px" class="layout-footer">
      <div class="footer-content">
        <span>© 2026 CarpTMS - 车联网运输管理系统 | 版本: 1.2.0 (v14 JT1078端口统一)</span>
        <span class="footer-divider">|</span>
        <!-- WebSocket 连接状态 -->
        <span class="ws-inline-status">
          <span class="ws-dot" :class="wsStatusClass" :title="wsStatusText">
            {{ wsStatusIcon }}
          </span>
          <span :class="['ws-label', wsStatusClass]">{{ wsStatusText }}</span>
        </span>
        <span class="footer-divider">|</span>
        <!-- 心跳状态 -->
        <span class="ws-hb-inline">
          <span>❤️ 心跳:</span>
          <span>↑{{ wsHbPings }}</span>
          /
          <span class="hb-success">↓{{ wsHbPongs }}</span>
          <span v-if="wsHbFailures > 0" class="hb-error">✕{{ wsHbFailures }}</span>
          <span :class="['hb-quality', wsHbQualityClass]">{{ wsHbQuality }}%</span>
        </span>
        <el-button link size="small" class="footer-toggle-btn" @click="toggleWsCollapse">
          {{ showWsDetails ? '收起' : '展开' }}
        </el-button>
      </div>

      <!-- 展开时的详细状态行 -->
      <div v-if="showWsDetails" class="footer-detail-row">
        <span>
          消息:
          <strong>{{ wsMessageCount }}</strong>
        </span>
        <span class="detail-sep">|</span>
        <span>
          队列:
          <strong :class="{ 'text-danger': wsQueueLength > 0 }">{{ wsQueueLength }}</strong>
        </span>
        <span class="detail-sep">|</span>
        <span>
          运行:
          <strong>{{ wsUptimeFormatted }}</strong>
        </span>
        <span class="detail-sep">|</span>
        <span>
          重连:
          <strong>{{ wsStats.reconnectAttempts }}</strong>
        </span>
      </div>
    </el-footer>
  </el-container>
</template>

<script setup lang="ts">
import { ref, reactive, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { ElMessage } from 'element-plus'
import {
  Van,
  Monitor,
  Document,
  Setting,
  Refresh,
  Operation,
  Fold,
  Expand,
} from '@element-plus/icons-vue'
import { useAuthStore } from '@/stores/useAuthStore'
import logger from '@/utils/logger'
import { getUnifiedCommunicationService } from '@/services/unifiedCommunicationService'

// 动态导入API
interface AuthApi {
  login: (username: string, password: string) => Promise<unknown>
  logout: () => Promise<unknown>
  getCurrentUser: (id: number) => Promise<unknown>
}

let authApi: AuthApi | null = null
async function importApi() {
  if (!authApi) {
    const module = await import('@/api')
    authApi = module.authApi
  }
  return authApi
}

const router = useRouter()
const route = useRoute()
const authStore = useAuthStore()

// 权限检查：用户是否有指定权限
function hasPermission(permission: string): boolean {
  // 无权限信息时默认显示所有菜单（兼容旧数据）
  if (!authStore.user?.permissions || authStore.user.permissions.length === 0) {
    return true
  }
  return authStore.user.permissions.includes(permission)
}

const username = ref('Admin')
const userAvatar = ref('')
const userId = ref(0)

// 布局模式：sidebar（侧边栏）| topnav（顶部导航），持久化到 localStorage
const layoutMode = ref<'sidebar' | 'topnav'>(
  (localStorage.getItem('layoutMode') as 'sidebar' | 'topnav') || 'topnav',
)
const toggleLayoutMode = () => {
  layoutMode.value = layoutMode.value === 'sidebar' ? 'topnav' : 'sidebar'
  localStorage.setItem('layoutMode', layoutMode.value)
}

// WebSocket 内联状态（页脚显示）
const showWsDetails = ref(false)
const wsStats = reactive({
  state: 'disconnected' as string,
  isConnected: false,
  reconnectAttempts: 0,
})
const wsHbPings = ref(0)
const wsHbPongs = ref(0)
const wsHbFailures = ref(0)
const wsHbQuality = ref('100')
const wsMessageCount = ref(0)
const wsUptime = ref(0) // 秒
const wsQueueLength = ref(0)
let wsUptimeTimer: number | null = null

// WebSocket 计算属性
const wsStatusClass = computed(() => {
  if (wsStats.isConnected) return 'ws-connected'
  if (wsStats.state === 'connecting' || wsStats.state === 'reconnecting') return 'ws-connecting'
  return 'ws-disconnected'
})

const wsStatusText = computed(() => {
  const m: Record<string, string> = {
    connected: '已连接',
    connecting: '连接中',
    reconnecting: '重连中',
    disconnected: '已断开',
    error: '错误',
  }
  return m[wsStats.state] || wsStats.state
})

const wsStatusIcon = computed(
  () =>
    ({ connected: '●', connecting: '◐', reconnecting: '◑', disconnected: '○', error: '✕' })[
      wsStats.state
    ] || '○',
)

const wsHbQualityClass = computed(() => {
  const q = parseFloat(wsHbQuality.value)
  return q >= 90 ? 'hb-q-good' : q >= 70 ? 'hb-q-warn' : 'hb-q-bad'
})

const wsUptimeFormatted = computed(() => {
  const s = wsUptime.value
  if (s < 60) return `${s}秒`
  if (s < 3600) return `${Math.floor(s / 60)}分${s % 60}秒`
  return `${Math.floor(s / 3600)}时${Math.floor((s % 3600) / 60)}分`
})

function toggleWsCollapse() {
  showWsDetails.value = !showWsDetails.value
}

function refreshWsStatus() {
  const svc = getUnifiedCommunicationService()
  if (!svc) return
  const s = svc.getStats()
  Object.assign(wsStats, s)
}

function startWsMonitoring() {
  refreshWsStatus()
  const svc = getUnifiedCommunicationService()
  if (!svc) return

  // 监听连接事件
  svc.on('connected', () => {
    refreshWsStatus()
  })
  svc.on('disconnected', () => {
    refreshWsStatus()
  })
  svc.on('error', () => {
    refreshWsStatus()
  })

  // 监听消息计数
  svc.on('message', () => {
    wsMessageCount.value++
  })

  // 运行时间计时器
  wsUptimeTimer = window.setInterval(() => {
    if (wsStats.isConnected) wsUptime.value++
  }, 1000)

  // 定期同步心跳统计（从服务获取）
  setInterval(() => {
    const s = svc.getStats()
    if (s) Object.assign(wsStats, s)
  }, 5000)
}

// 面包屑导航数据
const breadcrumbItems = ref<{ title: string; path?: string }[]>([])

const currentRoute = computed(() => {
  // 构建完整的路由路径（包括查询参数）用于菜单激活
  let fullPath = route.path
  if (Object.keys(route.query).length > 0) {
    const params = new URLSearchParams(route.query as Record<string, string>)
    fullPath += `?${params.toString()}`
  }
  return fullPath
})

// 计算面包屑导航
const updateBreadcrumb = () => {
  const path = route.path
  const items: { title: string; path?: string }[] = []

  // 数据大屏类页面：不以"首页"为父级，直接以"数据大屏"为根
  const dashboardPaths = [
    '/realtime',
    '/safety-dashboard',
    '/global-dashboard',
    '/dashboard',
    '/system-monitor',
  ]
  const isDashboardPage = dashboardPaths.includes(path)

  if (path === '/home') {
    items.push({ title: '首页' })
  } else if (!isDashboardPage) {
    // 非首页、非数据大屏页面：不添加"首页"前缀，以一级菜单为根
  }

  if (path.startsWith('/business/')) {
    items.push({ title: '业务管理', path: '/business' })
    if (path.includes('/business/orders')) {
      items.push({ title: '订单管理' })
    } else if (path.includes('/business/logistics')) {
      items.push({ title: '物流跟踪' })
    } else if (path.includes('/business/drivers')) {
      items.push({ title: '司机管理' })
    } else if (path.includes('/business/finance')) {
      items.push({ title: '财务管理' })
    }
  } else if (path.startsWith('/settings/')) {
    // 判断是否是基础设置页面（SettingsContainer）的子路由
    const settingsChildRoutes = [
      'SystemSettings',
      'ServiceMonitor',
      'OrgSettings',
      'GroupTemplateConfig',
    ]
    const isSettingsContainerChild = settingsChildRoutes.includes(route.name as string)

    if (isSettingsContainerChild || path === '/settings') {
      // 基础设置页面及其标签页
      items.push({ title: '系统设置', path: '/settings' })
      items.push({ title: '基础设置' })
      if (route.name === 'ServiceMonitor') {
        items.push({ title: '服务监测' })
      } else if (route.name === 'OrgSettings') {
        items.push({ title: '组织设置' })
      } else if (route.name === 'GroupTemplateConfig') {
        items.push({ title: '组织模板' })
      }
    } else {
      // 其他系统设置子页面
      items.push({ title: '系统设置', path: '/settings' })
      if (path.includes('/settings/location')) {
        items.push({ title: '位置管理', path: '/settings/location' })
      } else if (path.includes('/settings/devices')) {
        items.push({ title: '设备管理', path: '/settings/devices' })
        if (path.includes('/settings/devices/vehicles')) {
          items.push({ title: '车辆管理' })
        } else if (path.includes('/settings/devices/port-status')) {
          items.push({ title: '端口状态' })
        } else if (path.includes('/settings/devices/terminal-tools')) {
          items.push({ title: '终端工具' })
        } else if (path.includes('/settings/devices/calibration')) {
          items.push({ title: '标定管理' })
        }
      } else if (path.includes('/settings/organization')) {
        items.push({ title: '组织机构', path: '/settings/organization' })
        if (path.includes('/settings/organization/users')) {
          items.push({ title: '用户管理' })
        } else if (path.includes('/settings/organization/roles')) {
          items.push({ title: '角色管理' })
        } else if (path.includes('/settings/organization/departments')) {
          items.push({ title: '部门管理' })
        } else if (path.includes('/settings/organization/vehicle-teams')) {
          items.push({ title: '车队管理' })
        } else if (path.includes('/settings/organization/units')) {
          items.push({ title: '组织单位' })
        }
      } else if (path.includes('/settings/disaster-recovery')) {
        items.push({ title: '灾备管理' })
      }
    }
  } else if (path.startsWith('/supervision/')) {
    items.push({ title: '监管中心', path: '/supervision' })
    if (path.includes('/supervision/track-playback')) {
      items.push({ title: '轨迹回放' })
    } else if (path.includes('/supervision/video-center')) {
      items.push({ title: '视频中心' })
    } else if (path.includes('/supervision/load-analysis')) {
      items.push({ title: '载重分析' })
    } else if (path.includes('/supervision/calibration')) {
      items.push({ title: '载重标定' })
    } else if (path.includes('/supervision/vehicle-jobs')) {
      items.push({ title: '车辆作业' })
    } else if (path.includes('/supervision/transport-statistics')) {
      items.push({ title: '运输统计' })
    } else if (path.includes('/supervision/event-query')) {
      items.push({ title: '事件查询' })
    }
  } else if (path.startsWith('/reports/')) {
    items.push({ title: '数据报表', path: '/reports' })
    if (path.includes('/reports/status')) {
      items.push({ title: '状态查询' })
    } else if (path.includes('/reports/file-record')) {
      items.push({ title: '文件记录报表' })
    } else if (path.includes('/reports/area-statistics')) {
      items.push({ title: '区域统计报表' })
    } else if (path.includes('/reports/fleet-job')) {
      items.push({ title: '车队作业报表' })
    } else if (path.includes('/reports/fuel-consumption')) {
      items.push({ title: '燃油消耗报表' })
    } else if (path.includes('/reports/vehicle-operation')) {
      items.push({ title: '车辆运营报表' })
    } else if (path.includes('/reports/vehicle-job')) {
      items.push({ title: '车辆作业报表' })
    } else if (path.includes('/reports/unloading-job')) {
      items.push({ title: '卸载作业报表' })
    } else if (path.includes('/reports/transport-job')) {
      items.push({ title: '运输作业报表' })
    } else if (path.includes('/reports/speeding')) {
      items.push({ title: '超速报表' })
    } else if (path.includes('/reports/overload')) {
      items.push({ title: '超载报表' })
    } else if (path.includes('/reports/loading-job')) {
      items.push({ title: '装载作业报表' })
    }
  } else if (path === '/alarm-center') {
    items.push({ title: '运营中心', path: '/operation-group' })
    items.push({ title: '处警中心' })
  } else if (path === '/dispatch-center') {
    items.push({ title: '运营中心', path: '/operation-group' })
    items.push({ title: '调度中心' })
  } else if (path === '/realtime') {
    items.push({ title: '数据大屏', path: '/realtime-group' })
    items.push({ title: '货运运输数据大屏' })
  } else if (path === '/safety-dashboard') {
    items.push({ title: '数据大屏', path: '/realtime-group' })
    items.push({ title: '企业运营安全大屏' })
  } else if (path === '/global-dashboard') {
    items.push({ title: '数据大屏', path: '/realtime-group' })
    items.push({ title: '全域安全数据大屏' })
  } else if (path === '/dashboard') {
    items.push({ title: '数据大屏', path: '/realtime-group' })
    items.push({ title: '业务管理数据大屏' })
  } else if (path === '/system-monitor') {
    items.push({ title: '数据大屏', path: '/realtime-group' })
    items.push({ title: '系统监控' })
  } else if (path === '/help') {
    items.push({ title: '帮助' })
  } else if (path === '/tracking') {
    items.push({ title: '实时追踪' })
  } else if (path === '/communication-settings') {
    items.push({ title: '通信设置' })
  } else if (path === '/history') {
    items.push({ title: '历史数据' })
  }

  breadcrumbItems.value = items
}

const handleMenuSelect = async (index: string) => {
  logger.debug('菜单点击，准备跳转到:', index)
  logger.debug('当前路由:', route.path)

  // 分离路径和查询参数
  let targetPath = index
  const query: Record<string, string> = {}

  if (index.includes('?')) {
    const [path, queryString] = index.split('?')
    targetPath = path
    if (queryString) {
      const params = new URLSearchParams(queryString)
      for (const [key, value] of params) {
        query[key] = value
      }
    }
  }

  // 检查是否是同一页面
  const isSamePage = targetPath === route.path

  // 如果是同一页面但查询参数不同，仍需跳转
  if (isSamePage) {
    const currentQueryString = new URLSearchParams(route.query as Record<string, string>).toString()
    const newQueryString = new URLSearchParams(query).toString()
    if (currentQueryString === newQueryString) {
      logger.debug('已经在当前页面，无需跳转')
      return
    }
  }

  try {
    // 构建路由参数
    const routeConfig = Object.keys(query).length > 0 ? { path: targetPath, query } : targetPath

    // 使用push进行路由跳转
    await router.push(routeConfig)
    logger.debug('路由跳转成功:', index)
  } catch (error: unknown) {
    logger.error('路由跳转失败:', error)
    // 忽略重复导航错误
    if (
      error &&
      typeof error === 'object' &&
      'name' in error &&
      error.name === 'NavigationDuplicated'
    ) {
      logger.debug('重复导航，忽略')
      return
    }
    // 其他错误显示提示
    if (error && typeof error === 'object' && 'message' in error) {
      ElMessage.error(`跳转失败: ${String(error.message)}`)
    }
  }
}

const fetchCurrentUser = async () => {
  // 从localStorage获取用户ID和token
  const userInfoStr = localStorage.getItem('userInfo')
  let parsedUserId = 0

  if (userInfoStr) {
    try {
      const userInfo = JSON.parse(userInfoStr)
      logger.debug('从localStorage获取的用户信息:', userInfo)
      parsedUserId = userInfo.user_id || 1
      userId.value = parsedUserId
      username.value = userInfo.username
    } catch (e) {
      logger.error('Failed to parse user info:', e)
      // 如果解析失败，设置默认用户ID
      parsedUserId = 1
      userId.value = parsedUserId
    }
  } else {
    // 如果没有userInfo，设置默认用户ID
    parsedUserId = 1
    userId.value = parsedUserId
  }

  // 调用API获取用户信息，无论userId是否大于0
  try {
    const authApi = await importApi()
    logger.debug('调用authApi.getCurrentUser，用户ID:', parsedUserId)
    const response = await authApi.getCurrentUser(parsedUserId)
    logger.debug('获取用户信息响应:', response)
    const responseRecord = (response ?? {}) as Record<string, unknown>
    // 兼容多层包裹：{data:{data}} / {data} / 直接返回 user
    const inner = (responseRecord.data ?? responseRecord) as Record<string, unknown>
    const userData = (inner.data as Record<string, unknown> | undefined) ?? inner
    if (userData) {
      // 直接使用返回的userData，因为authApi.getCurrentUser现在直接返回data部分
      username.value = String(userData.username ?? '')
      // 保存用户信息到localStorage
      localStorage.setItem('userInfo', JSON.stringify(userData))
      logger.debug('保存用户信息:', userData)
    }
  } catch (e) {
    logger.error('Failed to fetch user info:', e)
  }
}

const handleLogout = async () => {
  try {
    // 调用 API 登出（通知后端清除 session/HttpOnly Cookie）
    const authApi = await importApi()
    await authApi.logout()
  } catch (error) {
    // 忽略登出 API 错误，因为即使 API 失败，我们也需要清除本地状态
    logger.warn('登出 API 调用失败，继续清除本地状态:', error)
  }

  // 调用 store 中的 logout 函数（必须 await 确保异步完成）
  await authStore.logout()

  // 清除本地存储中的相关数据
  localStorage.removeItem('token')
  localStorage.removeItem('userInfo')
  localStorage.removeItem('access_token')
  localStorage.removeItem('refresh_token')
  localStorage.removeItem('userId')
  localStorage.removeItem('user') // Pinia store 存储的用户信息
  localStorage.removeItem('autoLogin') // 彻底移除而非设为 false

  // 清除 sessionStorage 中的相关数据
  sessionStorage.removeItem('access_token')
  sessionStorage.removeItem('refresh_token')

  // 清除 cookie（尝试所有可能的 domain/path 组合）
  const cookieKeys = ['access_token', 'refresh_token', 'auth_check']
  const paths = ['/', '/#', '/login']
  cookieKeys.forEach((key) => {
    paths.forEach((path) => {
      document.cookie = `${key}=; path=${path}; expires=Thu, 01 Jan 1970 00:00:00 UTC; SameSite=Lax`
    })
    // 不带 path 的兜底
    document.cookie = `${key}=; expires=Thu, 01 Jan 1970 00:00:00 UTC`
  })

  ElMessage.success('退出登录成功')

  // 使用 replace + nextTick 确保路由守卫在状态清完后才执行
  // 用 window.location 强制跳转，绕过 Vue Router 守卫的 isAuthenticated 检查
  window.location.hash = '#/login'
}

const handleRefresh = () => {
  ElMessage.success('数据已刷新')
}

// 监听路由变化，更新面包屑
watch(
  () => route.path,
  () => {
    updateBreadcrumb()
  },
  { immediate: true },
)

onMounted(async () => {
  // 只有在已登录状态下才调用fetchCurrentUser()函数
  const token = localStorage.getItem('access_token')
  if (token) {
    await fetchCurrentUser()
  }
  // 初始化面包屑
  updateBreadcrumb()
  // 启动 WebSocket 页脚状态监控
  startWsMonitoring()
})

onBeforeUnmount(() => {
  if (wsUptimeTimer) clearInterval(wsUptimeTimer)
})

// 用户下拉菜单的登出处理
const handleUserMenuLogout = () => {
  handleLogout()
}
</script>

<style scoped>
.main-layout {
  height: 100vh;
  display: flex;
  flex-direction: column;
}

/* 顶部导航栏（简洁版） */
.top-header {
  background: #fff;
  box-shadow: 0 1px 4px rgba(0, 21, 41, 0.08);
  padding: 0;
  height: auto;
  line-height: 60px;
  z-index: 100;
}

/* 顶部导航模式：header 加高容纳菜单 */
.top-header.top-nav-mode {
  line-height: normal;
}

.header-content {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 24px;
  height: 60px;
}

/* header 左侧区域（Logo + 切换按钮 + 顶部菜单） */
.header-left {
  display: flex;
  align-items: center;
  gap: 12px;
  flex: 1;
  min-width: 0;
}

/* Logo */
.logo {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: bold;
  font-size: 18px;
  color: #303133;
}

.logo-icon {
  font-size: 24px;
  color: #409eff;
}

.logo-text {
  font-size: 18px;
  font-weight: bold;
  color: #303133;
}

/* 右侧用户信息和操作 */
.header-right {
  display: flex;
  align-items: center;
  gap: 16px;
}

.user-dropdown {
  display: flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
}

.username {
  color: #303133;
  font-size: 14px;
}

/* 布局模式切换按钮 */
.layout-toggle-btn {
  border-color: #dcdfe6;
  color: #606266;
}
.layout-toggle-btn:hover {
  color: #409eff;
  border-color: #409eff;
}

/* 顶部导航菜单容器 */
.top-nav-menu {
  flex: 1;
  margin-left: 8px;
}

.top-nav-menu .horizontal-menu {
  border-bottom: none !important;
  background: transparent;
  height: 60px;
}

.top-nav-menu .horizontal-menu .el-menu-item {
  height: 58px;
  line-height: 58px;
  font-size: 13px;
  border-bottom: 2px solid transparent;
}

.top-nav-menu .horizontal-menu .el-sub-menu__title {
  height: 58px;
  line-height: 58px;
  font-size: 13px;
  border-bottom: 2px solid transparent;
}

.top-nav-menu .horizontal-menu .el-menu-item.is-active,
.top-nav-menu .horizontal-menu .el-sub-menu.is-active > .el-sub-menu__title {
  border-bottom-color: #409eff;
  color: #409eff;
}

/* 主体区域容器（侧边栏+内容） */
.body-container {
  flex: 1;
  display: flex;
  overflow: hidden;
}

/* 左侧边栏菜单 */
.sidebar-menu {
  background: #304156;
  overflow-y: auto;
  overflow-x: hidden;
  box-shadow: 2px 0 6px rgba(0, 21, 41, 0.15);
}

.side-menu {
  border-right: none;
  height: 100%;
}

.side-menu .el-menu-item {
  height: 44px;
  line-height: 44px;
  font-size: 13px;
}

.side-menu .el-menu-item:hover {
  background: rgba(255, 255, 255, 0.08);
}

.side-menu .el-menu-item.is-active {
  background: rgba(64, 158, 255, 0.2);
}

/* 右侧内容容器 */
.content-container {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

/* 面包屑 */
.breadcrumb {
  padding: 10px 24px;
  background: white;
  border-bottom: 1px solid #ebeef5;
  margin: 0;
  flex-shrink: 0;
}

/* 主内容区 */
.main-content {
  background: #f0f2f5;
  padding: 20px;
  overflow-y: auto;
  flex: 1;
}

/* 页脚（含内联 WebSocket 状态） */
.layout-footer {
  background: #fff;
  border-top: 1px solid #e4e7ed;
  padding: 0 24px;
  display: flex;
  flex-direction: column;
  font-size: 12px;
  color: #909399;
}

.footer-content {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 36px;
}

.footer-divider {
  color: #dcdfe6;
  user-select: none;
}

/* WebSocket 内联连接状态 */
.ws-inline-status {
  display: flex;
  align-items: center;
  gap: 3px;
}
.ws-dot {
  font-size: 11px;
}
.ws-connected {
  color: #67c23a;
}
.ws-connecting {
  color: #e6a23c;
}
.ws-disconnected {
  color: #c0c4cc;
}
.ws-label {
  font-weight: 500;
}

/* 心跳内联 */
.ws-hb-inline {
  display: flex;
  align-items: center;
  gap: 2px;
  font-size: 11px;
}
.hb-success {
  color: #67c23a;
  font-weight: 600;
}
.hb-error {
  color: #f56c6c;
  font-weight: 600;
}
.hb-quality {
  padding: 0 4px;
  border-radius: 8px;
  font-weight: 600;
  font-size: 10px;
}
.hb-q-good {
  color: #67c23a;
  background: #f0f9eb;
}
.hb-q-warn {
  color: #e6a23c;
  background: #fdf6ec;
}
.hb-q-bad {
  color: #f56c6c;
  background: #fef0f0;
}

/* 展开/收起按钮 */
.footer-toggle-btn {
  font-size: 10px !important;
  padding: 1px 6px !important;
  color: #909399 !important;
}
.footer-toggle-btn:hover {
  color: #409eff !important;
}

/* 展开时的详情行 */
.footer-detail-row {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 4px 0;
  border-top: 1px dashed #ebeef5;
  font-size: 11px;
  color: #909399;
}
.detail-sep {
  color: #dcdfe6;
}
.text-danger {
  color: #f56c6c;
}
</style>
