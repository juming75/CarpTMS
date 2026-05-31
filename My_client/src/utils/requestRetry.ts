import type { AxiosRequestConfig, AxiosError } from 'axios';
import { api } from '@/services/apiClient';
import { logger } from '@/utils/logger';

const MAX_RETRIES = 3;
const BASE_DELAY = 1000;

interface RetryConfig {
  maxRetries?: number;
  baseDelay?: number;
  retryableStatusCodes?: number[];
}

const DEFAULT_RETRY_STATUS_CODES = [500, 502, 503, 504];

function isNetworkError(error: AxiosError): boolean {
  return !error.response && Boolean(error.code);
}

function isRetryableError(error: AxiosError, retryableStatusCodes: number[]): boolean {
  if (isNetworkError(error)) {
    return true;
  }

  if (error.response) {
    const status = error.response.status;
    return retryableStatusCodes.includes(status);
  }

  return false;
}

function getDelay(attempt: number, baseDelay: number): number {
  return baseDelay * Math.pow(2, attempt);
}

export async function retryRequest<T>(
  requestConfig: AxiosRequestConfig,
  config: RetryConfig = {}
): Promise<T> {
  const maxRetries = config.maxRetries ?? MAX_RETRIES;
  const baseDelay = config.baseDelay ?? BASE_DELAY;
  const retryableStatusCodes = config.retryableStatusCodes ?? DEFAULT_RETRY_STATUS_CODES;

  let lastError: AxiosError | null = null;

  for (let attempt = 0; attempt <= maxRetries; attempt++) {
    try {
      const response = await api.request<T>(requestConfig);
      return response;
    } catch (error) {
      lastError = error as AxiosError;

      if (attempt >= maxRetries || !isRetryableError(lastError, retryableStatusCodes)) {
        throw lastError;
      }

      const delay = getDelay(attempt, baseDelay);
      logger.warn(
        `[RequestRetry] 请求失败，${delay}ms 后重试 (${attempt + 1}/${maxRetries})`,
        { url: requestConfig.url, method: requestConfig.method, status: lastError.response?.status }
      );

      await new Promise((resolve) => setTimeout(resolve, delay));
    }
  }

  throw lastError;
}

type PendingRequest = {
  config: AxiosRequestConfig;
  resolve: (value: unknown) => void;
  reject: (reason: unknown) => void;
};

const pendingRequests: PendingRequest[] = [];

export function queueRequest(config: AxiosRequestConfig): Promise<unknown> {
  return new Promise((resolve, reject) => {
    pendingRequests.push({ config, resolve, reject });
    logger.info('[RequestRetry] 请求已加入离线队列', { url: config.url });
  });
}

export async function replayPendingRequests(): Promise<void> {
  if (pendingRequests.length === 0) return;

  logger.info(`[RequestRetry] 开始重放 ${pendingRequests.length} 个离线请求`);

  const requests = [...pendingRequests];
  pendingRequests.length = 0;

  for (const { config, resolve, reject } of requests) {
    try {
      const response = await api.request(config);
      resolve(response);
    } catch (error) {
      reject(error);
    }
  }

  logger.info('[RequestRetry] 离线请求重放完成');
}

export function getPendingRequestCount(): number {
  return pendingRequests.length;
}

export { isNetworkError, isRetryableError };
