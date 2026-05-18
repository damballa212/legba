use sqlx::{Pool, Postgres, postgres::PgPoolOptions};

use crate::core::errors::AppResult;

pub async fn connect_pool(database_url: &str) -> AppResult<Pool<Postgres>> {
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(database_url)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &Pool<Postgres>) -> AppResult<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}
