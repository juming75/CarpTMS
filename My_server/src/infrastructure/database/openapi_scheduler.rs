use sqlx::PgPool;
use std::sync::Arc;
use tokio::time::{interval, Duration};
use tracing::{error, info};

use crate::services::platform_integration::PlatformIntegrationService;

pub struct OpenapiPushScheduler {
    pool: Arc<PgPool>,
    integration_service: PlatformIntegrationService,
}

impl OpenapiPushScheduler {
    pub fn new(pool: PgPool) -> Self {
        let pool_arc = Arc::new(pool);
        Self {
            pool: pool_arc.clone(),
            integration_service: PlatformIntegrationService::new(pool_arc),
        }
    }

    pub async fn start(&self) {
        info!("启动OpenAPI数据推送定时任务调度器");

        let pool_clone = self.pool.clone();
        let service_clone = self.integration_service.clone();
        tokio::spawn(async move {
            let scheduler = OpenapiPushScheduler {
                pool: pool_clone,
                integration_service: service_clone,
            };
            scheduler.run_scheduled_push_task().await;
        });

        let pool_clone2 = self.pool.clone();
        let service_clone2 = self.integration_service.clone();
        tokio::spawn(async move {
            let scheduler = OpenapiPushScheduler {
                pool: pool_clone2,
                integration_service: service_clone2,
            };
            scheduler.run_test_push_task().await;
        });
    }

    async fn run_scheduled_push_task(&self) {
        let mut interval = interval(Duration::from_mins(60));

        loop {
            interval.tick().await;
            self.check_and_perform_scheduled_push().await;
        }
    }

    async fn run_test_push_task(&self) {
        let mut interval = interval(Duration::from_mins(5));

        loop {
            interval.tick().await;
            self.check_and_perform_test_push().await;
        }
    }

    async fn check_and_perform_scheduled_push(&self) {
        let now = chrono::Local::now();
        let current_time = now.format("%H:%M").to_string();

        info!("检查定时推送任务，当前时间: {}", current_time);

        let platforms = match self.integration_service.get_active_platforms().await {
            Ok(p) => p,
            Err(e) => {
                error!("获取活跃平台失败: {}", e);
                return;
            },
        };

        for platform in platforms {
            if !platform.is_scheduled_mode() {
                continue;
            }

            if platform.push_time != current_time {
                continue;
            }

            let last_push = platform.last_push_time;
            let today = chrono::Local::now().date_naive();

            let already_pushed_today = last_push.map(|t| t.date() == today).unwrap_or(false);

            if already_pushed_today {
                info!("平台 {} 今日已完成定时推送，跳过", platform.name);
                continue;
            }

            info!("执行定时推送任务: {}", platform.name);

            let _ = self
                .integration_service
                .update_platform_push_status(platform.id, "running")
                .await;

            let results = self
                .integration_service
                .perform_scheduled_push(&platform)
                .await;

            for result in results {
                if result.success {
                    info!("平台 {} 定时推送成功", platform.name);
                } else {
                    error!("平台 {} 定时推送失败: {:?}", platform.name, result.error);
                    let _ = self
                        .integration_service
                        .update_platform_push_status(platform.id, "failed")
                        .await;
                }
            }
        }
    }

    async fn check_and_perform_test_push(&self) {
        info!("检查测试推送任务");

        let platforms = match self.integration_service.get_active_platforms().await {
            Ok(p) => p,
            Err(e) => {
                error!("获取活跃平台失败: {}", e);
                return;
            },
        };

        for platform in platforms {
            if !platform.is_test_mode() {
                continue;
            }

            if platform.is_test_expired() {
                info!("平台 {} 测试期已过期，停止测试推送", platform.name);
                let _ = self
                    .integration_service
                    .update_platform_push_status(platform.id, "completed")
                    .await;
                continue;
            }

            let last_push = platform.last_push_time;
            let now = chrono::Utc::now().naive_utc();

            let should_push = match last_push {
                Some(t) => {
                    let elapsed = now.signed_duration_since(t);
                    elapsed.num_minutes() >= platform.push_interval_minutes as i64
                },
                None => true,
            };

            if !should_push {
                continue;
            }

            info!("执行测试推送任务: {}", platform.name);

            let results = self.integration_service.perform_test_push(&platform).await;

            for result in results {
                if result.success {
                    info!("平台 {} 测试推送成功", platform.name);
                } else {
                    error!("平台 {} 测试推送失败: {:?}", platform.name, result.error);
                }
            }
        }
    }
}
