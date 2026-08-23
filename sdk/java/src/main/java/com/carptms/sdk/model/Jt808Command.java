package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

import java.util.Map;

/**
 * JT808 指令（与后端 /api/jt808/command 请求体对齐）。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class Jt808Command {

    @JsonProperty("terminal_no")
    private String terminalNo;

    /**
     * 命令类型：字符串（position_query / text_message / param_set /
     * query_params / take_photo / video_stream / voice_call）或数字（0x8201）。
     * 使用 Object 以兼容字符串与数字两种形式。
     */
    @JsonProperty("command_type")
    private Object commandType;

    @JsonProperty("parameters")
    private Map<String, Object> parameters;

    public Jt808Command() {
    }

    public Jt808Command(String terminalNo, Object commandType) {
        this.terminalNo = terminalNo;
        this.commandType = commandType;
    }

    public Jt808Command(String terminalNo, Object commandType, Map<String, Object> parameters) {
        this.terminalNo = terminalNo;
        this.commandType = commandType;
        this.parameters = parameters;
    }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public Object getCommandType() { return commandType; }
    public void setCommandType(Object commandType) { this.commandType = commandType; }

    public Map<String, Object> getParameters() { return parameters; }
    public void setParameters(Map<String, Object> parameters) { this.parameters = parameters; }

    @Override
    public String toString() {
        return "Jt808Command{terminalNo='" + terminalNo + "', commandType=" + commandType + "}";
    }
}
