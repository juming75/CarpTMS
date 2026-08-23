package com.carptms.sdk.realtime;

import com.carptms.sdk.model.TrajectoryPoint;
import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import org.java_websocket.client.WebSocketClient;
import org.java_websocket.handshake.ServerHandshake;

import java.net.URI;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * 实时 WebSocket 追踪客户端。
 *
 * <p>连接后端 /ws 端点，通过主题订阅接收实时位置与报警推送。
 *
 * <pre>{@code
 * RealtimeClient tracker = new RealtimeClient("ws://115.231.221.70:8082/ws", token);
 * tracker.onPosition(pos -> System.out.println("位置: " + pos));
 * tracker.connect();
 * tracker.subscribePosition("13800138000");
 * }</pre>
 */
public class RealtimeClient {

    private final URI uri;
    private final String token;
    private final ObjectMapper mapper = new ObjectMapper();
    private final List<Consumer<TrajectoryPoint>> positionCallbacks = new ArrayList<>();
    private final List<Consumer<JsonNode>> alarmCallbacks = new ArrayList<>();
    private final List<Consumer<JsonNode>> genericCallbacks = new ArrayList<>();

    private volatile WebSocketClient wsClient;

    /**
     * @param url   WebSocket 地址，如 ws://115.231.221.70:8082/ws
     * @param token JWT 访问令牌（作为查询参数 ?token= 传递，可为 null）
     */
    public RealtimeClient(String url, String token) {
        String fullUrl = url;
        if (token != null && !token.isEmpty()) {
            String sep = url.contains("?") ? "&" : "?";
            fullUrl = url + sep + "token=" + URLEncoder.encode(token, StandardCharsets.UTF_8);
        }
        this.uri = URI.create(fullUrl);
        this.token = token;
    }

    /** 注册位置回调。 */
    public RealtimeClient onPosition(Consumer<TrajectoryPoint> callback) {
        positionCallbacks.add(callback);
        return this;
    }

    /** 注册报警回调。 */
    public RealtimeClient onAlarm(Consumer<JsonNode> callback) {
        alarmCallbacks.add(callback);
        return this;
    }

    /** 注册通用消息回调（所有消息都会触发）。 */
    public RealtimeClient onMessage(Consumer<JsonNode> callback) {
        genericCallbacks.add(callback);
        return this;
    }

    /** 连接 WebSocket（阻塞直到连接建立）。 */
    public void connect() throws InterruptedException {
        wsClient = new WebSocketClient(uri) {
            @Override
            public void onOpen(ServerHandshake handshake) {
                // 连接建立
            }

            @Override
            public void onMessage(String message) {
                handleMessage(message);
            }

            @Override
            public void onClose(int code, String reason, boolean remote) {
                // 连接关闭
            }

            @Override
            public void onError(Exception ex) {
                // 连接错误
            }
        };
        wsClient.connectBlocking();
    }

    /** 关闭连接。 */
    public void disconnect() {
        if (wsClient != null) {
            wsClient.close();
        }
    }

    /** 订阅主题。 */
    public void subscribe(String topic) {
        send("{\"msg_type\":\"subscribe\",\"topic\":\"" + topic + "\"}");
    }

    /** 取消订阅主题。 */
    public void unsubscribe(String topic) {
        send("{\"msg_type\":\"unsubscribe\",\"topic\":\"" + topic + "\"}");
    }

    /** 订阅指定终端的实时位置。 */
    public void subscribePosition(String terminalNo) {
        subscribe("position:" + terminalNo);
    }

    /** 订阅指定终端的实时报警。 */
    public void subscribeAlarm(String terminalNo) {
        subscribe("alarm:" + terminalNo);
    }

    private void send(String message) {
        if (wsClient != null && wsClient.isOpen()) {
            wsClient.send(message);
        }
    }

    private void handleMessage(String raw) {
        try {
            JsonNode node = mapper.readTree(raw);
            for (Consumer<JsonNode> cb : genericCallbacks) {
                cb.accept(node);
            }

            String msgType = node.has("msg_type") ? node.get("msg_type").asText()
                    : (node.has("type") ? node.get("type").asText() : "");

            if (msgType.startsWith("position") || node.has("latitude")) {
                TrajectoryPoint point = mapper.treeToValue(node, TrajectoryPoint.class);
                for (Consumer<TrajectoryPoint> cb : positionCallbacks) {
                    cb.accept(point);
                }
            } else if (msgType.startsWith("alarm") || node.has("alarm_type")) {
                for (Consumer<JsonNode> cb : alarmCallbacks) {
                    cb.accept(node);
                }
            }
        } catch (Exception e) {
            // 忽略无法解析的消息
        }
    }
}
