package com.carptms.sdk.exception;

/**
 * 认证失败异常（令牌无效/过期/未提供）。
 */
public class AuthenticationException extends CarpTMSException {

    public AuthenticationException(String message) {
        super(message, 401, message);
    }

    public AuthenticationException(String message, String detail) {
        super(message, 401, detail);
    }
}
