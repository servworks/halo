//! Integration & security tests for modular `halo-bff` (OIDC+PKCE+nonce, CSRF, all 7 compiled plugins, and external HTTP/UDS plugin API).

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Request, StatusCode, header},
    response::{
        IntoResponse,
        sse::{Event as SseEvent, Sse},
    },
    routing::{get, patch, post, put},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use halo_bff::{
    AppState, build_router,
    config::{HaloConfig, OidcConfig, RunMode},
    external::ExternalPluginSpec,
    registry::PluginRegistry,
};
use halo_core::MockHaloTransport;
use halo_plugin_bank::bff::{
    init_pins_db, read_bank_caches_and_storage, read_bank_paths, read_bank_tokens,
};
use halo_plugin_cast::{
    bff::{CastPlugin, CastPluginConfig, decode_cast_sse_frame},
    protocol::{LogStreamEvent, PutSecretReq, TriggerRunReq},
};
use halo_plugin_gate::{
    bff::{GatePlugin, GatePluginConfig},
    protocol::UpdatePersonReq,
};
use halo_plugin_info::{
    bff::{InfoPlugin, InfoPluginConfig, load_snapshot_from_dirs, mutate_dump_targets},
    protocol::{DumpAction, DumpChangeRequest},
    state::InfoStore,
};
use halo_plugin_silo::{
    bff::{SiloPlugin, SiloPluginConfig, parse_lifecycle_xml, serialize_lifecycle_xml},
    protocol::{LifecycleRule, PresignReq},
    state::SiloStore,
};
use halo_plugin_veco::{
    bff::{VecoPlugin, VecoPluginConfig, highlight_code_html, render_markdown_safe},
    protocol::RepoTab,
    state::VecoStore,
};
use halo_plugin_warp::bff::{read_warp_sqlite_snapshot, sign_warp_internal_request};
use hmac::{Hmac, Mac};
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::net::{TcpListener, UnixListener};
use tower::ServiceExt;

async fn spawn_mock_http(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{addr}")
}

fn fake_jwt(payload: serde_json::Value) -> String {
    let h = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
    let p = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
    format!("{h}.{p}.sig")
}

#[tokio::test]
async fn oidc_pkce_nonce_userinfo_sub_and_global_signout_are_enforced() {
    #[derive(Clone, Default)]
    struct IdpState {
        nonce_override: Arc<Mutex<Option<String>>>,
        userinfo_sub: Arc<Mutex<String>>,
        issuer: Arc<Mutex<String>>,
        seen_nonce: Arc<Mutex<String>>,
    }

    let idp = IdpState {
        nonce_override: Arc::new(Mutex::new(None)),
        userinfo_sub: Arc::new(Mutex::new("sub-alice".into())),
        issuer: Arc::new(Mutex::new(String::new())),
        seen_nonce: Arc::new(Mutex::new(String::new())),
    };

    let mock_idp = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(|State(st): State<IdpState>| async move {
                let iss = st.issuer.lock().unwrap().clone();
                Json(json!({
                    "issuer": iss,
                    "authorization_endpoint": format!("{iss}/authorize"),
                    "token_endpoint": format!("{iss}/token"),
                    "userinfo_endpoint": format!("{iss}/userinfo"),
                }))
            }),
        )
        .route(
            "/token",
            post(|State(st): State<IdpState>| async move {
                let iss = st.issuer.lock().unwrap().clone();
                let nonce = st
                    .nonce_override
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| st.seen_nonce.lock().unwrap().clone());
                let exp = halo_bff::auth::unix_now() + 600;
                let id_token = fake_jwt(json!({
                    "iss": iss,
                    "aud": "halo-client",
                    "sub": "sub-alice",
                    "preferred_username": "alice@bresilla.com",
                    "silo_role": ["silo_admin"],
                    "nonce": nonce,
                    "exp": exp,
                }));
                Json(json!({ "id_token": id_token, "access_token": "tok-123" }))
            }),
        )
        .route(
            "/userinfo",
            get(|State(st): State<IdpState>| async move {
                let sub = st.userinfo_sub.lock().unwrap().clone();
                Json(json!({
                    "sub": sub,
                    "preferred_username": "alice",
                    "silo_role": ["silo_admin"],
                }))
            }),
        )
        .with_state(idp.clone());

    let issuer = spawn_mock_http(mock_idp).await;
    *idp.issuer.lock().unwrap() = issuer.clone();

    let mut cfg = HaloConfig::default_for("silo", "127.0.0.1:0".parse().unwrap());
    cfg.public_origin = "https://silo.bresilla.com".into();
    cfg.alias_origins = vec!["https://storage.bresilla.com".into()];
    cfg.oidc = Some(OidcConfig {
        issuer: issuer.clone(),
        client_id: "halo-client".into(),
        client_secret: "super-secret-client".into(),
        cookie_secret: "0123456789abcdef0123456789abcdef".into(),
        redirect_url: "http://127.0.0.1:8090/oauth2/callback".into(),
        prefix: "/oauth2".into(),
        cookie_name: "_silo_login".into(),
        groups_claim: "silo_role".into(),
        session_ttl_sec: 3600,
        scope: "openid email profile".into(),
        sign_out_url: "https://gate.bresilla.com/auth/logout".into(),
        allowed_logout_hosts: vec!["gate.bresilla.com".into()],
    });
    let state = AppState::build(cfg).unwrap();
    let app = build_router(state).unwrap();

    let start_resp = app
        .clone()
        .oneshot(
            Request::get("/oauth2/start?rd=/buckets")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(start_resp.status(), StatusCode::FOUND);
    let loc = start_resp
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    let parsed_loc = url::Url::parse(loc).unwrap();
    let params: BTreeMap<String, String> = parsed_loc.query_pairs().into_owned().collect();
    assert_eq!(
        params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state_param = params.get("state").unwrap().clone();
    let nonce_param = params.get("nonce").unwrap().clone();
    assert!(!nonce_param.is_empty());
    *idp.seen_nonce.lock().unwrap() = nonce_param;
    let tx_cookie = start_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    *idp.nonce_override.lock().unwrap() = Some("wrong-nonce".into());
    let bad_nonce = app
        .clone()
        .oneshot(
            Request::get(format!("/oauth2/callback?code=abc&state={state_param}"))
                .header(header::COOKIE, &tx_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_nonce.status(), StatusCode::FORBIDDEN);
    *idp.nonce_override.lock().unwrap() = None;

    *idp.userinfo_sub.lock().unwrap() = "sub-mallory".into();
    let bad_sub = app
        .clone()
        .oneshot(
            Request::get(format!("/oauth2/callback?code=abc&state={state_param}"))
                .header(header::COOKIE, &tx_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_sub.status(), StatusCode::FORBIDDEN);
    *idp.userinfo_sub.lock().unwrap() = "sub-alice".into();

    let alias_start = app
        .clone()
        .oneshot(
            Request::get("/oauth2/start?rd=/buckets")
                .header(header::HOST, "git.bresilla.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(alias_start.status(), StatusCode::FOUND);
    assert_eq!(
        alias_start.headers().get(header::LOCATION).unwrap(),
        "http://127.0.0.1:8090/oauth2/start?rd=%2Fbuckets"
    );
    assert!(alias_start.headers().get(header::SET_COOKIE).is_none());

    let ok_cb = app
        .clone()
        .oneshot(
            Request::get(format!("/oauth2/callback?code=abc&state={state_param}"))
                .header(header::COOKIE, "other_cookie=1")
                .header(header::COOKIE, &tx_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_cb.status(), StatusCode::FOUND);
    assert_eq!(ok_cb.headers().get(header::LOCATION).unwrap(), "/buckets");
    let sess_cookie = ok_cb
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .next()
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();

    let repeat_cb = app
        .clone()
        .oneshot(
            Request::get("/oauth2/callback?code=stale&state=stale")
                .header(header::COOKIE, &sess_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(repeat_cb.status(), StatusCode::FOUND);
    assert_eq!(repeat_cb.headers().get(header::LOCATION).unwrap(), "/");

    let fwd = app
        .clone()
        .oneshot(
            Request::get("/oauth2/auth")
                .header(header::COOKIE, &sess_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fwd.status(), StatusCode::ACCEPTED);
    assert_eq!(fwd.headers().get("x-auth-request-user").unwrap(), "alice");

    let logout = app
        .clone()
        .oneshot(
            Request::get("/oauth2/sign_out?rd=https://evil.example/phish")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::FOUND);
    assert_eq!(
        logout.headers().get(header::LOCATION).unwrap(),
        "https://gate.bresilla.com/auth/logout"
    );

    // 6. Header spoofing is ignored when OIDC is enabled (X-Auth-Request-User / X-Forwarded-* cannot bypass OIDC)
    let spoof = app
        .clone()
        .oneshot(
            Request::get("/bff/v1/session")
                .header("x-auth-request-user", "bresilla")
                .header("x-auth-request-groups", "admin,silo_admin")
                .header("x-forwarded-preferred-username", "bresilla")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let spoof_json: serde_json::Value =
        serde_json::from_slice(&spoof.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(spoof_json["identity"]["user"].is_null());
    assert_eq!(spoof_json["is_admin"], false);

    // 7. CRLF injection in logout redirect is rejected
    assert_eq!(
        halo_bff::auth::validate_logout_redirect(
            Some("/ok\r\nSet-Cookie: evil=1"),
            "https://gate.bresilla.com/auth/logout",
            &["gate.bresilla.com".into()]
        ),
        "https://gate.bresilla.com/auth/logout"
    );

    // 8. Only active --app plugin routes are mounted (silo must NOT mount /bff/v1/info/*)
    let wrong_plugin = app
        .oneshot(
            Request::get("/bff/v1/info/snapshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        wrong_plugin
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .contains("text/html")
    );
}

#[tokio::test]
async fn csrf_alias_same_origin_and_metrics_loopback_guard_work() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = HaloConfig::default_for("info", "127.0.0.1:0".parse().unwrap());
    cfg.mode = RunMode::Fixture;
    cfg.dev_user = Some("alice".into());
    cfg.dev_roles = vec!["admin".into()];
    cfg.public_origin = "https://info.bresilla.com".into();
    cfg.alias_origins = vec!["https://status.bresilla.com".into()];

    let mut reg = PluginRegistry::new();
    reg.register(Arc::new(InfoPlugin::new(InfoPluginConfig {
        status_data_dir: tmp.path().join("status"),
        dump_dir: tmp.path().join("dump"),
    })));
    let state = AppState::build_with_registry(cfg, reg).unwrap();
    let app = build_router(state).unwrap();

    let sess_resp = app
        .clone()
        .oneshot(Request::get("/bff/v1/session").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(sess_resp.status(), StatusCode::OK);
    let csrf_cookie = sess_resp
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let body = sess_resp.into_body().collect().await.unwrap().to_bytes();
    let sess_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let csrf_token = sess_json["csrf_token"].as_str().unwrap().to_owned();

    let payload = json!({
        "name": "offsite",
        "kind": "restic",
        "repository": "s3:https://silo.bresilla.com/backups",
        "keep": "14d 8w"
    });

    let evil = app
        .clone()
        .oneshot(
            Request::post("/bff/v1/info/dump/add")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::COOKIE, &csrf_cookie)
                .header("x-halo-csrf", &csrf_token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(evil.status(), StatusCode::FORBIDDEN);

    let no_csrf = app
        .clone()
        .oneshot(
            Request::post("/bff/v1/info/dump/add")
                .header(header::ORIGIN, "https://status.bresilla.com")
                .header(header::COOKIE, &csrf_cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);

    let ok = app
        .clone()
        .oneshot(
            Request::post("/bff/v1/info/dump/add")
                .header(header::ORIGIN, "https://status.bresilla.com")
                .header(header::COOKIE, &csrf_cookie)
                .header("x-halo-csrf", &csrf_token)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);

    let mut direct_req = Request::get("/metrics").body(Body::empty()).unwrap();
    direct_req
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(
            "127.0.0.1:44444".parse::<SocketAddr>().unwrap(),
        ));
    let m_ok = app.clone().oneshot(direct_req).await.unwrap();
    assert_eq!(m_ok.status(), StatusCode::OK);

    let mut proxied_req = Request::get("/metrics")
        .header("x-forwarded-for", "198.51.100.1")
        .body(Body::empty())
        .unwrap();
    proxied_req
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(
            "127.0.0.1:44444".parse::<SocketAddr>().unwrap(),
        ));
    let m_forbid = app.oneshot(proxied_req).await.unwrap();
    assert_eq!(m_forbid.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn gate_hosts_identity_pages_without_booting_the_protected_dashboard() {
    let config = HaloConfig::default_for("gate", "127.0.0.1:0".parse().unwrap());
    let router = build_router(AppState::build(config).unwrap()).unwrap();
    for page in [
        "login",
        "authorize",
        "cli",
        "profile",
        "reset",
        "logout",
        "signed-out",
    ] {
        let resp = router
            .clone()
            .oneshot(
                Request::get(format!("/auth/{page}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(resp.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(
            resp.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        let html = std::str::from_utf8(&body).unwrap();
        for required in [
            "/assets/halo.css?",
            "/assets/init.js?",
            "/assets/gate-identity.js?",
            "account-styles",
            "account-modes",
            "account-density",
        ] {
            assert!(html.contains(required), "{page}: {required}");
        }
        assert!(!html.contains("/ui/") && !html.contains("/assets/boot.js"));
    }
    let css = router
        .clone()
        .oneshot(
            Request::get("/assets/halo.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(css.status(), StatusCode::OK);
    let css_bytes = css.into_body().collect().await.unwrap().to_bytes();
    let css_str = std::str::from_utf8(&css_bytes).unwrap();
    for needle in [
        r#":root[data-density="loose"]"#,
        r#":root[data-density="normal"]"#,
        r#":root[data-density="dense"]"#,
        "--density: 0.9;",
        "--density: 0.8;",
        "--site-space: calc(8px * var(--density));",
    ] {
        assert!(
            css_str.contains(needle),
            "missing CSS density token: {needle}"
        );
    }
    let init_js = router
        .clone()
        .oneshot(Request::get("/assets/init.js").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(init_js.status(), StatusCode::OK);
    let init_bytes = init_js.into_body().collect().await.unwrap().to_bytes();
    let init_str = std::str::from_utf8(&init_bytes).unwrap();
    for needle in [
        "bresilla_density",
        "site-density",
        "data-density",
        "validDensity",
    ] {
        assert!(
            init_str.contains(needle),
            "missing init.js density hook: {needle}"
        );
    }
    let script = router
        .oneshot(
            Request::get("/assets/gate-identity.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(script.status(), StatusCode::OK);
    let data = script.into_body().collect().await.unwrap().to_bytes();
    let js = std::str::from_utf8(&data).unwrap();
    assert!(js.contains("/api/v1/browser/") && !js.contains("/ui/"));
}

#[test]
fn silo_lifecycle_xml_roundtrip_and_info_dump_atomic_io_work() {
    let mut tags = BTreeMap::new();
    tags.insert("tier".into(), "archive".into());
    let rules = vec![LifecycleRule {
        id: "full-rule".into(),
        prefix: "backups/".into(),
        status: "Enabled".into(),
        expiry_days: Some(90),
        expiry_date: None,
        noncurrent_expiry_days: Some(30),
        abort_incomplete_multipart_days: Some(7),
        object_size_greater_than: Some(1024),
        object_size_less_than: Some(10_485_760),
        filter_tags: tags,
        storage_class: Some("GLACIER".into()),
    }];
    let xml = serialize_lifecycle_xml(&rules).unwrap();
    let parsed = parse_lifecycle_xml(&xml).unwrap();
    assert_eq!(parsed, rules);

    let tmp = TempDir::new().unwrap();
    let status_dir = tmp.path().join("status");
    let dump_dir = tmp.path().join("dump");
    std::fs::create_dir_all(&status_dir).unwrap();
    std::fs::write(
        status_dir.join("hive.json"),
        r#"{"at": 1700000000, "containers": [{"unit":"container@silo.service","active":"failed","sub":"failed"}]}"#,
    )
    .unwrap();
    let snap = load_snapshot_from_dirs(&status_dir, &dump_dir, 1700000100);
    assert!(
        snap.problems
            .iter()
            .any(|p| p.text.contains("container silo is failed"))
    );

    mutate_dump_targets(
        &dump_dir,
        DumpAction::Add,
        &DumpChangeRequest {
            name: "cold1".into(),
            kind: Some("btrbk".into()),
            host: Some("pc2.warp".into()),
            user: Some("dump".into()),
            keep: Some("14d 8w".into()),
            ..Default::default()
        },
    )
    .unwrap();
    mutate_dump_targets(
        &dump_dir,
        DumpAction::Remove,
        &DumpChangeRequest {
            name: "cold1".into(),
            ..Default::default()
        },
    )
    .unwrap();
    mutate_dump_targets(
        &dump_dir,
        DumpAction::Forget,
        &DumpChangeRequest {
            name: "cold1".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        load_snapshot_from_dirs(&status_dir, &dump_dir, 1700000100)
            .targets
            .is_empty()
    );
}

#[test]
fn bank_sqlite_pins_migration_and_warp_hmac_and_sqlite_snapshot_work() {
    let tmp = TempDir::new().unwrap();
    let legacy = tmp.path().join("pins.json");
    std::fs::write(
        &legacy,
        r#"{"hive-os":{"storePath":"/nix/store/0123456789abcdefghijklmnopqrstuv-nixos","source":"api","updated":"2026-12-01"}}"#,
    )
    .unwrap();
    let db = init_pins_db(&tmp.path().join("pins.db"), Some(&legacy)).unwrap();
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM pins", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);

    // Bank read-only SQLite reader against real bank server.db schema
    let bank_db = tmp.path().join("bank_server.db");
    let bconn = Connection::open(&bank_db).unwrap();
    bconn
        .execute_batch(
            "CREATE TABLE cache (id INT PRIMARY KEY, name TEXT, is_public INT, deleted_at TEXT);
             INSERT INTO cache VALUES (1, 'packages', 1, NULL);
             CREATE TABLE nar (id INT PRIMARY KEY, nar_size INT);
             INSERT INTO nar VALUES (1, 4096);
             CREATE TABLE object (id INT PRIMARY KEY, cache_id INT, nar_id INT, store_path TEXT, created_at TEXT, system TEXT);
             INSERT INTO object VALUES (1, 1, 1, '/nix/store/0123456789abcdefghijklmnopqrstuv-halo-0.1.0', '2026-12-13', 'x86_64-linux');
             CREATE TABLE chunk (id INT PRIMARY KEY, state TEXT, chunk_size INT, file_size INT);
             INSERT INTO chunk VALUES (1, 'V', 4096, 2048);
             CREATE TABLE token (jti TEXT PRIMARY KEY, name TEXT, subject TEXT, expires_at TEXT, revoked INT, created_at TEXT);
             INSERT INTO token VALUES ('jti-1', 'packages:push', 'ci', NULL, 0, '2026-12-13');",
        )
        .unwrap();
    drop(bconn);
    let (bcaches, bstorage, _) = read_bank_caches_and_storage(&bank_db).unwrap();
    assert_eq!(bcaches.len(), 1);
    assert_eq!(bcaches[0].name, "packages");
    assert_eq!(bcaches[0].path_count, 1);
    assert_eq!(bstorage.stored_bytes, 2048);
    let bpaths = read_bank_paths(&bank_db, "packages").unwrap();
    assert_eq!(bpaths.len(), 1);
    let btokens = read_bank_tokens(&bank_db).unwrap();
    assert_eq!(btokens.len(), 1);
    assert_eq!(btokens[0].id, "jti-1");

    let secret = "0123456789abcdef0123456789abcdef";
    let body = br#"{"session_id":"s1"}"#;
    let (ts, nonce, sig) =
        sign_warp_internal_request(secret, "POST", "/internal/v1/ssh/kill-session", body).unwrap();
    let body_hash = hex::encode(Sha256::digest(body));
    let canonical = format!("POST\n/internal/v1/ssh/kill-session\n{ts}\n{nonce}\n{body_hash}");
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(canonical.as_bytes());
    assert_eq!(sig, hex::encode(mac.finalize().into_bytes()));

    let warp_db = tmp.path().join("warp.db");
    let conn = Connection::open(&warp_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE organizations (id TEXT, name TEXT, slug TEXT, quick_enroll_enabled INT, snapshot_version INT, created_at TEXT);
         INSERT INTO organizations VALUES ('o1', 'Servworks', 'servworks', 1, 3, '2026-12-01');
         CREATE TABLE devices (endpoint_id TEXT, organization_id TEXT, name TEXT, device_type TEXT, tenant_ipv6 TEXT, public_ip TEXT, agent_connected INT, last_seen TEXT);
         INSERT INTO devices VALUES ('e1', 'o1', 'hive', 'server', 'fd00::1', '1.2.3.4', 1, '2026-12-13');",
    )
    .unwrap();
    drop(conn);
    let wsnap = read_warp_sqlite_snapshot(&warp_db).unwrap();
    assert_eq!(wsnap.stats.organizations, 1);
    assert_eq!(wsnap.stats.devices_online, 1);
}

#[tokio::test]
async fn cast_sse_base64_gate_update_and_veco_uds_markdown_highlighting_work() {
    let chunk_b64 = STANDARD.encode("hello from nix build\n");
    assert_eq!(
        decode_cast_sse_frame("data", &chunk_b64),
        Some(LogStreamEvent::Data {
            chunk: "hello from nix build\n".into()
        })
    );

    let cast_mock = Router::new()
        .route(
            "/api/v1/runs",
            get(|headers: HeaderMap| async move {
                if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some("cast.bresilla.com") {
                    return (StatusCode::BAD_REQUEST, Json(json!({"error":"host not allowed"}))).into_response();
                }
                Json(json!([{"id":"r1","repo":"servworks/halo","branch":"main","status":"running"}])).into_response()
            }),
        )
        .route(
            "/api/v1/runs/r1",
            get(|| async {
                Json(json!({"id":"r1","repo":"servworks/halo","branch":"main","status":"running"}))
            }),
        )
        .route(
            "/api/v1/runs/r1/jobs",
            get(|| async {
                Json(json!([{"id":"j1","attr":"packages.x86_64-linux.default","system":"x86_64-linux","status":"succeeded"}]))
            }),
        )
        .route(
            "/api/v1/repos/servworks/halo/trigger",
            post(|| async { Json(json!({"id":"r2"})) }),
        )
        .route(
            "/api/v1/repos/servworks/halo/secrets/TOKEN",
            put(|| async { StatusCode::NO_CONTENT }),
        )
        .route("/api/v1/repos", get(|| async { Json(json!([])) }))
        .route(
            "/readyz",
            get(|| async {
                Json(json!({"status":"ready","service":"cast","version":"0.1.10","checks":{}}))
            }),
        )
        .route(
            "/api/v1/jobs/j1/log/stream",
            get(move || {
                let encoded = chunk_b64.clone();
                async move {
                    let s = futures_util::stream::iter(vec![
                        Ok::<_, Infallible>(
                            SseEvent::default()
                                .event("reset")
                                .data(r#"{"offset":0,"truncated":false}"#),
                        ),
                        Ok(SseEvent::default().event("data").data(encoded)),
                        Ok(SseEvent::default().event("done").data("{}")),
                    ]);
                    Sse::new(s)
                }
            }),
        );
    let cast_url = spawn_mock_http(cast_mock).await;
    let cast_plugin = CastPlugin::new(CastPluginConfig {
        url: cast_url,
        host: Some("cast.bresilla.com".into()),
        ..Default::default()
    });
    let ov = cast_plugin.backend().overview().await.unwrap();
    assert_eq!(ov.runs.len(), 1);
    assert_eq!(ov.runs[0].repo, "servworks/halo");
    let detail = cast_plugin.backend().run_detail("r1").await.unwrap();
    assert_eq!(detail.jobs.len(), 1);
    assert_eq!(detail.jobs[0].id, "j1");
    cast_plugin
        .backend()
        .trigger_run(&TriggerRunReq {
            repo: "servworks/halo".into(),
            branch: Some("main".into()),
            commit: None,
        })
        .await
        .unwrap();
    cast_plugin
        .backend()
        .put_secret(&PutSecretReq {
            name: "TOKEN".into(),
            value: "secret".into(),
            repo: Some("servworks/halo".into()),
            refs: vec!["main".into()],
        })
        .await
        .unwrap();

    let seen_patch = Arc::new(Mutex::new(serde_json::Value::Null));
    let seen_clone = seen_patch.clone();
    let gate_mock = Router::new()
        .route(
            "/v1/person/alice",
            patch(move |Json(body): Json<serde_json::Value>| {
                let target = seen_clone.clone();
                async move {
                    *target.lock().unwrap() = body;
                    StatusCode::OK
                }
            }),
        )
        .route(
            "/readyz",
            get(|| async {
                Json(json!({"status":"ready","service":"gate","version":"0.3.2","checks":{}}))
            }),
        )
        .route(
            "/.well-known/servworks-pq-jwks.json",
            get(|| async { Json(json!({"keys":[{"kid":"k1","alg":"ML-DSA-65","kty":"AKP"}]})) }),
        );
    let gate_url = spawn_mock_http(gate_mock).await;
    let gate_plugin = GatePlugin::new(GatePluginConfig {
        gate_url,
        ..Default::default()
    });
    gate_plugin
        .backend()
        .update_person(
            "alice",
            &UpdatePersonReq {
                display_name: Some("Alice".into()),
                legal_name: Some("   ".into()),
                mail: vec![],
            },
        )
        .await
        .unwrap();
    let patch_body = seen_patch.lock().unwrap().clone();
    assert!(patch_body["attrs"].get("legalname").is_none());
    assert_eq!(patch_body["attrs"]["displayname"][0], "Alice");

    let md_html = render_markdown_safe("# Hello\n\n<script>alert(1)</script>\n\nSafe **text**");
    assert!(md_html.contains("<h1 id=\"hello\">Hello"));
    assert!(md_html.contains("<strong>text</strong>"));
    assert!(!md_html.contains("<script>"));
    let code_html = highlight_code_html("main.rs", "fn main() { println!(\"hi\"); }\n");
    assert!(code_html.contains("<pre"));

    let tmp = TempDir::new().unwrap();
    let sock_path = tmp.path().join("veco.sock");
    let uds_listener = UnixListener::bind(&sock_path).unwrap();
    let seen_groups = Arc::new(Mutex::new(String::new()));
    let sg_clone = seen_groups.clone();
    let veco_mock = Router::new().route(
        "/api/v1/veco/health",
        get(move |headers: HeaderMap| {
            let sg = sg_clone.clone();
            async move {
                *sg.lock().unwrap() = headers
                    .get("x-forwarded-groups")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_owned();
                Json(json!({"ok": true, "radicle_online": true}))
            }
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(uds_listener, veco_mock).await;
    });

    let veco_plugin = VecoPlugin::new(VecoPluginConfig {
        socket_path: Some(sock_path),
        http_url: None,
        ..Default::default()
    });
    let non_admin = halo_protocol::Identity {
        user: Some("bob".into()),
        roles: ["veco_user".to_owned()].into_iter().collect(),
    };
    let vov = veco_plugin.backend().overview(&non_admin).await.unwrap();
    assert!(vov.radicle_online);
    assert_eq!(seen_groups.lock().unwrap().as_str(), "veco_user");

    let dist = tmp.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(
        dist.join("halo-web.js"),
        b"export default function init(){}",
    )
    .unwrap();
    std::fs::write(dist.join("halo-web.js.br"), b"compressed-br-bytes").unwrap();
    let mut acfg = HaloConfig::default_for("silo", "127.0.0.1:0".parse().unwrap());
    acfg.assets_dir = Some(dist);
    let astate = AppState::build(acfg).unwrap();
    let arouter = build_router(astate).unwrap();

    let shell = arouter
        .clone()
        .oneshot(Request::get("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(shell.status(), StatusCode::OK);
    assert!(
        shell
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("wasm-unsafe-eval")
    );
    let html = String::from_utf8(
        shell
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains(r#"<meta name="halo-app" content="silo">"#));
    assert!(html.contains(r#"src="/assets/boot.js?v="#));

    let br = arouter
        .oneshot(
            Request::get("/assets/halo-web.js")
                .header(header::ACCEPT_ENCODING, "br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(br.status(), StatusCode::OK);
    assert_eq!(br.headers().get(header::CONTENT_ENCODING).unwrap(), "br");
}

#[tokio::test]
async fn theme_bundles_share_local_fonts_and_load_presets_last() {
    let adaptive = include_str!("../../halo-protocol/styles/adaptive.css");
    let themes = include_str!("../../halo-protocol/styles/themes.css");
    for token in [
        "space",
        "font-size",
        "font-small",
        "font-tiny",
        "line-height",
        "header-border",
        "brand-gap",
        "logo-size",
        "sidebar-item-height",
        "page-width",
        "header-height",
        "context-height",
        "tab-height",
        "header-gap",
        "header-padding",
        "nav-height",
        "nav-pad",
        "account-gap",
    ] {
        let declaration = format!("--site-{token}:");
        assert!(!themes.contains(&declaration), "preset overrides {token}");
    }
    for property in ["padding", "margin", "gap", "border-width", "border"] {
        assert!(
            !themes.contains(&format!("{property}:")),
            "move {property} to the shared layout"
        );
    }
    let (other, material) = themes
        .split_once(":root[data-style=\"material\"] {")
        .unwrap();
    let (shared, tsugumori) = other
        .split_once(":root[data-style=\"tsugumori\"] {")
        .unwrap();
    assert!(shared.contains("font-family: \"Goku\""));
    assert!(!shared.contains("--site-ui-font:"));
    assert!(tsugumori.contains("--site-code-font: \"Victor Mono\""));
    assert!(tsugumori.contains("--site-font: var(--site-code-font)"));
    assert!(tsugumori.contains("--site-ui-font: var(--site-font)"));
    assert!(material.contains("--site-font: \"Halo Roboto\""));
    assert!(material.contains("--site-ui-font: var(--site-font)"));
    assert_eq!(themes.matches("--site-ui-font:").count(), 2);
    for service in halo_protocol::tokens::SERVICES {
        let assets = halo_bff::static_assets::StaticAssets::load(None, service.id);
        assert!(assets.css_body.contains(".record-table"));
        assert!(assets.css_body.contains(".filter-field"));
        assert!(assets.css_body.contains(adaptive), "{}", service.id);
        assert!(assets.css_body.ends_with(themes), "{}", service.id);
        let shell = assets.spa_shell(service.id, service.name);
        assert!(
            shell.contains("width=device-width,initial-scale=1,interactive-widget=resizes-content")
        );
        assert!(!shell.contains("user-scalable=no"));
        let init = shell.find(r#"src="/assets/init.js?"#).unwrap();
        let css = shell.find(r#"href="/assets/halo.css?"#).unwrap();
        assert!(init < css);
    }

    let config = HaloConfig::default_for("info", "127.0.0.1:0".parse().unwrap());
    let router = build_router(AppState::build(config).unwrap()).unwrap();
    let mut fonts = Vec::new();
    for url in themes.split("url(\"").skip(1) {
        let path = url.split_once('"').unwrap().0;
        if !path.ends_with(".woff2") {
            continue;
        }
        assert!(path.starts_with("/assets/"));
        let resp = router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_eq!(resp.headers()[header::CONTENT_TYPE], "font/woff2");
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        assert!(body.starts_with(b"wOF2"), "{path}");
        fonts.push(path);
    }
    for font in [
        "Goku-400",
        "Goku-500",
        "Goku-600",
        "Goku-700",
        "VictorMono-Latin",
        "VictorMono-LatinExt",
        "Roboto-Latin",
        "HaloRegisterJP",
    ] {
        let path = format!("/assets/{font}.woff2");
        assert!(fonts.contains(&path.as_str()), "{path}");
    }
}

#[test]
fn gate_switcher_targets_the_halo_dashboard() {
    let gate = halo_protocol::tokens::SERVICES
        .iter()
        .find(|site| site.id == "gate")
        .unwrap();
    assert_eq!(gate.url, "https://gate.bresilla.com/");
    assert_eq!(halo_plugin_gate::manifest().url.as_deref(), Some(gate.url));
}

#[tokio::test]
async fn silo_token_file_reloads_on_401_and_plugin_stores_work() {
    let tmp = TempDir::new().unwrap();
    let tok_path = tmp.path().join("silo.token");
    std::fs::write(&tok_path, "stale-token").unwrap();
    let tok_path_mock = tok_path.clone();

    let mock_silo = Router::new()
        .route(
            "/api/v1/buckets",
            get(move |headers: HeaderMap| {
                let p = tok_path_mock.clone();
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth == "Bearer fresh-token" {
                        (
                            StatusCode::OK,
                            Json(json!({"buckets":[{"name":"bucket1","public_read":false}]})),
                        )
                    } else {
                        std::fs::write(&p, "fresh-token").unwrap();
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"error":{"code":"unauthorized","message":"expired"}})),
                        )
                    }
                }
            }),
        )
        .route(
            "/readyz",
            get(|| async {
                Json(json!({"status":"ready","service":"silo","version":"0.1.4","checks":{}}))
            }),
        )
        .route(
            "/api/v1/keys",
            get(|| async {
                Json(json!({"keys":[{"access_key_id":"K1","revoked":true,"name":"old"}]}))
            }),
        )
        .route(
            "/api/v1/auth/s3-credentials",
            put(|| async { StatusCode::OK }).post(|| async {
                let exp = halo_bff::auth::unix_now() + 120;
                Json(json!({
                    "access_key_id": "SILO_EPHEMERAL",
                    "secret_access_key": "secret-ephemeral",
                    "session_token": "sts-tok",
                    "expires_at": exp,
                }))
            }),
        );

    let url = spawn_mock_http(mock_silo).await;
    let silo_plugin = SiloPlugin::new(SiloPluginConfig {
        control_url: url.clone(),
        s3_url: url,
        public_s3_url: None,
        region: "us-east-1".into(),
        token_file: Some(tok_path),
    });

    let silo_backend = silo_plugin.backend(
        reqwest::Client::new(),
        halo_plugin::bff::BffCache::new(std::time::Duration::from_secs(3), 64),
    );

    let ov = silo_backend.overview().await.unwrap();
    assert_eq!(ov.buckets.len(), 1);
    assert_eq!(ov.buckets[0].name, "bucket1");

    let keys = silo_backend.list_keys().await.unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].revoked);

    let link = silo_backend
        .presign(&PresignReq {
            bucket: "bucket1".into(),
            key: "hello.txt".into(),
            method: "GET".into(),
            ttl_seconds: 86_400,
        })
        .await
        .unwrap();
    assert!(link.ttl_seconds <= 120);
    assert!(link.url.contains("X-Amz-Security-Token=sts-tok"));

    // Verify plugin stores work purely over MockHaloTransport
    let mock = MockHaloTransport::new();
    assert!(
        InfoStore::validate_dump_request(
            &DumpAction::Add,
            &DumpChangeRequest {
                name: "BadName".into(),
                ..Default::default()
            }
        )
        .is_err()
    );
    let mut silo_store = SiloStore::default();
    assert!(
        silo_store
            .presign(
                &mock,
                PresignReq {
                    bucket: "bad..bkt".into(),
                    key: "x".into(),
                    method: "GET".into(),
                    ttl_seconds: 60,
                }
            )
            .await
            .is_err()
    );
    let mut veco_store = VecoStore::default();
    veco_store
        .open_repo(&mock, "servworks/halo".into(), RepoTab::Code)
        .await;
    assert_eq!(veco_store.active_tab, RepoTab::Code);
    assert!(veco_store.issues.data().is_none());
}

#[tokio::test]
async fn external_http_and_uds_plugins_discover_proxy_and_report_readiness() {
    let tmp = TempDir::new().unwrap();
    let ext_token_path = tmp.path().join("mytool.token");
    std::fs::write(&ext_token_path, "ext-secret-token").unwrap();

    // 1. Mock external HTTP binary serving /.well-known/halo-plugin.json + /api/v1/*
    let seen_user = Arc::new(Mutex::new(String::new()));
    let su = seen_user.clone();
    let mock_http_plugin = Router::new()
        .route(
            "/.well-known/halo-plugin.json",
            get(|| async {
                Json(json!({
                    "id": "mytool",
                    "title": "MyTool",
                    "description": "External binary plugin",
                    "icon": "box",
                    "version": "0.9.0",
                    "health_path": "/readyz",
                    "api_prefix": "/api/v1",
                    "nav": [
                        { "id": "overview", "label": "Overview", "path": "/", "endpoint": "/status", "view": "dashboard" }
                    ],
                    "actions": [
                        { "id": "sync", "label": "Sync", "method": "POST", "endpoint": "/sync", "confirm": true }
                    ]
                }))
            }),
        )
        .route("/readyz", get(|| async { Json(json!({"status": "ok"})) }))
        .route(
            "/api/v1/status",
            get(move |headers: HeaderMap| {
                let su = su.clone();
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    assert_eq!(auth, "Bearer ext-secret-token");
                    assert_eq!(headers.get("x-halo-plugin-id").unwrap(), "mytool");
                    *su.lock().unwrap() = headers
                        .get("x-forwarded-user")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_owned();
                    Json(json!({"state": "healthy", "jobs": 4}))
                }
            }),
        )
        .route(
            "/api/v1/sync",
            post(|| async { Json(json!({"ok": true, "message": "synced"})) }),
        );
    let http_url = spawn_mock_http(mock_http_plugin).await;

    // 2. Mock external Unix-domain socket binary
    let uds_path = tmp.path().join("socktool.sock");
    let uds_listener = UnixListener::bind(&uds_path).unwrap();
    let mock_uds_plugin = Router::new()
        .route(
            "/.well-known/halo-plugin.json",
            get(|| async {
                Json(json!({
                    "id": "socktool",
                    "title": "SockTool",
                    "description": "UDS external plugin",
                    "health_path": "/readyz"
                }))
            }),
        )
        .route("/readyz", get(|| async { Json(json!({"status": "ok"})) }))
        .route("/ping", get(|| async { Json(json!({"pong": true})) }));
    tokio::spawn(async move {
        let _ = axum::serve(uds_listener, mock_uds_plugin).await;
    });

    let dist = tmp.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();

    let mut cfg = HaloConfig::default_for("mytool", "127.0.0.1:0".parse().unwrap());
    cfg.mode = RunMode::Fixture;
    cfg.dev_user = Some("alice".into());
    cfg.dev_roles = vec!["admin".into()];
    cfg.public_origin = "https://mytool.bresilla.com".into();
    cfg.assets_dir = Some(dist);
    cfg.external_plugins = vec![
        ExternalPluginSpec {
            id: Some("mytool".into()),
            endpoint: http_url,
            token_file: Some(ext_token_path),
            admin_only: false,
            manifest: None,
        },
        ExternalPluginSpec::parse_spec(&format!("socktool=unix://{}", uds_path.display())).unwrap(),
    ];

    let state = AppState::build(cfg).unwrap();
    state.external.refresh_discovery().await;
    let app = build_router(state).unwrap();

    // 1. /bff/v1/plugins lists compiled + discovered external plugins
    let plist = app
        .clone()
        .oneshot(Request::get("/bff/v1/plugins").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(plist.status(), StatusCode::OK);
    let plist_body: serde_json::Value =
        serde_json::from_slice(&plist.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(plist_body["active"], "mytool");
    let plugins_arr = plist_body["plugins"].as_array().unwrap();
    assert!(
        plugins_arr
            .iter()
            .any(|p| p["id"] == "mytool" && p["title"] == "MyTool" && p["kind"] == "external")
    );
    assert!(
        plugins_arr
            .iter()
            .any(|p| p["id"] == "socktool" && p["kind"] == "external")
    );

    // 2. GET /bff/v1/ext/mytool/status proxies with token + X-Forwarded-User
    let status_resp = app
        .clone()
        .oneshot(
            Request::get("/bff/v1/ext/mytool/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_resp.status(), StatusCode::OK);
    let st_json: serde_json::Value =
        serde_json::from_slice(&status_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(st_json["state"], "healthy");
    assert_eq!(seen_user.lock().unwrap().as_str(), "alice");

    // 3. POST /bff/v1/ext/mytool/sync enforces CSRF & same-origin
    let sess = app
        .clone()
        .oneshot(Request::get("/bff/v1/session").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let csrf_cookie = sess
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let sess_json: serde_json::Value =
        serde_json::from_slice(&sess.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let csrf_token = sess_json["csrf_token"].as_str().unwrap().to_owned();

    let blocked = app
        .clone()
        .oneshot(
            Request::post("/bff/v1/ext/mytool/sync")
                .header(header::ORIGIN, "https://mytool.bresilla.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::FORBIDDEN);

    let synced = app
        .clone()
        .oneshot(
            Request::post("/bff/v1/ext/mytool/sync")
                .header(header::ORIGIN, "https://mytool.bresilla.com")
                .header(header::COOKIE, &csrf_cookie)
                .header("x-halo-csrf", &csrf_token)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(synced.status(), StatusCode::OK);

    // 4. Unix-domain socket external plugin proxy works
    let uds_resp = app
        .clone()
        .oneshot(
            Request::get("/bff/v1/ext/socktool/ping")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(uds_resp.status(), StatusCode::OK);
    let uds_json: serde_json::Value =
        serde_json::from_slice(&uds_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(uds_json["pong"], true);

    // 5. /readyz reports readiness of both external plugins
    let readyz = app
        .oneshot(Request::get("/readyz").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(readyz.status(), StatusCode::OK);
    let rz: serde_json::Value =
        serde_json::from_slice(&readyz.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(rz["checks"]["plugin:mytool"], "ok");
    assert_eq!(rz["checks"]["plugin:socktool"], "ok");
}
