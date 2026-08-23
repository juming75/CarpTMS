/**
 * CarpTMS 实时 WebSocket 追踪
 *
 * 连接后端 /ws 端点，通过主题订阅接收实时位置与报警推送。
 */

import type { RealtimeAlarm, RealtimePosition } from './types';

/** 实时消息回调类型 */
export type PositionCallback = (position: RealtimePosition) => void;
export type AlarmCallback = (alarm: RealtimeAlarm) => void;
export type GenericCallback = (message: unknown) => void;

/**
 * 实时追踪客户端
 *
 * @example
 * ```ts
 * const tracker = new RealtimeTracker('ws://115.231.221.70:8082/ws', token);
 * tracker.onPosition((pos) => console.log(pos));
 * tracker.onAlarm((alarm) => console.warn(alarm));
 * await tracker.connect();
 * tracker.subscribePosition('13800138000');
 * ```
 */
export class RealtimeTracker {
  private readonly url: string;
  private readonly token?: string;
  private socket: WebSocket | undefined;
  private positionCallbacks: PositionCallback[] = [];
  private alarmCallbacks: AlarmCallback[] = [];
  private genericCallbacks: GenericCallback[] = [];

  /**
   * @param url WebSocket 地址，如 ws://115.231.221.70:8082/ws
   * @param token 可选的 JWT 访问令牌（作为查询参数 ?token= 传递）
   */
  constructor(url: string, token?: string) {
    this.url = url;
    this.token = token;
  }

  /** 连接 WebSocket */
  public connect(): Promise<void> {
    return new Promise<void>((resolve, reject) => {
      const fullUrl = this.token
        ? `${this.url}${this.url.includes('?') ? '&' : '?'}token=${encodeURIComponent(this.token)}`
        : this.url;
      this.socket = new WebSocket(fullUrl);

      this.socket.onopen = () => resolve();
      this.socket.onerror = (err) =>
        reject(new Error(`WebSocket 连接失败: ${err}`));
      this.socket.onmessage = (event) => this.handleMessage(event);
      this.socket.onclose = () => {
        this.socket = undefined;
      };
    });
  }

  /** 关闭连接 */
  public disconnect(): void {
    if (this.socket) {
      this.socket.close();
      this.socket = undefined;
    }
  }

  /** 订阅主题 */
  public subscribe(topic: string): void {
    this.send({ msg_type: 'subscribe', topic });
  }

  /** 取消订阅主题 */
  public unsubscribe(topic: string): void {
    this.send({ msg_type: 'unsubscribe', topic });
  }

  /** 订阅指定终端的实时位置 */
  public subscribePosition(terminalNo: string): void {
    this.subscribe(`position:${terminalNo}`);
  }

  /** 订阅指定终端的实时报警 */
  public subscribeAlarm(terminalNo: string): void {
    this.subscribe(`alarm:${terminalNo}`);
  }

  /** 注册位置回调 */
  public onPosition(callback: PositionCallback): void {
    this.positionCallbacks.push(callback);
  }

  /** 注册报警回调 */
  public onAlarm(callback: AlarmCallback): void {
    this.alarmCallbacks.push(callback);
  }

  /** 注册通用消息回调（所有消息都会触发） */
  public onMessage(callback: GenericCallback): void {
    this.genericCallbacks.push(callback);
  }

  /** 发送消息到 WebSocket */
  private send(message: unknown): void {
    if (this.socket && this.socket.readyState === WebSocket.OPEN) {
      this.socket.send(JSON.stringify(message));
    }
  }

  /** 处理收到的消息并分发到对应回调 */
  private handleMessage(event: MessageEvent): void {
    let data: unknown;
    try {
      data = JSON.parse(typeof event.data === 'string' ? event.data : '{}');
    } catch {
      data = event.data;
    }

    for (const cb of this.genericCallbacks) {
      cb(data);
    }

    if (data && typeof data === 'object') {
      const msg = data as Record<string, unknown>;
      const msgType = (msg.msg_type as string) || (msg.type as string) || '';

      if (msgType.startsWith('position') || 'latitude' in msg) {
        const pos = msg as unknown as RealtimePosition;
        for (const cb of this.positionCallbacks) cb(pos);
      } else if (msgType.startsWith('alarm') || 'alarm_type' in msg) {
        const alarm = msg as unknown as RealtimeAlarm;
        for (const cb of this.alarmCallbacks) cb(alarm);
      }
    }
  }
}
