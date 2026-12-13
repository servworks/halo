//! Static WASM/JS/CSS asset server with pre-compressed brotli support and strict CSP SPA shell.

use crate::AppState;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use halo_protocol::tokens;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;

pub const STRICT_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

pub struct StaticAssets {
    pub dist_dir: Option<PathBuf>,
    pub css_body: String,
    pub css_etag: String,
    pub js_entry: Option<String>,
}

impl StaticAssets {
    pub fn load(dist_dir: Option<PathBuf>, app_id: &str) -> Self {
        let css_body = tokens::generate_css_for_app(app_id);
        let css_etag = format!(
            "\"{}\"",
            &hex::encode(Sha256::digest(css_body.as_bytes()))[..16]
        );
        let js_entry = dist_dir.as_deref().and_then(discover_js_entry);
        Self {
            dist_dir,
            css_body,
            css_etag,
            js_entry,
        }
    }

    /// Minimal SPA bootstrap shell mounting `halo-web` with pre-paint accent/theme initialization.
    pub fn spa_shell(&self, app_id: &str, title: &str) -> String {
        let script_tag = if self.js_entry.is_some() {
            r#"<script type="module" src="/assets/boot.js"></script>"#
        } else {
            ""
        };
        format!(
            r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="halo-app" content="{app}">
<title>{title}</title>
<link rel="icon" type="image/svg+xml" href="/assets/logo.svg">
<script src="/assets/init.js"></script>
<link rel="stylesheet" href="/assets/halo.css">
</head>
<body>
<div id="main"></div>
{script_tag}
</body>
</html>"#,
            app = app_id,
            title = title,
        )
    }
}

fn discover_js_entry(dir: &std::path::Path) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut candidates: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".js") && !n.ends_with(".br"))
        .collect();
    candidates.sort();
    candidates
        .iter()
        .find(|n| n.starts_with("halo-web") || n.starts_with("halo_web"))
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

pub fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(STRICT_CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
}

pub async fn serve_css(State(state): State<Arc<AppState>>, req_headers: HeaderMap) -> Response {
    if req_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|etag| etag == state.assets.css_etag)
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/css; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    if let Ok(v) = HeaderValue::from_str(&state.assets.css_etag) {
        headers.insert(header::ETAG, v);
    }
    apply_security_headers(&mut headers);
    (StatusCode::OK, headers, state.assets.css_body.clone()).into_response()
}

const INIT_JS: &str = r#"(function(){
  var COOKIE="bresilla_hue", KEY="accent-hue";
  var host=location.hostname||"";
  var shared=host==="bresilla.com"||host.endsWith(".bresilla.com");
  function valid(v){if(!v)return null;var n=Number(v);return Number.isInteger(n)&&n>=0&&n<360?String(n):null;}
  function readCookie(){try{var p=document.cookie?document.cookie.split("; "):[];for(var i=0;i<p.length;i++){var idx=p[i].indexOf("=");if(idx!==-1&&p[i].slice(0,idx)===COOKIE)return valid(decodeURIComponent(p[i].slice(idx+1)));}}catch(_){}return null;}
  function readStorage(){try{return valid(localStorage.getItem(KEY));}catch(_){return null;}}
  function save(h){try{localStorage.setItem(KEY,h);}catch(_){}try{var a=COOKIE+"="+encodeURIComponent(h)+"; Path=/; SameSite=Lax";if(shared)a+="; Domain=.bresilla.com";if(location.protocol==="https:")a+="; Secure";document.cookie=a;}catch(_){}}
  var nav=performance.getEntriesByType&&performance.getEntriesByType("navigation")[0];
  var reload=nav&&nav.type==="reload";
  var hue=reload?null:(shared?(readCookie()||readStorage()):(readStorage()||readCookie()));
  if(hue===null)hue=String(Math.floor(Math.random()*360));
  document.documentElement.style.setProperty("--accent","hsl("+hue+" 65% 50%)");
  save(hue);
})();
"#;

pub async fn serve_asset(
    State(state): State<Arc<AppState>>,
    req_headers: HeaderMap,
    Path(rel): Path<String>,
) -> Response {
    if rel == "halo.css" {
        return serve_css(State(state), req_headers).await;
    }
    if rel == "init.js" {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/javascript; charset=utf-8"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=3600"),
        );
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, INIT_JS).into_response();
    }
    if rel == "logo.svg" {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("image/svg+xml; charset=utf-8"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=86400"),
        );
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, tokens::BRESILLA_LOGO_SVG).into_response();
    }
    if rel == "boot.js" {
        let Some(js) = &state.assets.js_entry else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let body = format!("import init from \"/assets/{js}\";\ninit();\n");
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/javascript; charset=utf-8"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, body).into_response();
    }
    let Some(dist) = &state.assets.dist_dir else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.contains('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let raw_path = dist.join(&rel);
    let accepts_br = req_headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ae| ae.contains("br"));
    let br_path = PathBuf::from(format!("{}.br", raw_path.display()));
    let (file_path, is_br) = if accepts_br && br_path.is_file() {
        (br_path, true)
    } else if raw_path.is_file() {
        (raw_path, false)
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let Ok(bytes) = tokio::fs::read(&file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = content_type_for(&rel);
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if is_br {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
    }
    apply_security_headers(&mut headers);
    (StatusCode::OK, headers, bytes).into_response()
}

pub async fn serve_spa_shell(State(state): State<Arc<AppState>>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    apply_security_headers(&mut headers);
    let title = state
        .active_manifest()
        .map(|m| m.title)
        .unwrap_or_else(|| state.config.app.clone());
    (
        StatusCode::OK,
        headers,
        Html(state.assets.spa_shell(&state.config.app, &title)),
    )
        .into_response()
}

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".wasm") {
        "application/wasm"
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".json") {
        "application/json"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else {
        "application/octet-stream"
    }
}
