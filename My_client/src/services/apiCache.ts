import type { AxiosRequestConfig } from 'axios'

// 缓存策略类型
export type CacheStrategy = 'LRU' | 'LFU' | 'TTL' | 'FIFO'

// 缓存条目类型定义
interface CacheItem<T> {
  data: T
  timestamp: number
  ttl: number
  lastAccess: number
  accessCount: number
  creationOrder: number
}

// API缓存服务类
export class ApiCache {
  private cache: Map<string, CacheItem<unknown>> = new Map()
  private defaultTtl = 60 * 1000 // 默认缓存1分钟
  private maxSize = 100 // 最大缓存条目数
  private stats = {
    hits: 0,
    misses: 0,
    evictions: 0,
    sets: 0,
    deletes: 0,
  }
  private strategy: CacheStrategy = 'LRU'
  private creationCounter = 0
  private dependencies: Map<string, string[]> = new Map()
  private warmupKeys: Set<string> = new Set()

  // 配置缓存策略
  setStrategy(strategy: CacheStrategy): void {
    this.strategy = strategy
  }

  // 配置缓存大小
  setMaxSize(size: number): void {
    this.maxSize = size
    this.evictIfNeeded()
  }

  // 配置默认TTL
  setDefaultTtl(ttl: number): void {
    this.defaultTtl = ttl
  }

  // 生成缓存键
  private generateKey(config: AxiosRequestConfig): string {
    if (!config) {
      return 'unknown:unknown:{}:{}'
    }
    const url = config.url || ''
    const method = typeof config.method === 'string' ? config.method.toUpperCase() : 'GET'
    const params = config.params ? JSON.stringify(config.params) : ''
    const data = config.data ? JSON.stringify(config.data) : ''

    return `${method}:${url}:${params}:${data}`
  }

  // 基于策略的缓存淘汰
  private evictIfNeeded(): void {
    if (this.cache.size < this.maxSize) {
      return
    }

    let keyToEvict: string | null = null
    let minValue = Infinity

    for (const [key, item] of this.cache.entries()) {
      let value: number
      switch (this.strategy) {
        case 'LRU': // 最近最少使用
          value = item.lastAccess
          if (value < minValue) {
            minValue = value
            keyToEvict = key
          }
          break
        case 'LFU': // 最不经常使用
          value = item.accessCount
          if (value < minValue) {
            minValue = value
            keyToEvict = key
          }
          break
        case 'TTL': // 最早过期
          value = item.timestamp + item.ttl
          if (value < minValue) {
            minValue = value
            keyToEvict = key
          }
          break
        case 'FIFO': // 先进先出
          value = item.creationOrder
          if (value < minValue) {
            minValue = value
            keyToEvict = key
          }
          break
      }
    }

    if (keyToEvict) {
      this.cache.delete(keyToEvict)
      this.stats.evictions++
    }
  }

  // 清除过期缓存
  private cleanExpired(): void {
    const now = Date.now()
    for (const [key, item] of this.cache.entries()) {
      if (now - item.timestamp > item.ttl) {
        this.cache.delete(key)
      }
    }
  }

  // 注册缓存依赖关系
  registerDependency(key: string, dependsOn: string): void {
    const deps = this.dependencies.get(key) || []
    if (!deps.includes(dependsOn)) {
      deps.push(dependsOn)
      this.dependencies.set(key, deps)
    }
  }

  // 失效相关缓存
  invalidateRelated(key: string): void {
    // 失效直接匹配的缓存
    this.cache.delete(key)

    // 失效所有依赖于此键的缓存
    for (const [cacheKey, deps] of this.dependencies) {
      if (deps.includes(key)) {
        this.cache.delete(cacheKey)
        this.stats.deletes++
      }
    }

    // 移除依赖关系
    this.dependencies.delete(key)
  }

  // 设置缓存
  set<T>(config: AxiosRequestConfig, data: T, ttl?: number): void {
    this.cleanExpired()
    this.evictIfNeeded()

    const key = this.generateKey(config)
    const cacheItem: CacheItem<unknown> = {
      data,
      timestamp: Date.now(),
      ttl: ttl || this.defaultTtl,
      lastAccess: Date.now(),
      accessCount: 1,
      creationOrder: this.creationCounter++,
    }
    this.cache.set(key, cacheItem)
    this.stats.sets++
  }

  // 获取缓存
  get<T>(config: AxiosRequestConfig): T | null {
    const key = this.generateKey(config)
    const cacheItem = this.cache.get(key)

    if (!cacheItem) {
      this.stats.misses++
      return null
    }

    // 检查缓存是否过期
    if (Date.now() - cacheItem.timestamp > cacheItem.ttl) {
      this.cache.delete(key)
      this.stats.misses++
      return null
    }

    // 更新访问信息
    cacheItem.lastAccess = Date.now()
    cacheItem.accessCount++
    this.stats.hits++

    return cacheItem.data as T
  }

  // 清除指定缓存
  delete(config: AxiosRequestConfig): void {
    const key = this.generateKey(config)
    this.cache.delete(key)
  }

  // 清除所有缓存
  clear(): void {
    this.cache.clear()
  }

  // 清除特定URL前缀的缓存
  clearByUrlPrefix(prefix: string): void {
    for (const key of this.cache.keys()) {
      if (key.includes(prefix)) {
        this.cache.delete(key)
      }
    }
  }

  // 获取缓存大小
  getSize(): number {
    return this.cache.size
  }

  // 获取缓存统计信息
  getStats(): {
    hits: number
    misses: number
    hitRate: number
    size: number
    evictions: number
    sets: number
    deletes: number
    strategy: CacheStrategy
  } {
    const total = this.stats.hits + this.stats.misses
    return {
      hits: this.stats.hits,
      misses: this.stats.misses,
      hitRate: total > 0 ? parseFloat(((this.stats.hits / total) * 100).toFixed(2)) : 0,
      size: this.cache.size,
      evictions: this.stats.evictions,
      sets: this.stats.sets,
      deletes: this.stats.deletes,
      strategy: this.strategy,
    }
  }

  // 预热缓存
  warmup(configs: AxiosRequestConfig[], dataArray: unknown[]): void {
    for (let i = 0; i < configs.length; i++) {
      const key = this.generateKey(configs[i])
      this.warmupKeys.add(key)
      this.set(configs[i], dataArray[i])
    }
  }

  // 检查是否是预热键
  isWarmupKey(key: string): boolean {
    return this.warmupKeys.has(key)
  }

  // 获取缓存键列表
  getKeys(): string[] {
    return Array.from(this.cache.keys())
  }

  // 批量获取缓存
  getBatch<T>(configs: AxiosRequestConfig[]): (T | null)[] {
    return configs.map((config) => this.get<T>(config))
  }

  // 重置统计
  resetStats(): void {
    this.stats.hits = 0
    this.stats.misses = 0
    this.stats.evictions = 0
  }
}

// 创建全局API缓存实例
export const apiCache = new ApiCache()
