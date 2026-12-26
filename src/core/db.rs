use sqlx::{PgConnection, Pool, Postgres, migrate::Migrate, postgres::PgPoolOptions};

use crate::core::errors::AppResult;

pub async fn connect_pool(database_url: &str) -> AppResult<Pool<Postgres>> {
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(database_url)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &Pool<Postgres>) -> AppResult<()> {
    let mut conn = pool.acquire().await?;
    migrate(&mut conn).await
}

async fn migrate(conn: &mut PgConnection) -> AppResult<()> {
    let mut active = sqlx::migrate!("./migrations");
    let has_history: bool =
        sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
            .fetch_one(&mut *conn)
            .await?;
    if has_history {
        // Keep SQLx checksum validation for already applied versions. Never install
        // a retired table on a new or partially upgraded database.
        let applied = conn.list_applied_migrations().await?;
        let legacy = sqlx::migrate!("./migrations/legacy");
        for old in legacy.iter() {
            if applied.iter().any(|entry| entry.version == old.version) {
                active.migrations.to_mut().push(old.clone());
            }
        }
        active
            .migrations
            .to_mut()
            .sort_by_key(|entry| entry.version);
    }
    active.run_direct(conn).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::{Connection, Executor, migrate::MigrateError};

    #[tokio::test]
    async fn upgrades_preserve_legacy_records_without_skipping_checksum_validation() {
        let url = std::env::var("TEST_DATABASE_URL").expect("set a disposable TEST_DATABASE_URL");
        let mut conn = PgConnection::connect(&url).await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        let schema = format!("legacy_{}", uuid::Uuid::new_v4().simple());
        tx.execute(format!("CREATE SCHEMA {schema}").as_str())
            .await
            .unwrap();
        tx.execute(format!("SET LOCAL search_path = {schema}").as_str())
            .await
            .unwrap();

        sqlx::migrate!("./migrations/legacy")
            .run_direct(&mut *tx)
            .await
            .unwrap();
        tx.execute("INSERT INTO plans(id, guild_id, description) VALUES (gen_random_uuid(), 'fixture', 'preserved')").await.unwrap();
        migrate(&mut tx).await.unwrap();
        migrate(&mut tx).await.unwrap();
        let preserved: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM plans WHERE description = 'preserved')
             AND to_regclass('translation_history') IS NOT NULL",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert!(preserved);

        tx.execute("UPDATE _sqlx_migrations SET checksum = 'changed' WHERE version = 202605170001")
            .await
            .unwrap();
        let err = migrate(&mut tx).await.unwrap_err();
        assert!(matches!(
            err,
            crate::core::errors::AppError::Migration(MigrateError::VersionMismatch(202605170001))
        ));
        tx.rollback().await.unwrap();
    }
}
