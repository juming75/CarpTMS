import { createRouter, createWebHashHistory, type RouteRecordRaw } from 'vue-router'
import Layout from '@/layout/MainLayout.vue'
import { isAuthenticated, getUserRoles } from '@/services/authService'
import logger from '@/utils/logger'

// 角色枚举（与后端 permissions.rs 对齐）
const ROLES = {
  ADMIN: 'admin',
  OPERATOR: 'operator',
  VIEWER: 'viewer',
} as const

// 敏感路由需要管理员权限
const ADMIN_ONLY_ROUTES = ['SystemSettings', 'ServiceMonitor', 'OrgSettings', 'GroupTemplateConfig']
// 运营路由需要 operator 及以上权限
const OPS_REQUIRED_ROUTES = ['Driver', 'Finance', 'TerminalTools', 'Scheduling']

const routes = [
  {
    path: '/login',
    name: 'Login',
    component: () => import('@/views/Login.vue'),
  },
  {
    path: '/',
    component: Layout,
    redirect: '/home',
    children: [
      {
        path: 'home',
        name: 'Home',
        component: () => import('@/views/MapWindow.vue'),
      },
      {
        path: 'realtime',
        name: 'RealTimeMonitor',
        component: () => import('@/views/RealTimeMonitor.vue'),
      },
      {
        path: 'dashboard',
        name: 'Dashboard',
        component: () => import('@/views/Dashboard.vue'),
      },
      {
        path: 'safety-dashboard',
        name: 'SafetyDashboard',
        component: () => import('@/views/monitoring/SafetyMonitorDashboard.vue'),
      },
      {
        path: 'global-dashboard',
        name: 'GlobalDashboard',
        component: () => import('@/views/monitoring/GlobalSafetyDashboard.vue'),
      },
      {
        path: 'system-monitor',
        name: 'SystemMonitor',
        component: () => import('@/views/SystemMonitor.vue'),
        meta: { title: '系统监控', icon: 'Monitor' },
      },
      {
        path: 'business/orders',
        name: 'Orders',
        component: () => import('@/views/Order.vue'),
      },
      {
        path: 'business/vehicles',
        name: 'VehicleManage',
        component: () => import('@/views/VehicleManage.vue'),
      },
      {
        path: 'business/drivers',
        name: 'Driver',
        component: () => import('@/views/Driver.vue'),
      },
      {
        path: 'business/finance',
        name: 'Finance',
        component: () => import('@/views/Finance.vue'),
      },
      {
        path: 'business/logistics',
        name: 'Logistics',
        component: () => import('@/views/Logistics.vue'),
      },
      {
        path: 'business/scheduling',
        name: 'Scheduling',
        component: () => import('@/views/Scheduling.vue'),
      },
      {
        path: 'alarm-center',
        name: 'AlarmCenter',
        component: () => import('@/views/AlarmCenter.vue'),
      },
      {
        path: 'supervision/track-playback',
        name: 'TrackPlayback',
        component: () => import('@/views/TrackPlayback.vue'),
      },
      {
        path: 'supervision/video-center',
        name: 'VideoCenter',
        component: () => import('@/views/VideoCenter.vue'),
      },
      {
        path: 'supervision/load-analysis',
        name: 'LoadAnalysis',
        component: () => import('@/views/LoadAnalysis.vue'),
      },
      {
        path: 'supervision/calibration',
        name: 'Calibration',
        component: () => import('@/views/Calibration.vue'),
      },
      {
        path: 'supervision/vehicle-jobs',
        name: 'VehicleJobs',
        component: () => import('@/views/supervision/VehicleJobs.vue'),
      },
      {
        path: 'supervision/transport-statistics',
        name: 'TransportStatistics',
        component: () => import('@/views/supervision/TransportStatistics.vue'),
      },
      {
        path: 'supervision/load-analysis',
        name: 'LoadAnalysis',
        component: () => import('@/views/LoadAnalysis.vue'),
      },
      {
        path: 'supervision/calibration',
        name: 'Calibration',
        component: () => import('@/views/Calibration.vue'),
      },
      {
        path: 'reports',
        name: 'Reports',
        component: () => import('@/views/Reports.vue'),
      },
      {
        path: 'reports/status',
        name: 'StatusReports',
        component: () => import('@/views/StatusQuery.vue'),
      },
      // 专项报表子页（对接后端 /api/reports/* 扩展端点）
      {
        path: 'reports/vehicle-job',
        name: 'VehicleJobReport',
        component: () => import('@/views/reports/VehicleJobReport.vue'),
      },
      {
        path: 'reports/transport-job',
        name: 'TransportJobReport',
        component: () => import('@/views/reports/TransportJobReport.vue'),
      },
      {
        path: 'reports/loading-job',
        name: 'LoadingJobReport',
        component: () => import('@/views/reports/LoadingJobReport.vue'),
      },
      {
        path: 'reports/unloading-job',
        name: 'UnloadingJobReport',
        component: () => import('@/views/reports/UnloadingJobReport.vue'),
      },
      {
        path: 'reports/fleet-job',
        name: 'FleetJobReport',
        component: () => import('@/views/reports/FleetJobReport.vue'),
      },
      {
        path: 'reports/speeding',
        name: 'SpeedingReport',
        component: () => import('@/views/reports/SpeedingReport.vue'),
      },
      {
        path: 'reports/overload',
        name: 'OverloadReport',
        component: () => import('@/views/reports/OverloadReport.vue'),
      },
      {
        path: 'reports/fuel-consumption',
        name: 'FuelConsumptionReport',
        component: () => import('@/views/reports/FuelConsumptionReport.vue'),
      },
      {
        path: 'reports/vehicle-operation',
        name: 'VehicleOperationReport',
        component: () => import('@/views/reports/VehicleOperationReport.vue'),
      },
      {
        path: 'reports/area-statistics',
        name: 'AreaStatisticsReport',
        component: () => import('@/views/reports/AreaStatisticsReport.vue'),
      },
      {
        path: 'reports/file-records',
        name: 'FileRecordReport',
        component: () => import('@/views/reports/FileRecordReport.vue'),
      },
      {
        path: 'history',
        name: 'HistoryData',
        component: () => import('@/views/HistoryData.vue'),
      },
      {
        path: 'tracking',
        name: 'Tracking',
        component: () => import('@/views/tracking.vue'),
      },
      {
        path: 'communication-settings',
        name: 'CommunicationSettings',
        component: () => import('@/views/CommunicationSettings.vue'),
      },
      {
        path: 'settings',
        name: 'Settings',
        component: () => import('@/components/settings/SettingsContainer.vue'),
        children: [
          {
            path: 'general',
            name: 'SystemSettings',
            component: () => import('@/components/settings/SystemSettings.vue'),
          },
          {
            path: 'monitor',
            name: 'ServiceMonitor',
            component: () => import('@/components/settings/ServiceMonitor.vue'),
          },
          {
            path: 'organization',
            name: 'OrgSettings',
            component: () => import('@/views/organization/OrganizationSettings.vue'),
          },
          {
            path: 'group-template',
            name: 'GroupTemplateConfig',
            component: () => import('@/views/organization/GroupTemplateConfig.vue'),
          },
        ],
      },
      {
        path: 'settings/location',
        name: 'LocationSettings',
        component: () => import('@/views/Location.vue'),
      },
      {
        path: 'settings/devices/terminal-tools',
        name: 'TerminalTools',
        component: () => import('@/views/device/TerminalTool.vue'),
      },
      {
        path: 'settings/devices/vehicles',
        name: 'VehicleManageSettings',
        component: () => import('@/views/VehicleManage.vue'),
      },
      {
        path: 'settings/devices/port-status',
        name: 'PortStatus',
        component: () => import('@/views/device/PortStatus.vue'),
      },
      {
        path: 'settings/devices/calibration',
        name: 'CalibrationSettings',
        component: () => import('@/views/Calibration.vue'),
      },
      {
        path: 'settings/organization/units',
        name: 'OrganizationUnitManage',
        component: () => import('@/views/organization/OrganizationUnitManage.vue'),
      },
      {
        path: 'settings/organization/departments',
        name: 'DepartmentManage',
        component: () => import('@/views/organization/DepartmentManage.vue'),
      },
      {
        path: 'settings/organization/roles',
        name: 'RoleManage',
        component: () => import('@/views/organization/RoleManage.vue'),
      },
      {
        path: 'settings/organization/users',
        name: 'UserManage',
        component: () => import('@/views/organization/UserManage.vue'),
      },
      {
        path: 'settings/organization/vehicle-teams',
        name: 'VehicleTeamManage',
        component: () => import('@/views/organization/VehicleTeamManage.vue'),
      },
      {
        path: 'settings/disaster-recovery',
        name: 'DisasterRecovery',
        component: () => import('@/views/DisasterRecovery.vue'),
      },
      {
        path: 'dispatch-center',
        name: 'DispatchCenter',
        component: () => import('@/views/UnifiedDispatch.vue'),
      },
      {
        path: 'help',
        name: 'Help',
        component: () => import('@/views/Help.vue'),
      },
    ],
  },
]

const router = createRouter({
  history: createWebHashHistory(),
  routes: routes as RouteRecordRaw[],
})

router.beforeEach((to, _from, next) => {
  // 登录页面：已登录用户跳转首页
  if (to.path === '/login') {
    if (isAuthenticated()) {
      next({ path: '/home' })
      return
    }
    next()
    return
  }

  // 其他页面：检查认证
  if (!isAuthenticated()) {
    next({ path: '/login', query: { redirect: to.fullPath } })
    return
  }

  // 角色权限检查
  const routeName = to.name as string
  const userRoles = getUserRoles()

  // 调试日志
  logger.debug(`[Router] 跳转检查: path=${to.path}, name=${routeName}, roles=${userRoles}`)

  // 访问 /settings 时默认跳转到基础设置（替代原路由 redirect，避免干扰 settings/* 子路由）
  if (to.path === '/settings') {
    next({ name: 'SystemSettings' })
    return
  }

  // 车辆管理和车辆设备路由 - 所有已登录用户可访问
  const PUBLIC_VEHICLE_ROUTES = ['VehicleManage', 'VehicleManageSettings']

  if (PUBLIC_VEHICLE_ROUTES.includes(routeName)) {
    logger.debug(`[Router] 路由 ${routeName} 是公共路由，允许访问`)
    next()
    return
  }

  if (ADMIN_ONLY_ROUTES.includes(routeName)) {
    if (!userRoles.includes(ROLES.ADMIN)) {
      console.warn(
        `[Router] 路由 ${routeName} 需要管理员权限，当前角色: ${userRoles.join(', ')}，重定向到首页`,
      )
      next({ path: '/home' })
      return
    }
  }

  if (OPS_REQUIRED_ROUTES.includes(routeName)) {
    if (!userRoles.includes(ROLES.ADMIN) && !userRoles.includes(ROLES.OPERATOR)) {
      console.warn(
        `[Router] 路由 ${routeName} 需要运营或管理员权限，当前角色: ${userRoles.join(', ')}，重定向到首页`,
      )
      next({ path: '/home' })
      return
    }
  }

  next()
})

export default router
