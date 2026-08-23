# CarpTMS 系统架构图

## 1. 系统总体架构

```mermaid
graph TB
    subgraph "终端设备层"
        T1[车载终端<br/>JT808 + JT1078]
        T2[GB28181 设备<br/>IPC/NVR]
        T3[第三方平台<br/>HTTP/API]
    end

    subgraph "协议接入层 (Rust TCP/UDP/SIP)"
        GW1[JT808 网关<br/>端口 8988<br/>GPS/BD + 指令 + 视频]
        GW2[JT1078 网关<br/>端口 9788<br/>视频推流 TCP+UDP]
        GW3[GB28181 SIP<br/>端口 5060<br/>TCP+UDP]
        GW4[HTTP API<br/>端口 8082<br/>REST + WebSocket]
    end

    subgraph "核心服务层 (Rust Actix-Web)"
        SVC1[JT808 协议解析<br/>位置/报警/指令/ADAS]
        SVC2[JT1078 视频处理<br/>帧解析/NALU分类]
        SVC3[GB28181 信令<br/>注册/目录/INVITE]
        SVC4[DCM 设备连接管理<br/>在线状态/会话]
        SVC5[业务服务<br/>车辆/司机/订单/财务]
        SVC6[认证授权<br/>JWT/权限/RBAC]
        SVC7[AI 推理<br/>Qwen3.5/Candle]
    end

    subgraph "视频处理层"
        V1[MediaHub<br/>流注册/广播 1:N]
        V2[GOP Cache<br/>H.264/H.265 参数集缓存]
        V3[流分发器<br/>WS/FLV/HLS/RTMP]
        V4[VideoStreamManager<br/>流生命周期管理]
        V5[H.264/H.265/AV1<br/>编解码检测与处理]
    end

    subgraph "数据存储层"
        DB1[(PostgreSQL<br/>业务数据/车辆/订单)]
        DB2[(日志文件<br/>3天滚动/500MB)]
        DB3[(GPS历史<br/>5天滚动)]
        DB4[(视频数据<br/>2天循环覆盖)]
    end

    subgraph "前端展示层 (Vue3 + TypeScript)"
        F1[视频中心<br/>4窗播放/WebCodecs/MSE]
        F2[地图监控<br/>实时位置/轨迹回放]
        F3[车辆管理<br/>CRUD/分组/授权]
        F4[报表中心<br/>统计/导出]
        F5[系统监控<br/>端口/健康/性能]
    end

    T1 -->|TCP| GW1
    T1 -->|TCP/UDP| GW2
    T2 -->|SIP/RTP| GW3
    T3 -->|HTTP| GW4

    GW1 --> SVC1
    GW2 --> SVC2
    GW3 --> SVC3
    GW1 --> SVC4
    GW4 --> SVC5
    GW4 --> SVC6

    SVC1 --> SVC5
    SVC2 --> V4
    SVC3 --> V4
    V4 --> V1
    V1 --> V2
    V1 --> V3
    V2 --> V5

    SVC5 --> DB1
    SVC1 --> DB3
    V4 --> DB4
    SVC1 --> DB2

    GW4 --> V3
    V3 -->|WebSocket/HTTP-FLV/HLS| F1
    GW4 -->|REST API| F2
    GW4 -->|REST API| F3
    GW4 -->|REST API| F4
    GW4 -->|REST API| F5
```

## 2. 视频处理链路详细架构

```mermaid
graph LR
    subgraph "终端推流"
        T[车载终端<br/>0x9101指令触发]
    end

    subgraph "统一网关 (端口 8988)"
        UGW[帧头检测<br/>0x30316364]
        UGW -->|GPS数据| JT808[JT808 Parser<br/>位置/报警]
        UGW -->|视频数据| JT1078[JT1078 Parser<br/>RTP包解析]
    end

    subgraph "视频帧处理"
        JT1078 --> FP[帧重组<br/>FU-A/STAP-A]
        FP --> CD[编解码检测<br/>L1: data_type bit4<br/>L2: 码流特征<br/>L3: is_h265_bitstream]
        CD -->|H.264| H264P[H264 NALU<br/>SPS/PPS/IDR/P]
        CD -->|H.265| H265P[H265 NALU<br/>VPS/SPS/PPS/IDR]
        CD -->|AV1| AV1P[AV1 OBU<br/>Sequence Header]
    end

    subgraph "MediaHub 核心"
        H264P --> MH[MediaHub<br/>broadcast 1:N]
        H265P --> MH
        AV1P --> MH
        MH --> GC[GOP Cache<br/>参数集缓存<br/>首屏快照]
    end

    subgraph "流分发"
        MH --> WS[WebSocket<br/>二进制帧推送]
        MH --> FLV[HTTP-FLV<br/>FLV Header + Tag]
        MH --> HLS[HLS<br/>m3u8 + ts]
        MH --> RTMP[RTMP<br/>可选]
    end

    subgraph "前端解码"
        WS -->|codec字段| P1[WebCodecs 主路径<br/>H.264: avcC<br/>H.265: hvcC<br/>AV1: av1C]
        WS -->|fallback| P2[MSE 兼容路径<br/>H.264 only<br/>fMP4 → SourceBuffer]
        FLV --> P3[FlvPlayer<br/>HTTP-FLV]
        HLS --> P4[HlsPlayer<br/>HLS.js]
    end

    T -->|推流| UGW
```

## 3. 协议处理架构

```mermaid
graph TB
    subgraph "JT808 协议 (端口 8988)"
        J1[0x0200 位置上报<br/>GPS/BD]
        J2[0x0704 批量位置<br/>多包合并]
        J3[0x0100 注册<br/>0x0102 鉴权]
        J4[0x0001 通用应答]
        J5[0x8100 0x8104<br/>0x8106 0x8107<br/>0x8201 0x8202<br/>0x8300 0x8301<br/>0x8400 0x8500<br/>0x8600 0x8601<br/>0x8602 0x8603]
        J6[0x0900 0x0901<br/>ADAS/DMS/盲区]
        J7[0x1206 0x1207<br/>0x1210 0x1211<br/>0x1212 0x1220<br/>0x1250<br/>音视频参数]
    end

    subgraph "JT1078 视频 (端口 9788 + 8988)"
        V1[0x9101 实时音视频请求<br/>→ 终端推流]
        V2[0x9102 实时音视频控制<br/>音量/帧率]
        V3[0x9201 历史录像回放]
        V4[0x9205 历史回放控制]
        V5[0x9106 远程录像下载]
        V6[RTP 包解析<br/>FU-A/STAP-A 重组]
        V7[0x9801 0x9802<br/>0x9803 0x9804<br/>0x9805 0x9806<br/>0x9807 0x9808<br/>透传指令]
    end

    subgraph "GB28181 (端口 5060)"
        G1[SIP REGISTER<br/>设备注册]
        G2[SIP MESSAGE<br/>目录查询]
        G3[SIP INVITE<br/>视频点播]
        G4[SIP BYE<br/>停止点播]
        G5[PTZ 控制<br/>0xA5 协议]
        G6[语音对讲<br/>RTP 双向]
        G7[PS 流解析<br/>H.264/H.265]
    end

    subgraph "信令处理核心"
        DCM[DeviceConnectionManager<br/>设备会话管理<br/>在线状态判定 60s]
        HLC[HeaderLayoutCache<br/>帧头布局缓存<br/>SIM碰撞检测]
        VER[JT808版本适配<br/>2011/2013/2019]
    end

    J1 --> DCM
    J3 --> DCM
    V1 --> DCM
    G1 --> DCM
    J1 --> HLC
    V6 --> HLC
    J1 --> VER
```

## 4. 前端架构

```mermaid
graph TB
    subgraph "Vue3 应用"
        APP[App.vue<br/>路由/全局状态]
    end

    subgraph "视图层"
        VC[VideoCenter.vue<br/>4窗视频/设备树/指令]
        HS[HomeScreen.vue<br/>首页/在线统计]
        MW[MapWindow.vue<br/>实时地图/轨迹]
        VM[VehicleManage.vue<br/>车辆CRUD]
        RP[Reports.vue<br/>报表中心]
        SM[SystemMonitor.vue<br/>端口/健康监控]
        TP[TrackPlayback.vue<br/>轨迹回放]
    end

    subgraph "视频播放引擎"
        HP[H264CanvasPlayer<br/>引擎调度器]
        WC[WebCodecsPlayer<br/>H.264/H.265/AV1<br/>VideoDecoder 硬解]
        MSE[H264MsePlayer<br/>H.264 fallback<br/>fMP4 → MSE]
        FLV[FlvPlayer<br/>HTTP-FLV]
        HLS[HlsPlayer<br/>HLS.js]
        DP[H264DecoderPool<br/>canvas+streamId 隔离]
    end

    subgraph "解码工具"
        H4D[h264Decoder.ts<br/>SPS/PPS/avcC]
        H5D[h265Parse.ts<br/>VPS/SPS/PPS/hvcC]
        NLU[naluParse.ts<br/>FU-A重组/STAP-A展开]
        WCP[webCodecsPlayer.ts<br/>VideoDecoder配置]
        G71[g711Decoder.ts<br/>G.711音频]
        AAC[aacDecoder.ts<br/>AAC音频]
    end

    subgraph "API & 通信"
        API[apiClient.ts<br/>Axios + JWT]
        WS[websocket.ts<br/>统一WS服务]
        VSM[videoStreamHelper.ts<br/>设备树/通道检测]
        WSS[webSocketStream.ts<br/>视频流WS连接]
        AUTH[authService.ts<br/>登录/刷新]
    end

    subgraph "状态管理"
        AS[useAuthStore<br/>用户/权限]
        SS[useServiceStore<br/>服务状态]
        ST[settings.ts<br/>系统配置]
    end

    APP --> VC
    APP --> HS
    APP --> MW
    APP --> VM
    APP --> RP
    APP --> SM
    APP --> TP

    VC --> HP
    HP --> WC
    HP --> MSE
    VC --> DP
    VC --> VSM
    VC --> WSS
    DP --> HP

    WC --> WCP
    WCP --> H4D
    WCP --> H5D
    WCP --> NLU
    MSE --> H4D

    VC --> API
    HS --> API
    MW --> API
    WSS --> WS

    API --> AUTH
    AUTH --> AS
    API --> SS
```

## 5. 数据流架构

```mermaid
graph TB
    subgraph "实时数据流"
        D1[终端 GPS 上报<br/>0x0200/0x0704]
        D2[JT808 Parser<br/>解析位置/速度/方向]
        D3[OnlineStatusService<br/>60s 心跳判定]
        D4[LocationRepository<br/>PostgreSQL 持久化]
        D5[WebSocket Push<br/>前端实时更新]
        D6[地图标点更新<br/>MapWindow]

        D1 --> D2 --> D3 --> D4
        D3 --> D5 --> D6
    end

    subgraph "视频数据流"
        V1[0x9101 指令下发]
        V2[终端推流<br/>JT1078 RTP]
        V3[帧头检测分发<br/>8988统一网关]
        V4[NALU 重组/分类<br/>H.264/H.265/AV1]
        V5[MediaHub 广播<br/>1:N subscribe]
        V6[GOP Cache<br/>首屏快照 <100ms]
        V7[WebSocket 推送<br/>二进制帧]
        V8[WebCodecs 解码<br/>VideoDecoder]
        V9[Canvas 渲染<br/>drawImage]

        V1 --> V2 --> V3 --> V4 --> V5
        V5 --> V6
        V5 --> V7 --> V8 --> V9
    end

    subgraph "指令数据流"
        C1[前端操作<br/>播放/定位/指令]
        C2[REST API<br/>/api/video/*/play]
        C3[VideoService<br/>resolve_device_for_play]
        C4[DCM 查找设备会话]
        C5[0x9101 指令编码<br/>JT808 frame]
        C6[TCP 发送到终端]
        C7[终端响应推流]

        C1 --> C2 --> C3 --> C4 --> C5 --> C6 --> C7
    end

    subgraph "告警数据流"
        A1[终端告警上报<br/>0x0200 alarm_flag]
        A2[JT808 Parser<br/>告警解析]
        A3[AlertService<br/>告警分级/过滤]
        A4[PostgreSQL 持久化]
        A5[WebSocket 推送<br/>前端弹窗]
        A6[告警中心<br/>AlarmCenter.vue]

        A1 --> A2 --> A3 --> A4
        A3 --> A5 --> A6
    end
```

## 6. 部署架构

```mermaid
graph TB
    subgraph "电信云服务器 115.231.221.70"
        subgraph "D:/CarpTMS/"
            subgraph "My_server/"
                EXE[carptms_server.exe<br/>Rust release build]
                ENV[.env<br/>DB=127.0.0.1:5432<br/>JWT_SECRET]
                LOG[logs/<br/>3天滚动/500MB]
            end

            subgraph "My_client/"
                DIST[dist/<br/>Vue3 静态文件<br/>127 files]
            end
        end

        subgraph "PostgreSQL (D盘)"
            PG[(PostgreSQL<br/>端口 5432<br/>密码 carptms2026)]
        end

        subgraph "Windows 计划任务"
            SCH[CarpTMS_Server_AutoStart<br/>Session 0<br/>开机自启]
        end

        subgraph "端口监听"
            P8082[8082 - HTTP API + 前端]
            P8988[8988 - JT808+JT1078 统一网关]
            P9788[9788 - JT1078 视频推流]
            P5060[5060 - GB28181 SIP]
        end
    end

    subgraph "外部访问"
        BROWSER[浏览器<br/>http://115.231.221.70:8082]
        TERMINAL[车载终端<br/>TCP连接 8988/9788]
        IPC[GB28181 设备<br/>SIP 5060]
    end

    SCH --> EXE
    EXE --> PG
    EXE --> DIST
    EXE --> LOG
    EXE --> P8082
    EXE --> P8988
    EXE --> P9788
    EXE --> P5060

    BROWSER -->|HTTP 8082| P8082
    TERMINAL -->|TCP 8988/9788| P8988
    TERMINAL -->|TCP/UDP 9788| P9788
    IPC -->|SIP 5060| P5060
```

## 7. H.264/H.265 编解码链路

```mermaid
graph LR
    subgraph "后端编码检测"
        DT[data_type 字段<br/>bit4=1 → H.265]
        BS[码流特征检测<br/>is_h265_bitstream]
        PS[参数集识别<br/>VPS=32/SPS=33/PPS=34]
        DT --> BS --> PS
    end

    subgraph "后端处理"
        H4S[sanitize_h264_payload<br/>Annex-B 起始码]
        H5S[sanitize_h265_payload<br/>Annex-B 起始码]
        GCH[GOP Cache<br/>H.264: SPS/PPS<br/>H.265: VPS/SPS/PPS]
        WS[WebSocket 消息<br/>codec: h264/h265]
    end

    subgraph "前端引擎选择"
        SC[setVideoCodec<br/>H264/H265/AV1]
        WE[引擎决策<br/>H.265 → 仅WebCodecs<br/>H.264 → WebCodecs→MSE]
        WC[WebCodecs 配置<br/>H.264: avcC<br/>H.265: hvcC<br/>AV1: av1C]
        MS[MSE SourceBuffer<br/>仅H.264<br/>avc1.PPCCLL]
    end

    subgraph "解码渲染"
        VD[VideoDecoder<br/>硬件解码]
        VF[VideoFrame<br/>canvas.drawImage]
        SB[SourceBuffer<br/>video 元素]
    end

    DT --> H5S
    BS --> H5S
    PS --> GCH
    H4S --> GCH
    GCH --> WS

    WS --> SC --> WE
    WE -->|H.264/H.265/AV1| WC
    WE -->|H.264 only fallback| MS
    WC --> VD --> VF
    MS --> SB
```

## 关键技术指标

| 指标 | 数值 |
|------|------|
| 视频首屏延迟 | <100ms (GOP Cache) |
| 在线状态判定 | 60s GPS心跳 |
| 并发WebSocket连接 | 200 (Semaphore限流) |
| 视频流订阅模式 | 1:N broadcast |
| 日志保留 | 3天滚动，单文件500MB |
| GPS历史保留 | 5天 |
| 视频数据保留 | 2天循环覆盖 |
| 支持编码格式 | H.264 / H.265 / AV1 |
| 支持协议 | JT808 / JT1078 / GB28181 |
| 前端播放路径 | WebCodecs(主) / MSE(备) / FLV / HLS |
