package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 实时位置信息。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class Location {

    @JsonProperty("vehicle_id")
    private long vehicleId;

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("latitude")
    private double latitude;

    @JsonProperty("longitude")
    private double longitude;

    @JsonProperty("speed")
    private Double speed;

    @JsonProperty("direction")
    private Integer direction;

    @JsonProperty("altitude")
    private Double altitude;

    @JsonProperty("gps_time")
    private String gpsTime;

    @JsonProperty("online_status")
    private String onlineStatus;

    @JsonProperty("address")
    private String address;

    public long getVehicleId() { return vehicleId; }
    public void setVehicleId(long vehicleId) { this.vehicleId = vehicleId; }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public double getLatitude() { return latitude; }
    public void setLatitude(double latitude) { this.latitude = latitude; }

    public double getLongitude() { return longitude; }
    public void setLongitude(double longitude) { this.longitude = longitude; }

    public Double getSpeed() { return speed; }
    public void setSpeed(Double speed) { this.speed = speed; }

    public Integer getDirection() { return direction; }
    public void setDirection(Integer direction) { this.direction = direction; }

    public Double getAltitude() { return altitude; }
    public void setAltitude(Double altitude) { this.altitude = altitude; }

    public String getGpsTime() { return gpsTime; }
    public void setGpsTime(String gpsTime) { this.gpsTime = gpsTime; }

    public String getOnlineStatus() { return onlineStatus; }
    public void setOnlineStatus(String onlineStatus) { this.onlineStatus = onlineStatus; }

    public String getAddress() { return address; }
    public void setAddress(String address) { this.address = address; }

    @Override
    public String toString() {
        return "Location{latitude=" + latitude + ", longitude=" + longitude
                + ", speed=" + speed + ", gpsTime='" + gpsTime + "'}";
    }
}
