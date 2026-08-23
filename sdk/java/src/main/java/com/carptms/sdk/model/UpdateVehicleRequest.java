package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonInclude;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 车辆更新请求（所有字段可选，对应后端 VehicleUpdate）。
 */
@JsonInclude(JsonInclude.Include.NON_NULL)
@JsonIgnoreProperties(ignoreUnknown = true)
public class UpdateVehicleRequest {

    @JsonProperty("vehicle_name")
    private String vehicleName;

    @JsonProperty("license_plate")
    private String licensePlate;

    @JsonProperty("vehicle_type")
    private String vehicleType;

    @JsonProperty("vehicle_color")
    private String vehicleColor;

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("sim_card_no")
    private String simCardNo;

    @JsonProperty("group_id")
    private Integer groupId;

    @JsonProperty("operation_status")
    private Integer operationStatus;

    @JsonProperty("driver_name")
    private String driverName;

    @JsonProperty("driver_phone")
    private String driverPhone;

    @JsonProperty("video_channel_count")
    private Integer videoChannelCount;

    @JsonProperty("enabled_channels")
    private String enabledChannels;

    @JsonProperty("remark")
    private String remark;

    @JsonProperty("status")
    private Integer status;

    public UpdateVehicleRequest() {
    }

    public String getVehicleName() { return vehicleName; }
    public void setVehicleName(String vehicleName) { this.vehicleName = vehicleName; }

    public String getLicensePlate() { return licensePlate; }
    public void setLicensePlate(String licensePlate) { this.licensePlate = licensePlate; }

    public String getVehicleType() { return vehicleType; }
    public void setVehicleType(String vehicleType) { this.vehicleType = vehicleType; }

    public String getVehicleColor() { return vehicleColor; }
    public void setVehicleColor(String vehicleColor) { this.vehicleColor = vehicleColor; }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public String getSimCardNo() { return simCardNo; }
    public void setSimCardNo(String simCardNo) { this.simCardNo = simCardNo; }

    public Integer getGroupId() { return groupId; }
    public void setGroupId(Integer groupId) { this.groupId = groupId; }

    public Integer getOperationStatus() { return operationStatus; }
    public void setOperationStatus(Integer operationStatus) { this.operationStatus = operationStatus; }

    public String getDriverName() { return driverName; }
    public void setDriverName(String driverName) { this.driverName = driverName; }

    public String getDriverPhone() { return driverPhone; }
    public void setDriverPhone(String driverPhone) { this.driverPhone = driverPhone; }

    public Integer getVideoChannelCount() { return videoChannelCount; }
    public void setVideoChannelCount(Integer videoChannelCount) { this.videoChannelCount = videoChannelCount; }

    public String getEnabledChannels() { return enabledChannels; }
    public void setEnabledChannels(String enabledChannels) { this.enabledChannels = enabledChannels; }

    public String getRemark() { return remark; }
    public void setRemark(String remark) { this.remark = remark; }

    public Integer getStatus() { return status; }
    public void setStatus(Integer status) { this.status = status; }
}
