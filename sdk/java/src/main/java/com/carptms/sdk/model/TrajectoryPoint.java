package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 轨迹点（与后端 infrastructure::cache::TrajectoryPoint 对齐）。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class TrajectoryPoint {

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("latitude")
    private double latitude;

    @JsonProperty("longitude")
    private double longitude;

    @JsonProperty("altitude")
    private Double altitude;

    @JsonProperty("speed")
    private Double speed;

    @JsonProperty("direction")
    private Integer direction;

    @JsonProperty("timestamp")
    private String timestamp;

    @JsonProperty("address")
    private String address;

    @JsonProperty("is_parking")
    private boolean parking;

    @JsonProperty("parking_duration")
    private Integer parkingDuration;

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public double getLatitude() { return latitude; }
    public void setLatitude(double latitude) { this.latitude = latitude; }

    public double getLongitude() { return longitude; }
    public void setLongitude(double longitude) { this.longitude = longitude; }

    public Double getAltitude() { return altitude; }
    public void setAltitude(Double altitude) { this.altitude = altitude; }

    public Double getSpeed() { return speed; }
    public void setSpeed(Double speed) { this.speed = speed; }

    public Integer getDirection() { return direction; }
    public void setDirection(Integer direction) { this.direction = direction; }

    public String getTimestamp() { return timestamp; }
    public void setTimestamp(String timestamp) { this.timestamp = timestamp; }

    public String getAddress() { return address; }
    public void setAddress(String address) { this.address = address; }

    public boolean isParking() { return parking; }
    public void setParking(boolean parking) { this.parking = parking; }

    public Integer getParkingDuration() { return parkingDuration; }
    public void setParkingDuration(Integer parkingDuration) { this.parkingDuration = parkingDuration; }

    @Override
    public String toString() {
        return "TrajectoryPoint{lat=" + latitude + ", lng=" + longitude
                + ", speed=" + speed + ", time='" + timestamp + "'}";
    }
}
