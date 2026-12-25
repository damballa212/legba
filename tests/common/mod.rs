use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;

/// Integration tests must never default to the application's database.
pub async fn test_pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL")
        .expect("set TEST_DATABASE_URL to a disposable PostgreSQL database");
    assert!(!url.trim().is_empty(), "TEST_DATABASE_URL is empty");
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&url)
        .await
        .unwrap_or_else(|_| panic!("cannot connect to TEST_DATABASE_URL"));
    legba::core::db::run_migrations(&pool)
        .await
        .expect("test database migrations failed");
    pool
}
