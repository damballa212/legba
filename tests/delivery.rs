mod common;

use legba::core::{
    conversation,
    delivery::{claim, purge},
    telegram::telegram_context_id,
};
use sqlx::PgPool;
use uuid::Uuid;

async fn status(pool: &PgPool, channel: &str, message: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT status FROM message_delivery WHERE channel_id = $1 AND message_id = $2",
    )
    .bind(channel)
    .bind(message)
    .fetch_optional(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn concurrent_claim_and_send_have_one_winner_and_survive_reconnect() {
    let pool = common::test_pool().await;
    let channel = conversation::discord("1", "2");
    let message = Uuid::new_v4().to_string();
    let acquire = || claim(&pool, &channel, &message);
    let (a, b) = tokio::try_join!(acquire(), acquire()).unwrap();
    let winner = a.xor(b).expect("exactly one claim");
    let (first, second) = tokio::try_join!(winner.begin_send(), winner.begin_send()).unwrap();
    assert_ne!(first, second);
    winner.finish(true).await.unwrap();
    winner.finish(false).await.unwrap();

    for other in [conversation::discord("3", "2"), telegram_context_id(2)] {
        assert!(claim(&pool, &other, &message).await.unwrap().is_some());
    }
    pool.close().await;
    let fresh = common::test_pool().await;
    assert_eq!(
        status(&fresh, &channel, &message).await.as_deref(),
        Some("delivered")
    );
    assert!(claim(&fresh, &channel, &message).await.unwrap().is_none());
}

#[tokio::test]
async fn only_interrupted_processing_can_be_reclaimed() {
    let pool = common::test_pool().await;
    let channel = telegram_context_id(-42);
    let message = Uuid::new_v4().to_string();
    let acquire = || claim(&pool, &channel, &message);
    acquire()
        .await
        .unwrap()
        .unwrap()
        .finish(false)
        .await
        .unwrap();
    let old = acquire().await.unwrap().unwrap();
    assert!(acquire().await.unwrap().is_none());
    let age = || {
        sqlx::query(
            "UPDATE message_delivery SET updated_at = now() - interval '6 minutes'
         WHERE channel_id = $1 AND message_id = $2",
        )
        .bind(&channel)
        .bind(&message)
        .execute(&pool)
    };
    age().await.unwrap();
    let (a, b) = tokio::try_join!(acquire(), acquire()).unwrap();
    let current = a.xor(b).expect("one replacement");
    assert!(!old.begin_send().await.unwrap());
    old.finish(false).await.unwrap();
    assert!(current.begin_send().await.unwrap());
    old.finish(true).await.unwrap();
    age().await.unwrap();
    assert!(acquire().await.unwrap().is_none());
    current.finish(false).await.unwrap();
    assert_eq!(
        status(&pool, &channel, &message).await.as_deref(),
        Some("uncertain")
    );
    assert!(acquire().await.unwrap().is_none());
}

#[tokio::test]
async fn retention_expires_old_records_and_preserves_recent_ones() {
    let pool = common::test_pool().await;
    let channel = conversation::discord("1", &Uuid::new_v4().to_string());
    for message in ["processing", "uncertain", "delivered", "recent"] {
        let work = claim(&pool, &channel, message).await.unwrap().unwrap();
        if message != "processing" {
            assert!(work.begin_send().await.unwrap());
        }
        if message == "delivered" {
            work.finish(true).await.unwrap();
        }
    }
    sqlx::query(
        "UPDATE message_delivery SET updated_at = now() - interval '8 days'
         WHERE channel_id = $1 AND message_id <> 'recent'",
    )
    .bind(&channel)
    .execute(&pool)
    .await
    .unwrap();
    assert!(purge(&pool, 0).await.is_err());
    purge(&pool, 7).await.unwrap();
    for message in ["processing", "uncertain", "delivered"] {
        assert!(status(&pool, &channel, message).await.is_none());
    }
    assert!(claim(&pool, &channel, "recent").await.unwrap().is_none());
    assert!(claim(&pool, &channel, "delivered").await.unwrap().is_some());
}
