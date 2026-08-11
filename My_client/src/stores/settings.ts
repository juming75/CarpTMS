import { defineStore } from 'pinia'
import { ref } from 'vue'
import api from '@/api'
import logger from '@/utils/logger'

export const useSettingsStore = defineStore('settings', () => {
  const home_page_name = ref('车辆运营监控平台')
  const loading = ref(false)
  const error = ref<string | null>(null)

  async function load_settings() {
    loading.value = true
    error.value = null
    try {
      const response = (await api.get('/api/settings')) as Record<string, unknown>
      if (response) {
        home_page_name.value = (response.home_page_name as string) || '车辆运营监控平台'
      }
    } catch (err) {
      error.value = '加载设置失败'
      logger.error('加载设置失败:', err)
    } finally {
      loading.value = false
    }
  }

  async function loadHomePageName() {
    try {
      const response = (await api.get('/api/settings')) as Record<string, unknown>
      if (response && response.home_page_name) {
        home_page_name.value = response.home_page_name as string
      }
    } catch (err) {
      logger.error('加载首页名称失败:', err)
    }
  }

  async function save_settings() {
    loading.value = true
    error.value = null
    try {
      await api.put('/api/settings', { home_page_name: home_page_name.value })
      return true
    } catch (err) {
      error.value = '保存设置失败'
      logger.error('保存设置失败:', err)
      return false
    } finally {
      loading.value = false
    }
  }

  return {
    home_page_name,
    loading,
    error,
    load_settings,
    save_settings,
    loadHomePageName,
  }
})
