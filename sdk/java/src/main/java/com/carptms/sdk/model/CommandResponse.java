package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 指令响应。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class CommandResponse {

    @JsonProperty("success")
    private boolean success;

    @JsonProperty("flow_no")
    private Integer flowNo;

    @JsonProperty("cmd_id")
    private Integer cmdId;

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("message")
    private String message;

    public boolean isSuccess() { return success; }
    public void setSuccess(boolean success) { this.success = success; }

    public Integer getFlowNo() { return flowNo; }
    public void setFlowNo(Integer flowNo) { this.flowNo = flowNo; }

    public Integer getCmdId() { return cmdId; }
    public void setCmdId(Integer cmdId) { this.cmdId = cmdId; }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public String getMessage() { return message; }
    public void setMessage(String message) { this.message = message; }

    @Override
    public String toString() {
        return "CommandResponse{success=" + success + ", flowNo=" + flowNo
                + ", message='" + message + "'}";
    }
}
