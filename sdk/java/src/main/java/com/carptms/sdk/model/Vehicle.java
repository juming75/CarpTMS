package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 车辆实体（与后端 domain::entities::vehicle::Vehicle 对齐，精简常用字段）。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class Vehicle {

    @JsonProperty("vehicle_id")
    private int vehicleId;

    @JsonProperty("vehicle_name")
    private String vehicleName;

    @JsonProperty("license_plate")
    private String licensePlate;

    @JsonProperty("vehicle_type")
    private String vehicleType;

    @JsonProperty("vehicle_color")
    private String vehicleColor;

    @JsonProperty("vehicle_brand")
    private String vehicleBrand;

    @JsonProperty("vehicle_model")
    private String vehicleModel;

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("sim_card_no")
    private String simCardNo;

    @JsonProperty("group_id")
    private int groupId;

    @JsonProperty("operation_status")
    private int operationStatus;

    @JsonProperty("driver_name")
    private String driverName;

    @JsonProperty("driver_phone")
    private String driverPhone;

    @JsonProperty("video_channel_count")
    private int videoChannelCount;

    @JsonProperty("enabled_channels")
    private String enabledChannels;

    @JsonProperty("online_status")
    private String onlineStatus;

    @JsonProperty("remark")
    private String remark;

    @JsonProperty("status")
    private int status;

    @JsonProperty("is_active")
    private boolean active;

    @JsonProperty("mileage")
    private Double mileage;

    public int getVehicleId() { return vehicleId; }
    public void setVehicleId(int vehicleId) { this.vehicleId = vehicleId; }

    public String getVehicleName() { return vehicleName; }
    public void setVehicleName(String vehicleName) { this.vehicleName = vehicleName; }

    public String getLicensePlate() { return licensePlate; }
    public void setLicensePlate(String licensePlate) { this.licensePlate = licensePlate; }

    public String getVehicleType() { return vehicleType; }
    public void setVehicleType(String vehicleType) { this.vehicleType = vehicleType; }

    public String getVehicleColor() { return vehicleColor; }
    public void setVehicleColor(String vehicleColor) { this.vehicleColor = vehicleColor; }

    public String getVehicleBrand() { return vehicleBrand; }
    public void setVehicleBrand(String vehicleBrand) { this.vehicleBrand = vehicleBrand; }

    public String getVehicleModel() { return vehicleModel; }
    public void setVehicleModel(String vehicleModel) { this.vehicleModel = vehicleModel; }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public String getSimCardNo() { return simCardNo; }
    public void setSimCardNo(String simCardNo) { this.simCardNo = simCardNo; }

    public int getGroupId() { return groupId; }
    public void setGroupId(int groupId) { this.groupId = groupId; }

    public int getOperationStatus() { return operationStatus; }
    public void setOperationStatus(int operationStatus) { this.operationStatus = operationStatus; }

    public String getDriverName() { return driverName; }
    public void setDriverName(String driverName) { this.driverName = driverName; }

    public String getDriverPhone() { return driverPhone; }
    public void setDriverPhone(String driverPhone) { this.driverPhone = driverPhone; }

    public int getVideoChannelCount() { return videoChannelCount; }
    public void setVideoChannelCount(int videoChannelCount) { this.videoChannelCount = videoChannelCount; }

    public String getEnabledChannels() { return enabledChannels; }
    public void setEnabledChannels(String enabledChannels) { this.enabledChannels = enabledChannels; }

    public String getOnlineStatus() { return onlineStatus; }
    public void setOnlineStatus(String onlineStatus) { this.onlineStatus = onlineStatus; }

    public String getRemark() { return remark; }
    public void setRemark(String remark) { this.remark = remark; }

    public int getStatus() { return status; }
    public void setStatus(int status) { this.status = status; }

    public boolean isActive() { return active; }
    public void setActive(boolean active) { this.active = active; }

    public Double getMileage() { return mileage; }
    public void setMileage(Double mileage) { this.mileage = mileage; }

    @Override
    public String toString() {
        return "Vehicle{vehicleId=" + vehicleId + ", vehicleName='" + vehicleName
                + "', licensePlate='" + licensePlate + "', terminalNo='" + terminalNo
                + "', onlineStatus='" + onlineStatus + "'}";
    }
}
