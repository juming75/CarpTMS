# ==============================================================================
# CarpTMS 后端服务 Dockerfile（多阶段构建）
# 目标平台：Linux（本地开发 / 云端部署通用）
# ==============================================================================

# ==================== 构建阶段 ====================
FROM rust:1.94-slim AS builder

# 安装构建依赖：
#  - musl-tools : 提供静态构建工具链（按规范安装，供静态链接场景使用）
#  - pkg-config / libssl-dev : OpenSSL 编译时依赖（reqwest native-tls）
#  - make : 部分原生依赖构建脚本需要
RUN apt-get update && apt-get install -y \
        musl-tools \
        pkg-config \
        libssl-dev \
        make \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

# 先复制 Cargo 清单与工作区子 crate 清单，利用 Docker 层缓存加速依赖编译
COPY Cargo.toml Cargo.lock ./
COPY crates/carptms-shared/Cargo.toml ./crates/carptms-shared/Cargo.toml

# 生成占位源码，仅用于触发依赖预编译
RUN mkdir -p src crates/carptms-shared/src \
    && echo "fn main() {}" > src/main.rs \
    && echo "" > crates/carptms-shared/src/lib.rs

# 预编译依赖（失败不中断，便于后续用真实源码继续构建）
RUN cargo build --release || true

# 复制完整源码（覆盖占位文件，含 .cargo/config.toml、src、crates、config 等）
COPY . .

# 清除占位二进制产物后执行正式构建
RUN rm -rf target/release/deps/carptms* \
    && cargo build --release

# ==============================================================================
# 运行阶段
# ==============================================================================
FROM debian:bookworm-slim AS runtime

# 安装运行时依赖：
#  - libssl3          : OpenSSL 动态库（reqwest native-tls 运行时所需）
#  - ca-certificates   : TLS 证书校验
#  - postgresql-client: 数据库运维诊断（psql 连接检查）
#  - curl              : 容器健康检查
RUN apt-get update && apt-get install -y \
        libssl3 \
        ca-certificates \
        postgresql-client \
        curl \
    && rm -rf /var/lib/apt/lists/*

# 创建非特权运行用户
RUN useradd -m -u 1000 carptms

WORKDIR /app

# 从构建阶段复制二进制与运行时配置
COPY --from=builder /app/target/release/carptms_server /app/carptms_server
COPY --from=builder /app/config /app/config

# 创建录制与日志目录
RUN mkdir -p /app/recordings /app/logs \
    && chown -R carptms:carptms /app

USER carptms

ENV APP_ENV=production
ENV RUST_LOG=info

# 暴露端口：
#  8082  HTTP API
#  8988  JT808 设备接入
#  9788  JT1078 视频接入
#  9789  GB28181 视频接入
#  5060  SIP 信令
EXPOSE 8082 8988 9788 9789 5060

# 健康检查
HEALTHCHECK --interval=30s --timeout=10s --retries=3 \
    CMD curl -f http://localhost:8082/api/health/live || exit 1

CMD ["/app/carptms_server"]
