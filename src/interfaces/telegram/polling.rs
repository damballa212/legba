use super::{
    Admission, AppError, AppState, Duration, TelegramClient, TelegramUpdate, enqueue, warn,
};
use crate::core::errors::AppResult;
use tokio::time::sleep;

pub async fn poll(state: AppState) -> AppResult<()> {
    if state.config.telegram_webhook_secret.is_some() {
        return Ok(());
    }
    let Some(token) = &state.config.telegram_bot_token else {
        return Ok(());
    };
    let client = TelegramClient::new(token.expose_secret().to_owned())?;
    poll_with_client(state, client).await
}

async fn poll_with_client(state: AppState, client: TelegramClient) -> AppResult<()> {
    let mut checked = false;
    let mut offset = 0;
    let mut delay = 1;
    loop {
        let result = async {
            if !checked {
                client.check_polling().await?;
                checked = true;
            }
            client.updates(offset).await
        }
        .await;
        crate::core::logging::connection(
            "telegram",
            result.is_ok(),
            state.telegram_bot_username.as_deref(),
        );
        match result {
            Err(err @ AppError::Config(_)) => return Err(err),
            Err(_) => {
                warn!(delay, "Telegram polling failed, retrying");
                sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(60);
            }
            Ok(updates) => {
                delay = 1;
                if !admit_batch(&mut offset, updates, |update| enqueue(&state, update)) {
                    sleep(Duration::from_millis(500)).await;
                }
            }
        }
    }
}

// The next call confirms every update below offset, including ignored
// updates. Leave the first rejected update and its entire suffix pending.
fn admit_batch(
    offset: &mut i64,
    updates: Vec<TelegramUpdate>,
    mut submit: impl FnMut(&TelegramUpdate) -> Admission,
) -> bool {
    for update in updates {
        if update.update_id < *offset {
            continue;
        }
        if matches!(submit(&update), Admission::Full) {
            return false;
        }
        *offset = update.update_id.saturating_add(1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::AppConfig;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, path},
    };

    fn state() -> AppState {
        AppState::for_tests_with_config(
            AppConfig::from_pairs([
                ("DATABASE_URL", "unused"),
                ("TELEGRAM_BOT_TOKEN", "fixture"),
            ])
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn queue_pressure_leaves_rejected_update_and_suffix_unconfirmed() {
        let mut offset = 10;
        let updates = (9..15)
            .map(|id| serde_json::from_value(json!({"update_id":id})).unwrap())
            .collect();
        let mut seen = vec![];
        assert!(!admit_batch(&mut offset, updates, |update| {
            seen.push(update.update_id);
            match update.update_id {
                10 => Admission::Ignored,
                11 => Admission::Accepted,
                _ => Admission::Full,
            }
        }));
        assert_eq!(seen, [10, 11, 12]);
        assert_eq!(offset, 12);
    }

    #[tokio::test]
    async fn existing_webhook_is_never_modified_or_polled() {
        let server = MockServer::start().await;
        Mock::given(path("/botfixture/getWebhookInfo"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"ok":true,"result":{"url":"https://example.org/private"}}),
                ),
            )
            .mount(&server)
            .await;
        let err = poll_with_client(state(), TelegramClient::mock(server.uri()))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("TELEGRAM_WEBHOOK_SECRET"));
        assert!(!err.contains("private"));
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn polling_advances_offset_and_stops_on_conflict() {
        let server = MockServer::start().await;
        Mock::given(path("/botfixture/getWebhookInfo"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"ok":true,"result":{"url":""}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/botfixture/getUpdates"))
            .and(body_partial_json(
                json!({"timeout":25,"offset":0,"allowed_updates":["message","callback_query"]}),
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"ok":true,"result":[{"update_id":104},{"update_id":105,"message":{"text":"malformed"}}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/botfixture/getUpdates"))
            .and(body_partial_json(json!({"offset":106})))
            .respond_with(ResponseTemplate::new(409))
            .expect(1)
            .mount(&server)
            .await;
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            poll_with_client(state(), TelegramClient::mock(server.uri())),
        )
        .await
        .unwrap();
        assert!(matches!(result, Err(AppError::Config(_))));
    }
}
