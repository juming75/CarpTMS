package com.carptms.sdk.exception;

/**
 * CarpTMS SDK 基础异常。
 */
public class CarpTMSException extends RuntimeException {

    private final int statusCode;
    private final String detail;

    public CarpTMSException(String message) {
        this(message, 0, message);
    }

    public CarpTMSException(String message, int statusCode, String detail) {
        super(message);
        this.statusCode = statusCode;
        this.detail = detail != null ? detail : message;
    }

    public CarpTMSException(String message, Throwable cause) {
        super(message, cause);
        this.statusCode = 0;
        this.detail = message;
    }

    /** HTTP 状态码或业务错误码。 */
    public int getStatusCode() {
        return statusCode;
    }

    /** 详细错误信息。 */
    public String getDetail() {
        return detail;
    }
}
