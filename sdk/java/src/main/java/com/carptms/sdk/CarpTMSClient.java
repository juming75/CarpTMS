package com.carptms.sdk;

import com.carptms.sdk.exception.AuthenticationException;
import com.carptms.sdk.exception.CarpTMSException;
import com.carptms.sdk.model.*;
import com.fasterxml.jackson.core.type.TypeReference;
import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import okhttp3.MediaType;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.RequestBody;
import okhttp3.Response;

import java.io.IOException;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * CarpTMS 客户端。
 *
 * <p>封装与 CarpTMS 后端 REST API 的交互，自动注入 JWT Bearer Token。
 *
 * <pre>{@code
 * CarpTMSClient client = new CarpTMSClient("http://115.231.221.70:8082");
 * AuthResponse auth = client.login("admin", "password");
 * List<Vehicle> vehicles = client.getVehicles(1, 20);
 * }</pre>
 */
public class CarpTMSClient {

    private static final MediaType JSON = MediaType.get("application/json; charset=utf-8");

    private final String baseUrl;
    private final OkHttpClient http;
    private final ObjectMapper mapper;

    private volatile String token;

    /**
     * 构造客户端（无预设令牌，需后续调用 login）。
     *
     * @param baseUrl 后端基础地址，如 http://115.231.221.70:8082
     */
    public CarpTMSClient(String baseUrl) {
        this(baseUrl, null);
    }

    /**
     * 构造客户端并预设访问令牌。
     *
     * @param baseUrl 后端基础地址
     * @param token   JWT 访问令牌（可为 null）
     */
    public CarpTMSClient(String baseUrl, String token) {
        this.baseUrl = baseUrl.replaceAll("/+$", "");
        this.token = token;
        this.mapper = new ObjectMapper();
        this.http = new OkHttpClient.Builder()
                .connectTimeout(Duration.ofSeconds(15))
                .readTimeout(Duration.ofSeconds(30))
                .build();
    }

    /** 设置访问令牌（登录后自动调用，也可手动注入）。 */
    public void setToken(String token) {
        this.token = token;
    }

    /** 获取当前访问令牌。 */
    public String getToken() {
        return token;
    }

    // ==================== 业务接口 ====================

    /**
     * 用户登录。POST /api/auth/login
     *
     * <p>登录成功后自动保存 access_token，后续请求自动携带。
     */
    public AuthResponse login(String username, String password) throws CarpTMSException {
        Map<String, Object> body = new HashMap<>();
        body.put("username", username);
        body.put("password", password);
        AuthResponse resp = request("POST", "/api/auth/login", body, AuthResponse.class);
        if (resp.getAccessToken() != null && !resp.getAccessToken().isEmpty()) {
            this.token = resp.getAccessToken();
        }
        return resp;
    }

    /**
     * 获取车辆列表（分页）。GET /api/vehicles
     */
    public List<Vehicle> getVehicles(int page, int pageSize) throws CarpTMSException {
        String path = "/api/vehicles?page=" + page + "&page_size=" + pageSize;
        PaginatedResponse<Vehicle> resp = request(path, new TypeReference<PaginatedResponse<Vehicle>>() {});
        List<Vehicle> list = resp.getList();
        return list != null ? list : Collections.emptyList();
    }

    /**
     * 获取单个车辆详情。GET /api/vehicles/{id}
     */
    public Vehicle getVehicle(long vehicleId) throws CarpTMSException {
        return request("GET", "/api/vehicles/" + vehicleId, null, Vehicle.class);
    }

    /**
     * 更新车辆信息。PUT /api/vehicles/{id}
     */
    public Vehicle updateVehicle(long vehicleId, UpdateVehicleRequest data) throws CarpTMSException {
        return request("PUT", "/api/vehicles/" + vehicleId, data, Vehicle.class);
    }

    /**
     * 获取车辆实时位置。GET /api/bff/vehicles/{vehicleId}/location
     */
    public Location getVehicleLocation(long vehicleId) throws CarpTMSException {
        return request("GET", "/api/bff/vehicles/" + vehicleId + "/location", null, Location.class);
    }

    /**
     * 获取视频流播放地址。GET /api/video/streams/{terminalNo}/play?channel={channelId}
     */
    public StreamUrl getVideoStream(String terminalNo, int channelId) throws CarpTMSException {
        String path = "/api/video/streams/" + encode(terminalNo) + "/play?channel=" + channelId;
        return request("GET", path, null, StreamUrl.class);
    }

    /**
     * 下发 JT808 指令。POST /api/jt808/command
     */
    public CommandResponse sendCommand(String terminalNo, Jt808Command command) throws CarpTMSException {
        command.setTerminalNo(terminalNo);
        return request("POST", "/api/jt808/command", command, CommandResponse.class);
    }

    /**
     * 查询历史轨迹。GET /api/trajectory/{terminalNo}?start_time=&end_time=
     *
     * @return 轨迹点列表（从 TrajectoryResult.points 中提取）
     */
    public List<TrajectoryPoint> getTrajectory(String terminalNo, String startTime, String endTime)
            throws CarpTMSException {
        String path = "/api/trajectory/" + encode(terminalNo)
                + "?start_time=" + encode(startTime)
                + "&end_time=" + encode(endTime);
        TrajectoryResult result = request("GET", path, null, TrajectoryResult.class);
        List<TrajectoryPoint> points = result.getPoints();
        return points != null ? points : Collections.emptyList();
    }

    // ==================== 内部方法 ====================

    /**
     * 统一请求方法（简单类型）。
     *
     * <p>自动注入 Authorization 头，并解包后端 ApiResponse 信封（{ code, message, data }）。
     * 若响应不含信封字段，则原样反序列化返回。
     */
    private <T> T request(String method, String path, Object body, Class<T> type) throws CarpTMSException {
        return doRequest(method, path, body, mapper.constructType(type));
    }

    /** 统一请求方法（泛型类型，如 PaginatedResponse&lt;Vehicle&gt;）。 */
    private <T> T request(String path, TypeReference<T> typeRef) throws CarpTMSException {
        return doRequest("GET", path, null, mapper.getTypeFactory().constructType(typeRef));
    }

    @SuppressWarnings("unchecked")
    private <T> T doRequest(String method, String path, Object body,
                            com.fasterxml.jackson.databind.JavaType javaType) throws CarpTMSException {
        String url = baseUrl + path;
        Request.Builder builder = new Request.Builder().url(url);

        // 自动注入 JWT 令牌
        if (token != null && !token.isEmpty()) {
            builder.header("Authorization", "Bearer " + token);
        }

        String methodUpper = method.toUpperCase();
        if ("GET".equals(methodUpper) || "DELETE".equals(methodUpper)) {
            builder.get();
        } else {
            String jsonBody;
            try {
                jsonBody = body == null ? "{}" : mapper.writeValueAsString(body);
            } catch (IOException e) {
                throw new CarpTMSException("请求体序列化失败", e);
            }
            builder.method(methodUpper, RequestBody.create(jsonBody, JSON));
        }

        try (Response response = http.newCall(builder.build()).execute()) {
            String text = response.body() != null ? response.body().string() : "";

            if (!response.isSuccessful()) {
                throw buildException(response.code(), text);
            }

            JsonNode root = mapper.readTree(text);
            // 兼容 ApiResponse 信封：{ code, message, data }
            if (root.has("code") && root.has("data")) {
                int code = root.get("code").asInt();
                if (code != 200) {
                    String message = root.has("message") ? root.get("message").asText() : "业务错误码: " + code;
                    throw new CarpTMSException(message, code, text);
                }
                return mapper.treeToValue(root.get("data"), mapper.constructType(javaType.getRawClass()));
            }
            return mapper.readValue(text, javaType);
        } catch (IOException e) {
            throw new CarpTMSException("HTTP 请求失败: " + e.getMessage(), e);
        }
    }

    /** 根据 HTTP 状态码构建对应异常。 */
    private CarpTMSException buildException(int code, String body) {
        if (code == 401) {
            return new AuthenticationException("认证失败，请检查令牌或重新登录", body);
        }
        return new CarpTMSException("HTTP " + code + ": " + body, code, body);
    }

    /** URL 编码辅助。 */
    private static String encode(String value) {
        return URLEncoder.encode(value, StandardCharsets.UTF_8);
    }
}
