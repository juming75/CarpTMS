/**
 * CarpTMS 客户端
 *
 * 封装与 CarpTMS 后端 REST API 的交互，自动注入 JWT Bearer Token。
 */

import type {
  ApiResponseEnvelope,
  AuthResponse,
  CommandResponse,
  Jt808Command,
  Location,
  PaginatedResponse,
  PaginationParams,
  StreamUrl,
  TrajectoryPoint,
  TrajectoryResult,
  UpdateVehicleRequest,
  Vehicle,
} from './types';

/** SDK 内部错误 */
export class CarpTMSError extends Error {
  /** HTTP 状态码 */
  public readonly statusCode: number;
  /** 后端返回的错误信息 */
  public readonly detail: string;

  constructor(message: string, statusCode: number, detail?: string) {
    super(message);
    this.name = 'CarpTMSError';
    this.statusCode = statusCode;
    this.detail = detail ?? message;
  }
}

/**
 * CarpTMS 客户端
 *
 * @example
 * ```ts
 * const client = new CarpTMSClient('http://115.231.221.70:8082');
 * await client.login('admin', 'password');
 * const vehicles = await client.getVehicles({ page: 1, page_size: 20 });
 * ```
 */
export class CarpTMSClient {
  private readonly baseUrl: string;
  private token: string | undefined;

  /**
   * @param baseUrl 后端基础地址，如 http://115.231.221.70:8082
   * @param token 可选的预设 JWT 访问令牌
   */
  constructor(baseUrl: string, token?: string) {
    // 去除尾部斜杠，避免拼接出双斜杠
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.token = token;
  }

  /** 设置访问令牌（登录后自动调用，也可手动注入） */
  public setToken(token: string): void {
    this.token = token;
  }

  /** 获取当前访问令牌 */
  public getToken(): string | undefined {
    return this.token;
  }

  /**
   * 用户登录
   * POST /api/auth/login
   */
  public async login(username: string, password: string): Promise<AuthResponse> {
    const resp = await this.request<AuthResponse>('POST', '/api/auth/login', {
      username,
      password,
    });
    // 登录成功后自动保存 access_token
    if (resp.access_token) {
      this.token = resp.access_token;
    }
    return resp;
  }

  /**
   * 获取车辆列表（分页）
   * GET /api/vehicles
   */
  public async getVehicles(
    params?: PaginationParams,
  ): Promise<PaginatedResponse<Vehicle>> {
    const query = this.buildQuery(params);
    return this.request<PaginatedResponse<Vehicle>>(
      'GET',
      `/api/vehicles${query}`,
    );
  }

  /**
   * 获取单个车辆详情
   * GET /api/vehicles/{id}
   */
  public async getVehicle(id: number): Promise<Vehicle> {
    return this.request<Vehicle>('GET', `/api/vehicles/${id}`);
  }

  /**
   * 更新车辆信息
   * PUT /api/vehicles/{id}
   */
  public async updateVehicle(
    id: number,
    data: UpdateVehicleRequest,
  ): Promise<Vehicle> {
    return this.request<Vehicle>('PUT', `/api/vehicles/${id}`, data);
  }

  /**
   * 获取车辆实时位置
   * GET /api/bff/vehicles/{vehicleId}/location
   */
  public async getVehicleLocation(vehicleId: number): Promise<Location> {
    return this.request<Location>(
      'GET',
      `/api/bff/vehicles/${vehicleId}/location`,
    );
  }

  /**
   * 获取视频流播放地址
   * GET /api/video/streams/{terminalNo}/play?channel={channelId}
   */
  public async getVideoStream(
    terminalNo: string,
    channelId: number,
  ): Promise<StreamUrl> {
    return this.request<StreamUrl>(
      'GET',
      `/api/video/streams/${encodeURIComponent(terminalNo)}/play?channel=${channelId}`,
    );
  }

  /**
   * 下发 JT808 指令
   * POST /api/jt808/command
   */
  public async sendCommand(
    terminalNo: string,
    command: Omit<Jt808Command, 'terminal_no'>,
  ): Promise<CommandResponse> {
    const body: Jt808Command = { terminal_no: terminalNo, ...command };
    return this.request<CommandResponse>('POST', '/api/jt808/command', body);
  }

  /**
   * 查询历史轨迹
   * GET /api/trajectory/{terminalNo}?start_time=&end_time=
   *
   * @returns 轨迹点数组（从 TrajectoryResult.points 中提取）
   */
  public async getTrajectory(
    terminalNo: string,
    startTime: string,
    endTime: string,
  ): Promise<TrajectoryPoint[]> {
    const path =
      `/api/trajectory/${encodeURIComponent(terminalNo)}` +
      `?start_time=${encodeURIComponent(startTime)}` +
      `&end_time=${encodeURIComponent(endTime)}`;
    const result = await this.request<TrajectoryResult>('GET', path);
    return result.points ?? [];
  }

  /**
   * 统一请求方法
   *
   * 自动注入 Authorization 头，并解包后端 ApiResponse 信封（{ code, message, data }）。
   * 若响应不含信封字段，则原样返回。
   */
  private async request<T>(
    method: string,
    path: string,
    body?: unknown,
  ): Promise<T> {
    const url = `${this.baseUrl}${path}`;
    const headers: Record<string, string> = {
      'Content-Type': 'application/json',
    };
    if (this.token) {
      headers['Authorization'] = `Bearer ${this.token}`;
    }

    const init: RequestInit = { method, headers };
    if (body !== undefined && method.toUpperCase() !== 'GET') {
      init.body = JSON.stringify(body);
    }

    let resp: Response;
    try {
      resp = await fetch(url, init);
    } catch (err) {
      throw new CarpTMSError(
        `网络请求失败: ${err instanceof Error ? err.message : String(err)}`,
        0,
      );
    }

    if (!resp.ok) {
      const text = await resp.text().catch(() => '');
      throw new CarpTMSError(
        `HTTP ${resp.status} ${resp.statusText}`,
        resp.status,
        text,
      );
    }

    const json: unknown = await resp.json().catch(() => undefined);
    return this.unwrap<T>(json);
  }

  /**
   * 解包 ApiResponse 信封
   *
   * 后端大部分接口返回 { code, message, data }，部分接口（如轨迹、视频质量统计）
   * 直接返回业务数据。此处做兼容处理。
   */
  private unwrap<T>(json: unknown): T {
    if (
      json !== null &&
      typeof json === 'object' &&
      'code' in json &&
      'data' in json
    ) {
      const env = json as ApiResponseEnvelope<T>;
      if (env.code !== 200) {
        throw new CarpTMSError(
          env.message || `业务错误码: ${env.code}`,
          env.code,
        );
      }
      return env.data;
    }
    return json as T;
  }

  /** 将参数对象序列化为 query string */
  private buildQuery(params?: object): string {
    if (!params) return '';
    const search = new URLSearchParams();
    for (const [key, value] of Object.entries(params)) {
      if (value !== undefined && value !== null) {
        search.append(key, String(value));
      }
    }
    const qs = search.toString();
    return qs ? `?${qs}` : '';
  }
}
