package com.carptms.sdk.model;

import com.fasterxml.jackson.annotation.JsonIgnoreProperties;
import com.fasterxml.jackson.annotation.JsonProperty;

/**
 * 视频流地址。
 */
@JsonIgnoreProperties(ignoreUnknown = true)
public class StreamUrl {

    @JsonProperty("stream_id")
    private String streamId;

    @JsonProperty("url")
    private String url;

    @JsonProperty("stream_type")
    private String streamType;

    @JsonProperty("video_codec")
    private String videoCodec;

    @JsonProperty("channel_id")
    private Integer channelId;

    @JsonProperty("terminal_no")
    private String terminalNo;

    public String getStreamId() { return streamId; }
    public void setStreamId(String streamId) { this.streamId = streamId; }

    public String getUrl() { return url; }
    public void setUrl(String url) { this.url = url; }

    public String getStreamType() { return streamType; }
    public void setStreamType(String streamType) { this.streamType = streamType; }

    public String getVideoCodec() { return videoCodec; }
    public void setVideoCodec(String videoCodec) { this.videoCodec = videoCodec; }

    public Integer getChannelId() { return channelId; }
    public void setChannelId(Integer channelId) { this.channelId = channelId; }

    public String getTerminalNo() { return terminalNo; }
    public void setTerminalNo(String terminalNo) { this.terminalNo = terminalNo; }

    @Override
    public String toString() {
        return "StreamUrl{streamId='" + streamId + "', url='" + url + "'}";
    }
}
