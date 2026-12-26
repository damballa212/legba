use super::{AppState, build_router};
use crate::core::{
    discord::DiscordClient,
    plans::{self, PlanStatus},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, header, method, path},
};
mod common {
    use crate as legba;
    include!("../../tests/common/mod.rs");
}

async fn send(app: &Router, route: &str, body: Value) -> (u16, Value) {
    let req = Request::post(format!("/guilds/1/plans{route}"))
        .header("content-type", "application/json")
        .header("x-api-key", "test-admin-token")
        .header("x-discord-access-token", "fixture-user")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn mock_app(expected_writes: u64) -> (Router, MockServer, sqlx::PgPool) {
    let server = MockServer::start().await;
    let pool = common::test_pool().await;
    let mut state = AppState::for_tests();
    state.db = Some(pool.clone());
    state.discord = Some(DiscordClient::mock(server.uri()));
    let roles = json!([{"id":"1","name":"@everyone","permissions":"1040","position":0,"color":0,"hoist":false,"managed":false,"mentionable":false}]);
    let user = json!({"id":"3","bot":false});
    let bot = json!({"id":"4","username":"quip","discriminator":"0","bot":true});
    Mock::given(method("GET"))
        .and(path("/users/@me"))
        .and(header("authorization", "Bearer fixture-user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&user))
        .mount(&server)
        .await;
    for (url, body) in [
        ("/users/@me", bot.clone()),
        (
            "/guilds/1",
            json!({"id":"1","name":"Demo","owner_id":"3","roles":roles}),
        ),
        ("/guilds/1/members/3", json!({"user":user,"roles":[]})),
        ("/guilds/1/members/4", json!({"user":bot,"roles":[]})),
        ("/guilds/1/roles", roles),
        (
            "/guilds/1/channels",
            json!([{"id":"2","guild_id":"1","name":"before","type":0,"permission_overwrites":[]}]),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(url))
            .and(header("authorization", "Bot fixture"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("PATCH"))
        .and(path("/channels/2"))
        .and(body_json(json!({"name":"after"})))
        .respond_with(ResponseTemplate::new(200))
        .expect(expected_writes)
        .mount(&server)
        .await;
    (build_router(state), server, pool)
}

async fn prepare(app: &Router, partial: bool) -> Uuid {
    let mut actions = vec![
        json!({"kind":"rename_channel","channel_id":"2","old_name":"before","new_name":"after"}),
    ];
    if partial {
        actions.push(json!({"kind":"create_category","name":"unavailable","position":null}));
    }
    let (status, created) = send(app, "", json!({"actions":actions})).await;
    assert_eq!(status, 201, "{created}");
    let id: Uuid = serde_json::from_value(created["plan"]["id"].clone()).unwrap();
    for (step, expected) in [
        ("confirm", 422),
        ("dry-run", 200),
        ("confirm", 200),
        ("dry-run", 422),
    ] {
        let (status, body) = send(app, &format!("/{id}/{step}"), json!({})).await;
        assert_eq!(status, expected, "{step} {body}");
    }
    id
}

#[tokio::test]
async fn concurrent_apply_has_one_winner_one_audit_and_persistent_undo() {
    let (app, server, pool) = mock_app(1).await;
    Mock::given(method("PATCH"))
        .and(path("/channels/2"))
        .and(body_json(json!({"name":"before"})))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let id = prepare(&app, false).await;
    let route = format!("/{id}/apply");
    let (a, b) = tokio::join!(send(&app, &route, json!({})), send(&app, &route, json!({})));
    assert!(matches!((a.0, b.0), (200, 422) | (422, 200)), "{a:?} {b:?}");
    assert_eq!(
        plans::load_plan(&pool, id).await.unwrap().status,
        PlanStatus::Applied
    );
    let count:i64=sqlx::query_scalar("SELECT count(*) FROM audit_logs WHERE action='apply_plan' AND actor_user_id='3' AND metadata->>'plan_id'=$1").bind(id.to_string()).fetch_one(&pool).await.unwrap();
    assert_eq!(count, 1);
    let route = format!("/{id}/rollback");
    assert_eq!(send(&app, &route, json!({})).await.0, 200);
    assert_eq!(send(&app, &route, json!({})).await.0, 422);
    assert_eq!(
        plans::load_plan(&pool, id).await.unwrap().status,
        PlanStatus::RolledBack
    );
    let steps = plans::load_execution_steps(&pool, id).await.unwrap();
    assert_eq!(steps[0].status, plans::ExecutionStepStatus::RolledBack);
    assert!(steps[0].rollback_action.is_some());
}

#[tokio::test]
async fn partial_failure_keeps_the_first_step_and_blocks_replay() {
    let (app, server, pool) = mock_app(1).await;
    Mock::given(method("POST"))
        .and(path("/guilds/1/channels"))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .mount(&server)
        .await;
    let id = prepare(&app, true).await;
    let route = format!("/{id}/apply");
    let (status, result) = send(&app, &route, json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(result["success"], false);
    assert_eq!(send(&app, &route, json!({})).await.0, 422);
    assert_eq!(
        plans::load_plan(&pool, id).await.unwrap().status,
        PlanStatus::Reconciliation
    );
    let steps = plans::load_execution_steps(&pool, id).await.unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps[0].rollback_action.is_some());
    assert_eq!(steps[1].status, plans::ExecutionStepStatus::Uncertain);
}

#[tokio::test]
async fn empty_and_manual_only_plans_are_not_saved() {
    let (app, _server, pool) = mock_app(0).await;
    for (path, request) in [
        ("", json!({"actions":[]})),
        ("/generate", json!({"mode":"aggressive"})),
    ] {
        let (status, body) = send(&app, path, request).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["validation"]["valid"], false);
        assert_eq!(body["plan"]["actions"], json!([]));
        if path == "/generate" {
            assert!(body["audit_summary"]["critical"].as_u64().unwrap() > 0);
        }
        let id = serde_json::from_value(body["plan"]["id"].clone()).unwrap();
        assert!(matches!(
            plans::load_plan(&pool, id).await,
            Err(crate::core::errors::AppError::PlanNotFound(_))
        ));
    }
}

#[tokio::test]
async fn unauthorized_last_action_rejects_the_entire_draft() {
    let (app, _server, _pool) = mock_app(0).await;
    let actions = json!([
        {"kind":"rename_channel","channel_id":"2","old_name":"before","new_name":"after"},
        {"kind":"modify_role_permissions","role_id":"1","role_name":"@everyone",
         "old_permissions":1040,"new_permissions":1024}
    ]);
    let (status, body) = send(&app, "", json!({"actions": actions})).await;
    assert_eq!(status, 401, "{body}");
}
