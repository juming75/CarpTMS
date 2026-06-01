/**
 * 统一错误处理模块测试
 */

import { describe, it, expect } from 'vitest';
import { AppError, ErrorType, ErrorCode, ErrorHandler } from './errorHandler';

describe('ErrorType', () => {
  it('should have all error types', () => {
    expect(ErrorType.SYSTEM).toBe('system');
    expect(ErrorType.DATABASE).toBe('database');
    expect(ErrorType.REDIS).toBe('redis');
    expect(ErrorType.NETWORK).toBe('network');
    expect(ErrorType.BUSINESS).toBe('business');
    expect(ErrorType.PERMISSION).toBe('permission');
    expect(ErrorType.VALIDATION).toBe('validation');
    expect(ErrorType.EXTERNAL_SERVICE).toBe('externalService');
    expect(ErrorType.RESOURCE).toBe('resource');
    expect(ErrorType.UNKNOWN).toBe('unknown');
  });
});

describe('ErrorCode', () => {
  it('should have correct error code values', () => {
    expect(ErrorCode.INTERNAL_ERROR).toBe(1000);
    expect(ErrorCode.SERVICE_UNAVAILABLE).toBe(1001);
    expect(ErrorCode.DB_CONNECTION_ERROR).toBe(2000);
    expect(ErrorCode.REDIS_CONNECTION_ERROR).toBe(3000);
    expect(ErrorCode.NETWORK_CONNECTION_ERROR).toBe(4000);
    expect(ErrorCode.BUSINESS_LOGIC_ERROR).toBe(5000);
    expect(ErrorCode.UNAUTHORIZED).toBe(6000);
    expect(ErrorCode.INVALID_PARAMETERS).toBe(7000);
    expect(ErrorCode.EXTERNAL_SERVICE_ERROR).toBe(8000);
    expect(ErrorCode.RESOURCE_EXHAUSTED).toBe(9000);
  });
});

describe('AppError', () => {
  it('should create an AppError with default values', () => {
    const error = new AppError('test error');

    expect(error.message).toBe('test error');
    expect(error.type).toBe(ErrorType.UNKNOWN);
    expect(error.severity).toBe('medium');
    expect(error.userMessage).toBe('test error');
    expect(error.timestamp).toBeInstanceOf(Date);
    expect(error.requestId).toBeDefined();
  });

  it('should create an AppError with custom values', () => {
    const error = new AppError('technical message', ErrorType.PERMISSION, 'high', {
      userMessage: '用户友好的消息',
      technicalDetails: '技术细节',
      recoverySuggestion: '恢复建议',
      errorCode: ErrorCode.UNAUTHORIZED,
    });

    expect(error.message).toBe('technical message');
    expect(error.type).toBe(ErrorType.PERMISSION);
    expect(error.severity).toBe('high');
    expect(error.userMessage).toBe('用户友好的消息');
    expect(error.technicalDetails).toBe('技术细节');
    expect(error.recoverySuggestion).toBe('恢复建议');
    expect(error.errorCode).toBe(ErrorCode.UNAUTHORIZED);
  });

  it('should convert to JSON correctly', () => {
    const error = new AppError('test error', ErrorType.SYSTEM, 'critical', {
      userMessage: '用户消息',
      errorCode: ErrorCode.INTERNAL_ERROR,
    });

    const json = error.toJSON();

    expect(json.name).toBe('AppError');
    expect(json.message).toBe('test error');
    expect(json.type).toBe(ErrorType.SYSTEM);
    expect(json.severity).toBe('critical');
    expect(json.userMessage).toBe('用户消息');
    expect(json.errorCode).toBe(ErrorCode.INTERNAL_ERROR);
  });

  it('should create from backend response', () => {
    const backendResponse = {
      code: 6000,
      message: 'Unauthorized',
      error_type: 'permission',
      error_code: 'UNAUTHORIZED',
      details: null,
      timestamp: '2026-06-01T12:00:00Z',
      request_id: 'abc123',
      recovery_suggestion: '请重新登录',
    };

    const error = AppError.fromBackendResponse(backendResponse);

    expect(error.errorCode).toBe(6000);
    expect(error.message).toBe('Unauthorized');
    expect(error.type).toBe(ErrorType.PERMISSION);
    expect(error.requestId).toBe('abc123');
    expect(error.recoverySuggestion).toBe('请重新登录');
  });

  it('should create from API response with error', () => {
    const apiResponse = {
      code: 5001,
      message: 'Not Found',
      data: null,
      error: {
        code: 5001,
        message: 'Resource not found',
        error_type: 'resource',
        error_code: 'RESOURCE_NOT_FOUND',
        details: null,
        timestamp: '2026-06-01T12:00:00Z',
      },
    };

    const error = AppError.fromApiResponse(apiResponse);

    expect(error).not.toBeNull();
    expect(error?.errorCode).toBe(5001);
    expect(error?.type).toBe(ErrorType.RESOURCE);
  });

  it('should return null when API response has no error', () => {
    const apiResponse = {
      code: 200,
      message: 'success',
      data: { items: [] },
      error: undefined,
    };

    const error = AppError.fromApiResponse(apiResponse);

    expect(error).toBeNull();
  });
});

describe('ErrorHandler', () => {
  it('should parse error type correctly', () => {
    expect(ErrorHandler.parseErrorType('permission')).toBe(ErrorType.PERMISSION);
    expect(ErrorHandler.parseErrorType('PERMISSION')).toBe(ErrorType.PERMISSION);
    expect(ErrorHandler.parseErrorType('system')).toBe(ErrorType.SYSTEM);
    expect(ErrorHandler.parseErrorType('unknown-type')).toBe(ErrorType.UNKNOWN);
  });

  it('should parse error code correctly', () => {
    expect(ErrorHandler.parseErrorCode('UNAUTHORIZED')).toBe(ErrorCode.UNAUTHORIZED);
    expect(ErrorHandler.parseErrorCode('INVALID_PARAMETERS')).toBe(ErrorCode.INVALID_PARAMETERS);
    expect(ErrorHandler.parseErrorCode('UNKNOWN_ERROR')).toBe(ErrorCode.INTERNAL_ERROR);
  });

  it('should get correct severity', () => {
    expect(ErrorHandler.getSeverity(ErrorType.SYSTEM)).toBe('critical');
    expect(ErrorHandler.getSeverity(ErrorType.DATABASE)).toBe('critical');
    expect(ErrorHandler.getSeverity(ErrorType.NETWORK)).toBe('high');
    expect(ErrorHandler.getSeverity(ErrorType.PERMISSION)).toBe('medium');
    expect(ErrorHandler.getSeverity(ErrorType.VALIDATION)).toBe('low');
    expect(ErrorHandler.getSeverity(ErrorType.BUSINESS)).toBe('low');
  });

  it('should get user message', () => {
    expect(ErrorHandler.getUserMessage(ErrorCode.UNAUTHORIZED, 'default')).toBe('请先登录');
    expect(ErrorHandler.getUserMessage(ErrorCode.TOKEN_EXPIRED, 'default')).toBe('会话已过期，请重新登录');
    expect(ErrorHandler.getUserMessage(ErrorCode.RESOURCE_NOT_FOUND, 'default')).toBe('请求的资源不存在');
    expect(ErrorHandler.getUserMessage(9999, 'fallback')).toBe('fallback');
  });

  it('should get recovery suggestion', () => {
    expect(ErrorHandler.getRecoverySuggestion(ErrorCode.UNAUTHORIZED)).toBe('请点击登录按钮重新登录');
    expect(ErrorHandler.getRecoverySuggestion(ErrorCode.DB_CONNECTION_ERROR)).toBe('数据库连接失败，请联系管理员');
    expect(ErrorHandler.getRecoverySuggestion(ErrorCode.BUSINESS_LOGIC_ERROR)).toBeUndefined();
  });

  it('should get error type from status code', () => {
    expect(ErrorHandler.getErrorTypeFromStatusCode(500)).toBe(ErrorType.SYSTEM);
    expect(ErrorHandler.getErrorTypeFromStatusCode(401)).toBe(ErrorType.PERMISSION);
    expect(ErrorHandler.getErrorTypeFromStatusCode(403)).toBe(ErrorType.PERMISSION);
    expect(ErrorHandler.getErrorTypeFromStatusCode(404)).toBe(ErrorType.RESOURCE);
    expect(ErrorHandler.getErrorTypeFromStatusCode(400)).toBe(ErrorType.VALIDATION);
    expect(ErrorHandler.getErrorTypeFromStatusCode(200)).toBe(ErrorType.UNKNOWN);
  });

  it('should handle axios error', () => {
    const axiosError = {
      response: {
        data: {
          code: 500,
          message: 'Internal Server Error',
          error: {
            code: 500,
            message: 'Internal Server Error',
            error_type: 'system',
            error_code: 'INTERNAL_ERROR',
            details: null,
            timestamp: '2026-06-01T12:00:00Z',
          },
        },
        status: 500,
      },
    };

    const error = ErrorHandler.handleAxiosError(axiosError);

    expect(error.type).toBe(ErrorType.SYSTEM);
    expect(error.errorCode).toBe(500);
  });

  it('should handle axios error without response data', () => {
    const axiosError = {
      response: {
        data: null,
        status: 500,
      },
    };

    const error = ErrorHandler.handleAxiosError(axiosError);

    expect(error.type).toBe(ErrorType.NETWORK);
    expect(error.message).toBe('网络请求失败');
  });
});