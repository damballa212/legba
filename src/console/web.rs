use super::*;
use crate::core::link;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::{sync::Arc, time::Instant};
use tokio::sync::Mutex;
use uuid::Uuid;

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match self {
            Self::Auth => StatusCode::UNAUTHORIZED,
            Self::Limit => StatusCode::TOO_MANY_REQUESTS,
            Self::Stale => StatusCode::CONFLICT,
            _ => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({"error":self.to_string()}))).into_response()
    }
}
struct Access {
    session: Option<(String, Instant)>,
    last: Instant,
    attempts: u16,
    requests: u16,
}
#[derive(Clone)]
struct Panel {
    access: Arc<Mutex<Access>>,
    runtime: Arc<Mutex<Runtime>>,
    store: Store,
}
#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Login {
        password: String,
        code: String,
    },
    Logout,
    Snapshot,
    Save {
        fields: Settings,
    },
    Restart,
    Status,
    Catalog {
        slot: String,
    },
    Check {
        service: String,
    },
    Invite {
        platform: String,
    },
    Mode {
        public: bool,
    },
    Change {
        scope: String,
        version: Uuid,
        action: String,
    },
}

async fn call(
    State(panel): State<Panel>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> Result<Json<Value>> {
    let mut access = panel.access.lock().await;
    if access.last.elapsed() >= Duration::from_secs(60) {
        access.last = Instant::now();
        access.attempts = 0;
        access.requests = 0;
    }
    if access.requests >= 120 {
        return Err(Failure::Limit);
    }
    access.requests += 1;
    if let Action::Login { password, code } = action {
        if access.attempts >= 6 {
            return Err(Failure::Limit);
        }
        access.attempts += 1;
        let store = panel.store.clone();
        tokio::task::spawn_blocking(move || store.login(&code, &password))
            .await
            .map_err(|_| Failure::Storage)??;
        let session = Uuid::new_v4().simple().to_string();
        access.session = Some((store::hash(&session), Instant::now()));
        access.attempts = 0;
        return Ok(Json(json!({"session":session})));
    }
    use subtle::ConstantTimeEq;
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or(Failure::Auth)?;
    if !access.session.as_ref().is_some_and(|(hash, time)| {
        time.elapsed() < Duration::from_secs(8 * 3600)
            && bool::from(hash.as_bytes().ct_eq(store::hash(token).as_bytes()))
    }) {
        return Err(Failure::Auth);
    }
    if matches!(action, Action::Logout) {
        access.session = None;
        return Ok(Json(json!({})));
    }
    drop(access);
    let mut runtime = panel.runtime.lock().await;
    let notice = match action {
        Action::Snapshot => return runtime.snapshot().await.map(Json),
        Action::Status => return runtime.status().map(Json),
        Action::Catalog { slot } => {
            let cfg = settings::parse(&runtime.values)?;
            drop(runtime);
            return Ok(Json(
                json!({"models": platform::catalog(&cfg, &slot).await?}),
            ));
        }
        Action::Save { fields } => {
            runtime.save(fields).await?;
            "Configuración guardada. Reconectando el servicio…".into()
        }
        Action::Restart => {
            runtime.pool()?;
            runtime.start().await?;
            "Reconectando…".into()
        }
        Action::Mode { public } => {
            link::set_mode(runtime.pool()?, public)
                .await
                .map_err(|_| Failure::Database)?;
            "Acceso actualizado.".into()
        }
        Action::Invite { platform } => {
            return platform::invite(
                runtime.pool()?,
                &settings::parse(&runtime.values)?,
                &platform,
            )
            .await
            .map(Json);
        }
        Action::Check { service } => platform::check(&settings::parse(&runtime.values)?, &service)
            .await?
            .into(),
        Action::Change {
            scope,
            version,
            action,
        } => {
            conversations::change(
                runtime.pool()?,
                &settings::parse(&runtime.values)?,
                &scope,
                version,
                &action,
            )
            .await?
        }
        _ => return Err(Failure::Invalid),
    };
    Ok(Json(json!({"notice":notice})))
}

async fn boundary(State(port): State<u16>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let valid = host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}");
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !valid
        || (req.method() == "POST"
            && (origin != Some(format!("http://{host}").as_str())
                || headers.get("x-quip").is_none_or(|v| v != "panel")))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; img-src 'self' data:; frame-ancestors 'none'; form-action 'none'; object-src 'none'; base-uri 'none'"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    res
}

pub(super) fn router(runtime: Runtime, port: u16) -> Router {
    let store = runtime.store.clone();
    let panel = Panel {
        store: store.clone(),
        runtime: Arc::new(Mutex::new(runtime)),
        access: Arc::new(Mutex::new(Access {
            session: None,
            last: Instant::now(),
            attempts: 0,
            requests: 0,
        })),
    };
    let router = Router::new()
        .route(
            "/state",
            get(move || async move { Json(json!({"registered":store.registered()})) }),
        )
        .route("/api", post(call));
    #[cfg(feature = "panel")]
    let router = router
        .route(
            "/",
            get(|| async { axum::response::Html(include_str!("../../web/index.html")) }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../../web/style.css"),
                )
            }),
        )
        .route(
            "/start.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    "import init from './quip.js'; init();",
                )
            }),
        )
        .route(
            "/quip.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../../web/dist/quip.js"),
                )
            }),
        )
        .route(
            "/quip_bg.wasm",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/wasm")],
                    include_bytes!("../../web/dist/quip_bg.wasm").as_slice(),
                )
            }),
        );
    router
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(middleware::from_fn_with_state(port, boundary))
        .with_state(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use tower::ServiceExt;

    const HOST: &str = "127.0.0.1:8787";

    async fn send(app: &Router, host: &str, token: &str, payload: Value) -> (StatusCode, Value) {
        let req = Request::post("/api")
            .header("Host", host)
            .header("Origin", format!("http://{HOST}"))
            .header("X-Quip", "panel")
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn origin_enrollment_session_replacement_and_logout() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store(dir.path().into());
        let app = router(
            Runtime {
                presence: Default::default(),
                store: store.clone(),
                values: Settings::new(),
                db: None,
                child: None,
            },
            8787,
        );
        let snapshot = json!({"op":"snapshot"});
        for request in [
            json!({"op":"status"}),
            json!({"op":"catalog","slot":"public"}),
        ] {
            assert_eq!(
                send(&app, HOST, "", request).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        for host in ["untrusted.invalid:8787", "localhost:8787"] {
            assert_eq!(
                send(&app, host, "", snapshot.clone()).await.0,
                StatusCode::FORBIDDEN
            );
        }
        assert_eq!(
            send(&app, HOST, "", snapshot.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
        let path = dir.path().join("pair");
        let code = Uuid::new_v4().to_string();
        let login = json!({"op":"login","code":code,"password":Uuid::new_v4().to_string()});
        for expiry in [0, u64::MAX] {
            std::fs::write(&path, format!("{expiry} {}", store::hash(&code))).unwrap();
            if expiry == 0 {
                assert_eq!(
                    send(&app, HOST, "", login.clone()).await.0,
                    StatusCode::UNAUTHORIZED
                );
            }
        }
        let first = send(&app, HOST, "", login.clone()).await.1;
        assert!(!path.exists() && store.registered());
        let second = send(&app, HOST, "", login).await.1;
        let old = first["session"].as_str().unwrap();
        let session = second["session"].as_str().unwrap();
        assert_eq!(
            send(&app, HOST, session, json!({"op":"status"})).await.1,
            json!({"running":false,"bots":{}})
        );
        assert_eq!(
            send(&app, HOST, old, snapshot.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send(&app, HOST, session, snapshot.clone()).await.1["ready"],
            false
        );
        assert_eq!(
            send(&app, HOST, session, json!({"op":"logout"})).await.0,
            StatusCode::OK
        );
        assert_eq!(
            send(&app, HOST, session, snapshot).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
}
