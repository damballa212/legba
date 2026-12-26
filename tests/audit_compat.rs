#![cfg(feature = "discord-admin")]

mod common;

use legba::core::audit::{AuditAction, AuditLog, AuditLogQuery, AuditLogRepository, AuditStatus};
use uuid::Uuid;

#[tokio::test]
async fn plain_and_json_quoted_audit_rows_share_filters_and_pagination() {
    let pool = common::test_pool().await;
    let repo = AuditLogRepository::new(pool.clone());
    let guild = Uuid::new_v4().to_string();
    let log =
        AuditLog::new(&guild, AuditAction::ApplyPlan, AuditStatus::Success).with_actor("actor");
    repo.create(&log).await.unwrap();
    let stored: (String, String) =
        sqlx::query_as("SELECT action, status FROM audit_logs WHERE id = $1")
            .bind(log.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, ("apply_plan".into(), "success".into()));

    let legacy = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO audit_logs (id, guild_id, actor_user_id, action, status, created_at)
        VALUES ($1, $2, 'actor', $3, $4, $5::timestamptz - interval '1 second')",
    )
    .bind(legacy)
    .bind(&guild)
    .bind(r#""apply_plan""#)
    .bind(r#""success""#)
    .bind(log.created_at)
    .execute(&pool)
    .await
    .unwrap();
    for (action, status) in [
        (AuditAction::ApplyPlan, AuditStatus::Failed),
        (AuditAction::ConfirmPlan, AuditStatus::Success),
    ] {
        repo.create(&AuditLog::new(&guild, action, status).with_actor("actor"))
            .await
            .unwrap();
    }
    let mut query = AuditLogQuery {
        action: Some(AuditAction::ApplyPlan),
        status: Some(AuditStatus::Success),
        actor_user_id: Some("actor".into()),
        page_size: 1,
        ..Default::default()
    };
    assert_eq!(repo.count_by_guild(&guild, &query).await.unwrap(), 2);
    assert_eq!(
        repo.get_by_guild(&guild, &query).await.unwrap()[0].id,
        log.id
    );
    query.page = 2;
    let rows = repo.get_by_guild(&guild, &query).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, legacy);
    assert_eq!(rows[0].action, AuditAction::ApplyPlan);
    assert_eq!(rows[0].status, AuditStatus::Success);
}
