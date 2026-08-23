package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

import java.util.List;

/**
 * 轨迹查询结果（与后端 TrajectoryResult 对齐）。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class TrajectoryResult {

    @JsonProperty("terminal_no")
    private String terminalNo;

    @JsonProperty("trajectory_type")
    private String trajectoryType;

    @JsonProperty("start_time")
    private String startTime;

    @JsonProperty("end_time")
    private String endTime;

    @JsonProperty("total_distance")
    private double totalDistance;

    @JsonProperty("total_duration")
    private long totalDuration;

    @JsonProperty("points_count")
    private int pointsCount;

    @JsonProperty("points")
    private List<TrajectoryPoint> points;

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    public String getTrajectoryType() { return trajectoryType; }
    public void setTrajectoryType(String trajectoryType) { this.trajectoryType = trajectoryType; }

    public String getStartTime() { return startTime; }
    public void setStartTime(String startTime) { this.startTime = startTime; }

    public String getEndTime() { return endTime; }
    public void setEndTime(String endTime) { this.endTime = endTime; }

    public double getTotalDistance() { return totalDistance; }
    public void setTotalDistance(double totalDistance) { this.totalDistance = totalDistance; }

    public long getTotalDuration() { return totalDuration; }
    public void setTotalDuration(long totalDuration) { this.totalDuration = totalDuration; }

    public int getPointsCount() { return pointsCount; }
    public void setPointsCount(int pointsCount) { this.pointsCount = pointsCount; }

    public List<TrajectoryPoint> getPoints() {
        return points;
    }

    public void setPoints(List<TrajectoryPoint> points) {
        this.points = points;
    }
}
