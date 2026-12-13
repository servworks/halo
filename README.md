# halo

Standalone Rust web UI and BFF for Servworks services (`info`, `silo`, `bank`, `cast`, `warp`, `gate`, `veco`), with renderer-agnostic core logic (`halo-protocol`, `halo-core`, `halo-bff`) decoupled from the replaceable frontend (`halo-web` Dioxus WASM today; `halo-morf` later).

## Workspace

- `crates/halo-protocol`: Shared DTOs, actions, errors, routes, and design tokens (`wasm32` + native).
- `crates/halo-core`: Renderer-agnostic app stores, validators, formatters, and `HaloApi` trait (`wasm32` + native).
- `crates/halo-bff`: Single Axum BFF binary (`halo serve --app <name>`) handling OIDC/CSRF/CSP, pooled backend clients, caching, `/bff/v1/*`, and static WASM assets.
- `crates/halo-web`: Thin Dioxus WASM SPA frontend (replaceable by `halo-morf`).
