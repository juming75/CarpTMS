pub struct DatabaseScheduler;

impl DatabaseScheduler {
    pub fn new(_pool: sqlx::PgPool) -> Self {
        Self
    }

    pub async fn start(&self) {
        tracing::info!("启动数据库定时任务调度器");
    }
}