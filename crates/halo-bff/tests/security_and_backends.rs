//! Integration & security tests for `halo-bff` (OIDC+PKCE+nonce, CSRF, alias same-origin, all 7 backends).

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Request, StatusCode, header},
    response::sse::{Event as SseEvent, Sse},
    routing::{get, patch, post, put},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use halo_bff::{
    AppState, build_router,
    clients::{
        bank::init_pins_db,
        cast::decode_cast_sse_frame,
        info::{load_snapshot_from_dirs, mutate_dump_targets},
        silo::{parse_lifecycle_xml, serialize_lifecycle_xml},
        veco::{highlight_code_html, render_markdown_safe},
        warp::{read_warp_sqlite_snapshot, sign_warp_internal_request},
    },
    config::{HaloConfig, OidcConfig, RunMode},
};
use halo_protocol::{
    AppKind,
    cast::LogStreamEvent,
    info::{DumpAction, DumpChangeRequest},
    silo::LifecycleRule,
};
use hmac::{Hmac, KeyInit, Mac};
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

    let mut cfg = HaloConfig::default_for(AppKind::Silo, "127.0.0.1:0".parse().unwrap());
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
        sign_out_url: "https://gate.bresilla.com/ui/logout".into(),
        allowed_logout_hosts: vec!["gate.bresilla.com".into()],
    });
    let state = AppState::build(cfg).unwrap();
    let app = build_router(state);

    // 1. Start OIDC flow -> verifies state, PKCE S256 challenge, and nonce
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

    // 2. Fail-closed on nonce mismatch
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

    // 3. Fail-closed on userinfo.sub != id_token.sub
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

    // 4. Valid callback establishes session cookie and `/oauth2/auth` returns 202
    let ok_cb = app
        .clone()
        .oneshot(
            Request::get(format!("/oauth2/callback?code=abc&state={state_param}"))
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

    // 5. Global sign-out redirects to allowlisted gate logout and blocks open redirects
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
        "https://gate.bresilla.com/ui/logout"
    );
}

#[tokio::test]
async fn csrf_alias_same_origin_and_metrics_loopback_guard_work() {
    let tmp = TempDir::new().unwrap();
    let mut cfg = HaloConfig::default_for(AppKind::Info, "127.0.0.1:0".parse().unwrap());
    cfg.mode = RunMode::Fixture;
    cfg.dev_user = Some("alice".into());
    cfg.dev_roles = vec!["admin".into()];
    cfg.public_origin = "https://info.bresilla.com".into();
    cfg.alias_origins = vec!["https://status.bresilla.com".into()];
    cfg.status_data_dir = tmp.path().join("status");
    cfg.dump_dir = tmp.path().join("dump");

    let state = AppState::build(cfg).unwrap();
    let app = build_router(state);

    // Acquire session + CSRF cookie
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

    // Reject foreign origin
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

    // Reject missing CSRF even on allowed alias origin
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

    // Accept valid alias origin + CSRF token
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

    // Direct loopback metrics allowed, proxied X-Forwarded-For forbidden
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

    // Warp HMAC signature verification matches `warp/src/server/control/service_auth.rs`
    let secret = "0123456789abcdef0123456789abcdef";
    let body = br#"{"session_id":"s1"}"#;
    let (ts, nonce, sig) =
        sign_warp_internal_request(secret, "POST", "/internal/v1/ssh/kill-session", body).unwrap();
    let body_hash = hex::encode(Sha256::digest(body));
    let canonical = format!("POST\n/internal/v1/ssh/kill-session\n{ts}\n{nonce}\n{body_hash}");
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(canonical.as_bytes());
    assert_eq!(sig, hex::encode(mac.finalize().into_bytes()));

    // Warp read-only SQLite snapshot reader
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
    // 1. Cast base64 SSE frame decoder + live stream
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
            get(|| async {
                Json(json!([{"id":"r1","repo":"org/team/app","branch":"main","status":"running"}]))
            }),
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
    let mut cfg = HaloConfig::default_for(AppKind::Cast, "127.0.0.1:0".parse().unwrap());
    cfg.mode = RunMode::Fixture;
    cfg.dev_user = Some("alice".into());
    cfg.cast_url = cast_url;
    let st = AppState::build(cfg).unwrap();
    let ov = st.cast.overview().await.unwrap();
    assert_eq!(ov.runs.len(), 1);
    assert_eq!(ov.runs[0].repo, "org/team/app");

    // 2. Gate update_person omits blank legal_name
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
    let mut gcfg = HaloConfig::default_for(AppKind::Gate, "127.0.0.1:0".parse().unwrap());
    gcfg.gate_url = gate_url.clone();
    gcfg.kanidm_url = gate_url;
    let gst = AppState::build(gcfg).unwrap();
    gst.gate
        .update_person(
            "alice",
            &halo_protocol::gate::UpdatePersonReq {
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

    // 3. Veco Unix-domain socket forwarding actual caller identity (NO forceAdmin) + Markdown XSS sanitization + syntect
    let md_html = render_markdown_safe("# Hello\n\n<script>alert(1)</script>\n\nSafe **text**");
    assert!(md_html.contains("<h1>Hello</h1>"));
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

    let mut vcfg = HaloConfig::default_for(AppKind::Veco, "127.0.0.1:0".parse().unwrap());
    vcfg.veco_socket = Some(sock_path);
    let vst = AppState::build(vcfg).unwrap();
    let non_admin = halo_protocol::Identity {
        user: Some("bob".into()),
        roles: ["veco_user".to_owned()].into_iter().collect(),
    };
    let vov = vst.veco.overview(&non_admin).await.unwrap();
    assert!(vov.radicle_online);
    assert_eq!(seen_groups.lock().unwrap().as_str(), "veco_user");

    // 4. Static assets, brotli serving, CSS ETag, and strict CSP SPA shell
    let dist = tmp.path().join("dist");
    std::fs::create_dir_all(&dist).unwrap();
    std::fs::write(
        dist.join("halo-web.js"),
        b"export default function init(){}",
    )
    .unwrap();
    std::fs::write(dist.join("halo-web.js.br"), b"compressed-br-bytes").unwrap();
    let mut acfg = HaloConfig::default_for(AppKind::Silo, "127.0.0.1:0".parse().unwrap());
    acfg.assets_dir = Some(dist);
    let astate = AppState::build(acfg).unwrap();
    let arouter = build_router(astate);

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
async fn silo_token_file_reloads_on_401() {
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
    let mut cfg = HaloConfig::default_for(AppKind::Silo, "127.0.0.1:0".parse().unwrap());
    cfg.silo_control_url = url.clone();
    cfg.silo_s3_url = url;
    cfg.silo_token_file = Some(tok_path);
    let st = AppState::build(cfg).unwrap();

    // Auto-reloads token file on 401 and succeeds on retry
    let ov = st.silo.overview().await.unwrap();
    assert_eq!(ov.buckets.len(), 1);
    assert_eq!(ov.buckets[0].name, "bucket1");

    // Parses S3KeySummary.revoked accurately
    let keys = st.silo.list_keys().await.unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].revoked);

    // Presigned share URL TTL is clamped strictly to ephemeral STS credential expiry (<= 120s)
    let link = st
        .silo
        .presign(&halo_protocol::silo::PresignReq {
            bucket: "bucket1".into(),
            key: "hello.txt".into(),
            method: "GET".into(),
            ttl_seconds: 86_400,
        })
        .await
        .unwrap();
    assert!(link.ttl_seconds <= 120);
    assert!(link.url.contains("X-Amz-Security-Token=sts-tok"));
}
