# halo

Pluggable Rust web UI and BFF host for Servworks services and external tools.

## Architecture

### Core Host Crates (`crates/`)
- `crates/halo-protocol`: Generic protocol DTOs, plugin manifest/discovery schema (`PluginManifest`, `ExternalPluginDiscovery`), routes, and design tokens (`serde` + `serde_json` only).
- `crates/halo-core`: Renderer-agnostic validators, formatters, `Ctrl+K` palette, preferences, and generic `HaloTransport` trait (zero `dioxus`/`morf`/`web-sys`/`tokio`/`reqwest`).
- `crates/halo-plugin`: Plugin SDK exporting `HaloBffPlugin` + `BffHost` (behind `bff` feature) and `HaloWebPlugin` + `WebHost` + shared UI `kit` (behind `web` feature).
- `crates/halo-bff`: Generic Axum BFF host (`halo serve`, `halo check-config`, `halo plugins`, `halo gen-completions`) handling OIDC/PKCE/nonce, CSRF, strict CSP, compiled plugin registry (feature-gated `plugin-*`), and the runtime **External Plugin Bridge** (`/bff/v1/ext/{id}/*`).
- `crates/halo-web`: Generic Dioxus WASM SPA dispatcher mounting compiled `HaloWebPlugin`s or the built-in `ExternalPluginView` renderer.

### Service Plugins (`plugins/`)
Each Servworks binary has its own self-contained crate with `protocol` + `state` always on and `bff` / `web` behind Cargo features:
- `plugins/info` (`halo-plugin-info`)
- `plugins/silo` (`halo-plugin-silo`)
- `plugins/bank` (`halo-plugin-bank`)
- `plugins/cast` (`halo-plugin-cast`)
- `plugins/warp` (`halo-plugin-warp`)
- `plugins/gate` (`halo-plugin-gate`)
- `plugins/veco` (`halo-plugin-veco`)

Build with all plugins (default) or a single plugin:
```bash
cargo build -p halo-bff --no-default-features --features plugin-silo
```

### External Plugin API (Zero Recompile)
Any external binary can plug into `halo` over HTTP or a Unix-domain socket by exposing `GET /.well-known/halo-plugin.json`:
```bash
halo serve --app mytool --plugin mytool=http://127.0.0.1:9100
halo serve --app mytool --plugin mytool=unix:///run/mytool/halo.sock
halo serve --app mytool --plugins-dir /etc/halo/plugins.d
```
Halo automatically discovers its manifest, surfaces it in `/bff/v1/plugins` and `Ctrl+K`, checks its `health_path` in `/readyz`, proxies `/bff/v1/ext/<id>/*` with OIDC identity forwarding (`X-Forwarded-User`, `X-Forwarded-Groups`, `X-Halo-Plugin-Id`) + CSRF/same-origin enforcement, and renders its `nav`/`actions` natively in `halo-web`.
