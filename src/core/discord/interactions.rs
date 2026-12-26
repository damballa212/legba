use super::DiscordClient;
use crate::core::errors::AppResult;
use serde_json::{Value, json};

impl DiscordClient {
    pub(crate) async fn register_setup(&self, application: u64) -> AppResult<()> {
        // POST upserts one command. Bulk PUT would remove unrelated commands.
        let payload = json!({
            "type": 1,
            "name": "setup",
            "description": "Configure Quip in this channel",
            "contexts": [0],
            "integration_types": [0],
            "options": [{
                "name": "code",
                "description": "One-time link code",
                "type": 3,
                "required": false
            }]
        });
        self.http
            .post(format!(
                "{}/applications/{application}/commands",
                self.base_url
            ))
            .json(&payload)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub(crate) async fn defer_setup(&self, id: u64, token: &str, update: bool) -> AppResult<()> {
        let ack = if update {
            json!({"type":6})
        } else {
            json!({"type":5,"data":{"flags":64}})
        };
        let request = self
            .callbacks
            .post(format!(
                "{}/interactions/{id}/{token}/callback",
                self.base_url
            ))
            .timeout(std::time::Duration::from_secs(3))
            .json(&ack);
        send_callback(request).await
    }

    pub(crate) async fn finish_setup(
        &self,
        application: u64,
        token: &str,
        content: &str,
        components: Vec<Value>,
    ) -> AppResult<()> {
        let request = self
            .callbacks
            .patch(format!(
                "{}/webhooks/{application}/{token}/messages/@original",
                self.base_url
            ))
            .json(
                &json!({"content":content,"components":components,"allowed_mentions":{"parse":[]}}),
            );
        send_callback(request).await
    }
}

// The URL contains a short-lived secret, including in reqwest transport errors.
async fn send_callback(request: reqwest::RequestBuilder) -> AppResult<()> {
    request
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.without_url())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_json, body_partial_json, header_exists, method, path},
    };

    #[tokio::test]
    async fn registers_only_setup_and_replies_privately() {
        let server = MockServer::start().await;
        let mut client = DiscordClient::new("fake".into()).unwrap();
        client.base_url = server.uri();
        Mock::given(method("POST"))
            .and(path("/applications/1/commands"))
            .and(header_exists("authorization"))
            .and(body_partial_json(json!({
                "name":"setup","contexts":[0],
                "options":[{"name":"code","type":3,"required":false}]
            })))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&server)
            .await;
        for (id, payload) in [
            (2, json!({"type":5,"data":{"flags":64}})),
            (3, json!({"type":6})),
        ] {
            Mock::given(method("POST"))
                .and(path(format!("/interactions/{id}/fake/callback")))
                .and(body_json(payload))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
                .await;
        }
        Mock::given(method("PATCH"))
            .and(path("/webhooks/1/fake/messages/@original"))
            .and(body_json(
                json!({"content":"ok","components":[],"allowed_mentions":{"parse":[]}}),
            ))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        client.register_setup(1).await.unwrap();
        client.defer_setup(2, "fake", false).await.unwrap();
        client.defer_setup(3, "fake", true).await.unwrap();
        client.finish_setup(1, "fake", "ok", vec![]).await.unwrap();
        assert!(
            server.received_requests().await.unwrap()[1..]
                .iter()
                .all(|r| !r.headers.contains_key("authorization"))
        );
        let error = client
            .defer_setup(4, "private-test", false)
            .await
            .unwrap_err();
        assert!(!format!("{error:?}").contains("private-test"));
    }
}
