#![cfg(feature = "discord-admin")]

//! Exercise the production router rather than a parallel role model.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use legba::app::{AppState, build_router};
use tower::ServiceExt;

#[tokio::test]
async fn administrative_routes_require_independent_proof_before_parsing_actions() {
    let router = build_router(AppState::for_tests());
    for action in ["dry-run", "confirm", "apply", "rollback"] {
        for headers in [
            vec![("x-api-key", "test-admin-token")],
            vec![
                ("x-api-key", "test-admin-token"),
                ("x-discord-access-token", "test-admin-token"),
            ],
            vec![("x-discord-access-token", "fixture")],
            vec![
                ("x-api-key", "test-admin-token"),
                ("x-discord-access-token", "fixture"),
                ("x-discord-access-token", "second"),
            ],
        ] {
            let mut req = Request::post(format!("/guilds/1/plans/invalid/{action}"));
            for (header, value) in headers {
                req = req.header(header, value);
            }
            let res = router
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        }
    }
}
