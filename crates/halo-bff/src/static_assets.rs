//! Static WASM/JS/CSS asset server with pre-compressed brotli support and strict CSP SPA shell.

use crate::AppState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use bytes::Bytes;
use halo_protocol::tokens;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const STRICT_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; media-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

#[derive(Deserialize, Default)]
pub struct AssetQuery {
    #[serde(default)]
    pub v: Option<String>,
}

struct PreloadedAsset {
    raw: Option<Bytes>,
    br: Option<Bytes>,
    etag: String,
    content_type: &'static str,
}

pub struct StaticAssets {
    pub dist_dir: Option<PathBuf>,
    pub css_body: String,
    pub css_etag: String,
    pub asset_ver: String,
    pub js_entry: Option<String>,
    pub wasm_entry: Option<String>,
    preloaded: HashMap<String, PreloadedAsset>,
}

impl StaticAssets {
    pub fn load(dist_dir: Option<PathBuf>, app_id: &str) -> Self {
        let css_body = tokens::generate_css_for_app(app_id);
        let (js_entry, wasm_entry) = dist_dir
            .as_deref()
            .map(|d| discover_app_bundle(d, app_id))
            .unwrap_or((None, None));
        let mut preloaded = dist_dir
            .as_deref()
            .map(preload_dist_assets)
            .unwrap_or_default();

        let mut hasher = Sha256::new();
        const FONTS: &[(&str, &[u8])] = &[
            (
                "IBMPlexMono-Regular.woff2",
                include_bytes!("../fonts/IBMPlexMono-Regular.woff2"),
            ),
            (
                "IBMPlexMono-SemiBold.woff2",
                include_bytes!("../fonts/IBMPlexMono-SemiBold.woff2"),
            ),
            (
                "IBMPlexSans-Regular.woff2",
                include_bytes!("../fonts/IBMPlexSans-Regular.woff2"),
            ),
            (
                "IBMPlexSans-Medium.woff2",
                include_bytes!("../fonts/IBMPlexSans-Medium.woff2"),
            ),
            (
                "IBMPlexSans-SemiBold.woff2",
                include_bytes!("../fonts/IBMPlexSans-SemiBold.woff2"),
            ),
            (
                "HaloRegisterJP.woff2",
                include_bytes!("../fonts/HaloRegisterJP.woff2"),
            ),
            (
                "Roboto-Latin.woff2",
                include_bytes!("../fonts/Roboto-Latin.woff2"),
            ),
            ("Goku-400.woff2", include_bytes!("../fonts/Goku-400.woff2")),
            ("Goku-500.woff2", include_bytes!("../fonts/Goku-500.woff2")),
            ("Goku-600.woff2", include_bytes!("../fonts/Goku-600.woff2")),
            ("Goku-700.woff2", include_bytes!("../fonts/Goku-700.woff2")),
            (
                "VictorMono-Latin.woff2",
                include_bytes!("../fonts/VictorMono-Latin.woff2"),
            ),
            (
                "VictorMono-LatinExt.woff2",
                include_bytes!("../fonts/VictorMono-LatinExt.woff2"),
            ),
            (
                "Goku-NOTICES.txt",
                include_bytes!("../fonts/Goku-NOTICES.txt"),
            ),
            ("OFL.txt", include_bytes!("../fonts/OFL.txt")),
        ];
        for &(name, data) in FONTS {
            let digest = hex::encode(Sha256::digest(data));
            hasher.update(digest.as_bytes());
            preloaded.insert(
                name.to_owned(),
                PreloadedAsset {
                    raw: Some(Bytes::from_static(data)),
                    br: None,
                    etag: format!("\"{}\"", &digest[..16]),
                    content_type: content_type_for(name),
                },
            );
        }
        hasher.update(css_body.as_bytes());
        hasher.update(INIT_JS.as_bytes());
        if let Some(js) = &js_entry {
            hasher.update(js.as_bytes());
            if let Some(asset) = preloaded.get(js) {
                hasher.update(asset.etag.as_bytes());
            }
        }
        if let Some(wasm) = &wasm_entry {
            hasher.update(wasm.as_bytes());
            if let Some(asset) = preloaded.get(wasm) {
                hasher.update(asset.etag.as_bytes());
            }
        }
        let digest = hex::encode(hasher.finalize());
        let asset_ver = digest[..12].to_owned();
        let css_etag = format!("\"{}\"", &digest[..16]);
        Self {
            dist_dir,
            css_body,
            css_etag,
            asset_ver,
            js_entry,
            wasm_entry,
            preloaded,
        }
    }

    /// Minimal SPA bootstrap shell mounting `halo-web` with pre-paint accent/theme initialization.
    pub fn spa_shell(&self, app_id: &str, title: &str) -> String {
        let ver = &self.asset_ver;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut preload_tags = String::new();
        if let Some(js) = &self.js_entry {
            preload_tags.push_str(&format!(
                r#"<link rel="modulepreload" href="/assets/boot.js?v={ver}">"#
            ));
            preload_tags.push('\n');
            preload_tags.push_str(&format!(
                r#"<link rel="modulepreload" href="/assets/{js}?v={ver}">"#
            ));
            preload_tags.push('\n');
        }
        if let Some(wasm) = &self.wasm_entry {
            preload_tags.push_str(&format!(
                r#"<link rel="preload" href="/assets/{wasm}?v={ver}" as="fetch" type="application/wasm" crossorigin>"#
            ));
            preload_tags.push('\n');
        }
        let script_tag = if self.js_entry.is_some() {
            format!(r#"<script type="module" src="/assets/boot.js?v={ver}"></script>"#)
        } else {
            String::new()
        };
        format!(
            r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="halo-app" content="{app}">
<meta name="halo-now" content="{now}">
<title>{title}</title>
<link rel="icon" type="image/svg+xml" href="/assets/logo.svg?v={ver}">
<script src="/assets/init.js?v={ver}"></script>
<link rel="stylesheet" href="/assets/halo.css?v={ver}">
{preload_tags}</head>
<body>
<div id="main"></div>
{script_tag}
</body>
</html>"#,
            app = app_id,
            now = now,
            title = title,
            ver = ver,
            preload_tags = preload_tags,
            script_tag = script_tag,
        )
    }
}

fn discover_app_bundle(dir: &std::path::Path, app_id: &str) -> (Option<String>, Option<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (None, None);
    };
    let mut files: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.ends_with(".br"))
        .collect();
    files.sort();

    let app_js = format!("halo-web-{app_id}.js");
    let app_wasm = format!("halo-web-{app_id}_bg.wasm");
    if files.iter().any(|f| f == &app_js) {
        let wasm = files.iter().find(|f| *f == &app_wasm).cloned().or_else(|| {
            let prefix = format!("halo-web-{app_id}");
            files
                .iter()
                .find(|f| f.starts_with(&prefix) && f.ends_with(".wasm"))
                .cloned()
        });
        return (Some(app_js), wasm);
    }

    let js = files
        .iter()
        .find(|n| *n == "halo-web.js" || *n == "halo_web.js")
        .or_else(|| {
            files.iter().find(|n| {
                (n.starts_with("halo-web") || n.starts_with("halo_web")) && n.ends_with(".js")
            })
        })
        .or_else(|| files.iter().find(|n| n.ends_with(".js")))
        .cloned();
    let wasm = files
        .iter()
        .find(|n| *n == "halo-web_bg.wasm" || *n == "halo_web_bg.wasm")
        .or_else(|| files.iter().find(|n| n.ends_with(".wasm")))
        .cloned();
    (js, wasm)
}

fn preload_dist_assets(dir: &std::path::Path) -> HashMap<String, PreloadedAsset> {
    let mut map: HashMap<String, PreloadedAsset> = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return map;
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();

    let mut base_names: Vec<String> = Vec::new();
    for name in &names {
        let base = name.strip_suffix(".br").unwrap_or(name).to_owned();
        if !base_names.contains(&base) {
            base_names.push(base);
        }
    }

    for base in base_names {
        let raw_path = dir.join(&base);
        let br_path = dir.join(format!("{base}.br"));
        let raw = std::fs::read(&raw_path).ok().map(Bytes::from);
        let br = std::fs::read(&br_path).ok().map(Bytes::from);
        if raw.is_none() && br.is_none() {
            continue;
        }
        let mut h = Sha256::new();
        if let Some(b) = raw.as_ref().or(br.as_ref()) {
            h.update(b);
        }
        let digest = hex::encode(h.finalize());
        let etag = format!("\"{}\"", &digest[..16]);
        map.insert(
            base.clone(),
            PreloadedAsset {
                raw,
                br,
                etag,
                content_type: content_type_for(&base),
            },
        );
    }
    map
}

fn cache_control_for(query_v: Option<&str>, asset_ver: &str) -> &'static str {
    if query_v == Some(asset_ver) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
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

pub async fn serve_css(
    State(state): State<Arc<AppState>>,
    req_headers: HeaderMap,
    Query(q): Query<AssetQuery>,
) -> Response {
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
        HeaderValue::from_static(cache_control_for(q.v.as_deref(), &state.assets.asset_ver)),
    );
    if let Ok(v) = HeaderValue::from_str(&state.assets.css_etag) {
        headers.insert(header::ETAG, v);
    }
    apply_security_headers(&mut headers);
    (StatusCode::OK, headers, state.assets.css_body.clone()).into_response()
}

const INIT_JS: &str = concat!(
    r#"(function(){
  var COOKIE="bresilla_hue", KEY="accent-hue", ZCOOKIE="bresilla_zoom", ZKEY="site-zoom", TCOOKIE="bresilla_theme", TKEY="site-theme", SCOOKIE="bresilla_style", SKEY="site-style";
  var host=location.hostname||"";
  var shared=host==="bresilla.com"||host.endsWith(".bresilla.com");
  document.documentElement.classList.add("site-navigation-ready");
  function valid(v){if(!v)return null;var n=Number(v);return Number.isInteger(n)&&n>=0&&n<360?String(n):null;}
  function validZoom(v){if(!v)return null;var n=Number(v);return Number.isFinite(n)&&n>=0.7&&n<=2.0?Math.round(n*100)/100:null;}
  function validTheme(v){return v==="light"||v==="dark"||v==="system"?v:null;}
  function validStyle(v){if(!v)return null;var s=String(v).toLowerCase();if(s==="tsugimori")return "tsugumori";if(s==="halo"||s==="minimal")return "pixel";return s==="pixel"||s==="tsugumori"||s==="material"?s:null;}
  function readCookie(name){try{var p=document.cookie?document.cookie.split("; "):[];for(var i=0;i<p.length;i++){var idx=p[i].indexOf("=");if(idx!==-1&&p[i].slice(0,idx)===name)return decodeURIComponent(p[i].slice(idx+1));}}catch(_){}return null;}
  function writeCookie(name,val,maxAge){try{var a=name+"="+encodeURIComponent(val)+"; Path=/; SameSite=Lax";if(maxAge)a+="; Max-Age="+maxAge;if(shared)a+="; Domain=.bresilla.com";if(location.protocol==="https:")a+="; Secure";document.cookie=a;}catch(_){}}
  function readStorage(k){try{return localStorage.getItem(k);}catch(_){return null;}}
  function writeStorage(k,v){try{localStorage.setItem(k,v);}catch(_){}}
  var root=document.documentElement;
  function preference(cookie,key,validate,fallback){
    var saved=validate(readStorage(key))??validate(fallback), common=validate(readCookie(cookie));
    return shared?(common??saved):(saved??common);
  }
  function syncPrefs(reload){
    var legacy={};
    try{legacy=JSON.parse(readStorage("halo_prefs"))||{};}catch(_){}
    var theme=preference(TCOOKIE,TKEY,validTheme,legacy.theme)||"system";
    var style=preference(SCOOKIE,SKEY,validStyle,legacy.style)||"pixel";
    // Only an explicit Fixed selection persists across reloads.
    var mode=shared?readCookie("bresilla_accent_mode"):readStorage("site-accent-mode");
    var fixed=mode==="fixed";
    var hue=preference(COOKIE,KEY,valid,String(legacy.accent_hue));
    var zoom=preference(ZCOOKIE,ZKEY,validZoom,legacy.zoom_pct/100)||1;
    if(hue===null||(reload&&!fixed)){
      hue=String(hue===null?Math.floor(Math.random()*360):(Number(hue)+72+Math.floor(Math.random()*217))%360);
    }
    if(valid(readCookie(COOKIE))!==hue)writeCookie(COOKIE,hue,fixed?31536000:0);
    if(theme==="system")root.removeAttribute("data-theme");
    else root.setAttribute("data-theme",theme);
    root.setAttribute("data-style",style);
    root.dataset.hueLock=fixed?"1":"0";
    root.dataset.hue=hue;
    root.style.setProperty("--accent","hsl("+hue+" 65% 50%)");
    if(zoom===1)root.style.removeProperty("zoom");
    else root.style.setProperty("zoom",String(zoom));
    writeStorage(TKEY,theme);
    writeStorage(SKEY,style);
    writeStorage(KEY,hue);
    writeStorage("site-accent-mode",fixed?"fixed":"shuffle");
    writeStorage(ZKEY,zoom.toFixed(2));
    writeStorage("halo_prefs",JSON.stringify({theme:theme,style:style,accent_hue:Number(hue),hue_locked:fixed,zoom_pct:Math.round(zoom*100)}));
    window.dispatchEvent(new Event("halo-prefs"));
  }
  var nav=performance.getEntriesByType&&performance.getEntriesByType("navigation")[0];
  syncPrefs(nav?nav.type==="reload":performance.navigation?.type===1);
  function refreshPrefs(){syncPrefs(false);}
  if(shared&&window.cookieStore)window.cookieStore.addEventListener("change",refreshPrefs);
  window.addEventListener("focus",refreshPrefs);
  window.addEventListener("pageshow",function(e){if(e.persisted)refreshPrefs();});
  window.addEventListener("storage",function(e){
    if([TKEY,SKEY,KEY,ZKEY,"site-accent-mode"].includes(e.key))refreshPrefs();
  });
  function setZoom(z){
    var value=Math.min(2,Math.max(0.7,z)).toFixed(2);
    writeStorage(ZKEY,value);
    writeCookie(ZCOOKIE,value,31536000);
    refreshPrefs();
  }
  function dismissNav(target){
    var toggle=document.querySelector('.site-nav-toggle[aria-expanded="true"]');
    if(toggle&&(!target||!target.closest(".site-nav-toggle,#site-sections"))){
      toggle.click();
      if(!target)toggle.focus();
    }
  }
  function revealTabs(){
    document.querySelectorAll("main .tabs > .on").forEach(function(tab){
      var strip=tab.parentElement,width=strip.clientWidth;
      if(!width||strip.scrollWidth<=width)return;
      var left=tab.offsetLeft,right=left+tab.offsetWidth;
      if(left<strip.scrollLeft+12||right>strip.scrollLeft+width-12){
        strip.scrollLeft=(left+right-width)/2;
      }
    });
  }
  window.addEventListener("resize",revealTabs);
  window.addEventListener("halo-prefs",revealTabs);
  document.fonts.addEventListener("loadingdone",revealTabs);
  function revealSection(body,hash,animate){
    var id=hash.slice(1);
    try{id=decodeURIComponent(id);}catch(_){}
    if(!id)return false;
    var el=body.querySelector('#'+CSS.escape(id)+",a[name="+CSS.escape(id)+"]");
    if(!el)return false;
    for(var parent=el.parentElement;parent&&parent!==body;parent=parent.parentElement){
      if(parent.tagName==="DETAILS")parent.open=true;
    }
    var smooth=animate&&!matchMedia("(prefers-reduced-motion: reduce)").matches;
    el.scrollIntoView({behavior:smooth?"smooth":"instant",block:"start"});
    return true;
  }
  function syncPictures(){
    document.querySelectorAll(".prose picture source[media]").forEach(function(source){
      var original=source.dataset.originalMedia||source.media;
      var match=original.match(/^\s*\(\s*prefers-color-scheme\s*:\s*(light|dark)\s*\)\s*$/i);
      if(!match)return;
      source.dataset.originalMedia=original;
      var theme=root.dataset.theme;
      var media=theme?(theme===match[1].toLowerCase()?"all":"not all"):original;
      if(source.media!==media)source.media=media;
    });
  }
  new MutationObserver(syncPictures).observe(root,{attributes:true,attributeFilter:["data-theme"]});
  window.addEventListener("halo-document",function(){
    syncPictures();
    var body=document.querySelector(".readme-body.prose");
    if(!body)return;
    var suffixes=new Map();
    body.querySelectorAll("h1,h2,h3,h4,h5,h6").forEach(function(h){
      if(h.querySelector(".md-anchor"))return;
      if(!h.id){
        var base=h.textContent.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}\p{Pc} -]/gu,"").replaceAll(" ","-");
        if(!base)return;
        var suffix=suffixes.get(base)||0,id=base;
        while(document.getElementById(id))id=base+"-"+(++suffix);
        suffixes.set(base,suffix);
        h.id=id;
      }
      var link=document.createElement("a");
      link.className="md-anchor";
      link.href='#'+encodeURIComponent(h.id);
      link.setAttribute("aria-label","Link to section");
      link.textContent='#';
      h.append(link);
    });
    revealSection(body,location.hash,false);
  });
  document.addEventListener("click",function(e){
    dismissNav(e.target);
    var pops=document.querySelectorAll("details.site-account[open], .branch-pop[open], .clone-pop[open], .addfile-pop[open]");
    for(var i=0;i<pops.length;i++){
      if(!pops[i].contains(e.target))pops[i].removeAttribute("open");
      else if(e.target.closest("button.item, a.item"))pops[i].removeAttribute("open");
    }
    var t=e.target;
    if(t&&!t.closest)t=t.parentElement;
    if(!t||!t.closest)return;
    if(t.closest("main .tabs"))requestAnimationFrame(revealTabs);
    var copyBtn=t.closest(".md-code-copy");
    if(copyBtn){
      var wrap=copyBtn.closest(".md-code-wrap");
      var code=wrap&&wrap.querySelector("pre code");
      if(code&&navigator.clipboard&&navigator.clipboard.writeText){
        if(!copyBtn._prevNodes)copyBtn._prevNodes=Array.prototype.slice.call(copyBtn.childNodes);
        navigator.clipboard.writeText(code.textContent||"").then(function(){
          copyBtn.classList.add("copied");
          copyBtn.textContent="Copied";
          clearTimeout(copyBtn._copyTimer);
          copyBtn._copyTimer=setTimeout(function(){
            copyBtn.classList.remove("copied");
            copyBtn.textContent="";
            for(var j=0;j<copyBtn._prevNodes.length;j++)copyBtn.appendChild(copyBtn._prevNodes[j]);
          },1500);
        },function(){});
      }
      return;
    }
    var anchor=t.closest(".prose a[href^='#']");
    if(anchor&&!e.defaultPrevented&&!e.ctrlKey&&!e.metaKey&&!e.altKey&&!e.shiftKey){
      var rawHash=anchor.getAttribute("href");
      if(revealSection(anchor.closest(".prose"),rawHash,true)){
        e.preventDefault();
        history.replaceState(history.state,"",rawHash);
      }
    }
  });
  document.addEventListener("keydown",function(e){
    if(e.key==="Escape"){
      if(document.querySelector("dialog[open]"))return;
      dismissNav(null);
      var pops=document.querySelectorAll("details.site-account[open], .branch-pop[open], .clone-pop[open], .addfile-pop[open]");
      for(var i=0;i<pops.length;i++)pops[i].removeAttribute("open");
      return;
    }
    if(document.querySelector("dialog[open]"))return;
    if(e.ctrlKey||e.metaKey){
      var zoom=validZoom(root.style.zoom)||1;
      if(e.key==="="||e.key==="+"){e.preventDefault();setZoom(zoom+0.1);}
      else if(e.key==="-"){e.preventDefault();setZoom(zoom-0.1);}
      else if(e.key==="0"){e.preventDefault();setZoom(1);}
      return;
    }
    if(e.altKey)return;
    var el=e.target;
    if(el&&el.matches(".readme-head [role=tab]")){
      var tabs=Array.from(el.parentElement.querySelectorAll("[role=tab]"));
      var index=tabs.indexOf(el);
      if(e.key==="ArrowLeft")index=(index+tabs.length-1)%tabs.length;
      else if(e.key==="ArrowRight")index=(index+1)%tabs.length;
      else if(e.key==="Home")index=0;
      else if(e.key==="End")index=tabs.length-1;
      else index=-1;
      if(index!==-1){
        e.preventDefault();
        tabs[index].focus({preventScroll:true});
        tabs[index].click();
        return;
      }
    }
    if(el&&(el.closest("input,textarea,select")||el.isContentEditable))return;
    if(e.key==="s"||e.key==="S"){
      var s=document.querySelector(".side-search input");
      if(s){e.preventDefault();s.focus();s.select();}
    }else if(e.key==="t"||e.key==="T"){
      var g=document.querySelector(".goto-file-input");
      if(g){e.preventDefault();g.focus();g.select();}
    }
  });
})();
"#,
    include_str!("material.js"),
    include_str!("feedback.js"),
    include_str!("panels.js"),
    include_str!("tsugumori.js")
);

pub async fn serve_asset(
    State(state): State<Arc<AppState>>,
    req_headers: HeaderMap,
    Query(q): Query<AssetQuery>,
    Path(rel): Path<String>,
) -> Response {
    let ver = state.assets.asset_ver.as_str();
    let cc = cache_control_for(q.v.as_deref(), ver);
    if rel == "halo.css" {
        return serve_css(State(state), req_headers, Query(q)).await;
    }
    if rel == "init.js" {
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
            HeaderValue::from_static("application/javascript; charset=utf-8"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
        if let Ok(v) = HeaderValue::from_str(&state.assets.css_etag) {
            headers.insert(header::ETAG, v);
        }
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
            HeaderValue::from_static(if q.v.as_deref() == Some(ver) {
                "public, max-age=31536000, immutable"
            } else {
                "public, max-age=86400"
            }),
        );
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, tokens::BRESILLA_LOGO_SVG).into_response();
    }
    if rel == "boot.js" {
        let Some(js) = &state.assets.js_entry else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if req_headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|etag| etag == state.assets.css_etag)
        {
            return StatusCode::NOT_MODIFIED.into_response();
        }
        let body = if let Some(wasm) = &state.assets.wasm_entry {
            format!(
                "import init from \"/assets/{js}?v={ver}\";\ninit({{ module_or_path: \"/assets/{wasm}?v={ver}\" }});\n"
            )
        } else {
            format!("import init from \"/assets/{js}?v={ver}\";\ninit();\n")
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/javascript; charset=utf-8"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
        if let Ok(v) = HeaderValue::from_str(&state.assets.css_etag) {
            headers.insert(header::ETAG, v);
        }
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, body).into_response();
    }
    if rel.is_empty() || rel.contains("..") || rel.starts_with('/') || rel.contains('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let accepts_br = req_headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ae| ae.contains("br"));

    if let Some(asset) = state.assets.preloaded.get(&rel) {
        if req_headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|etag| etag == asset.etag)
        {
            return StatusCode::NOT_MODIFIED.into_response();
        }
        let (bytes, is_br) = if accepts_br && let Some(br) = &asset.br {
            (br.clone(), true)
        } else if let Some(raw) = &asset.raw {
            (raw.clone(), false)
        } else if let Some(br) = &asset.br {
            (br.clone(), true)
        } else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(asset.content_type),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
        headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        if let Ok(v) = HeaderValue::from_str(&asset.etag) {
            headers.insert(header::ETAG, v);
        }
        if is_br {
            headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
        }
        apply_security_headers(&mut headers);
        return (StatusCode::OK, headers, bytes).into_response();
    }

    let Some(dist) = &state.assets.dist_dir else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let raw_path = dist.join(&rel);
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
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cc));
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
    } else if path.ends_with(".txt") {
        "text/plain; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}
