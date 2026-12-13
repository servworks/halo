//! Generic native-styled Dioxus renderer for dynamic external HTTP/UDS plugins.

use dioxus::prelude::*;
use halo_core::HaloTransport;
use halo_plugin::{
    kit::{Badge, ConfirmButton, StatGrid},
    web::WebHost,
};
use halo_protocol::{ExternalViewKind, Flash, PluginActionSpec, StatusTone};
use std::collections::BTreeMap;

/// Renders any runtime external plugin described by `PluginManifest` via `/bff/v1/ext/{id}/*`.
#[component]
pub fn ExternalPluginView(host: WebHost, on_flash: EventHandler<Flash>) -> Element {
    let manifest = host.manifest.clone();
    let api_prefix = manifest.api_prefix.clone();
    let active_tab = host.active_tab.clone();

    let nav_item = manifest
        .nav
        .iter()
        .find(|n| n.id == active_tab)
        .or_else(|| manifest.nav.first())
        .cloned();

    let mut payload = use_signal(|| Option::<serde_json::Value>::None);
    let mut loading = use_signal(|| false);
    let mut loaded_key = use_signal(String::new);

    let endpoint_key = nav_item
        .as_ref()
        .and_then(|n| n.endpoint.clone())
        .unwrap_or_else(|| "/".to_owned());
    let fetch_url = format!(
        "{}/{}",
        api_prefix.trim_end_matches('/'),
        endpoint_key.trim_start_matches('/')
    );

    let t_load = host.transport.clone();
    let url_load = fetch_url.clone();
    let key_now = format!("{}:{active_tab}", manifest.id);
    use_effect(move || {
        if loaded_key() != key_now {
            loaded_key.set(key_now.clone());
            loading.set(true);
            let client = t_load.clone();
            let u = url_load.clone();
            spawn(async move {
                match client.request_json("GET", &u, None).await {
                    Ok(val) => payload.set(Some(val)),
                    Err(err) => on_flash.call(Flash::error(err.message)),
                }
                loading.set(false);
            });
        }
    });

    let view_kind = nav_item
        .as_ref()
        .map(|n| n.view)
        .unwrap_or(ExternalViewKind::Dashboard);
    let is_admin = host
        .session
        .as_ref()
        .is_some_and(|s| s.is_admin || s.identity.is_admin_for(&manifest.id));

    rsx! {
        div { class: "stack",
            div { class: "tb",
                h2 { "{manifest.title}" }
                Badge {
                    label: format!("external v{}", manifest.version),
                    tone: if manifest.healthy.unwrap_or(true) { StatusTone::Ok } else { StatusTone::Warn }
                }
                div { class: "spacer" }
                button {
                    class: "ghost small",
                    onclick: move |_| loaded_key.set(String::new()),
                    "Refresh"
                }
            }
            if !manifest.description.is_empty() {
                p { class: "mute", "{manifest.description}" }
            }
            if loading() {
                div { class: "card", "Loading plugin data..." }
            } else if let Some(val) = payload() {
                {render_value(view_kind, &val)}
            } else {
                div { class: "empty", "No data returned by external plugin." }
            }
            if !manifest.actions.is_empty() {
                div { class: "stack",
                    for act in manifest.actions.iter().filter(|a| !a.admin_only || is_admin).cloned() {
                        ActionCard {
                            action: act,
                            api_prefix: api_prefix.clone(),
                            host: host.clone(),
                            on_flash: on_flash,
                            on_done: move |_| loaded_key.set(String::new()),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ActionCard(
    action: PluginActionSpec,
    api_prefix: String,
    host: WebHost,
    on_flash: EventHandler<Flash>,
    on_done: EventHandler<()>,
) -> Element {
    let mut values = use_signal(|| {
        let mut init = BTreeMap::new();
        for f in &action.fields {
            init.insert(f.name.clone(), f.default_value.clone().unwrap_or_default());
        }
        init
    });

    let run_action = {
        let client = host.transport.clone();
        let method = action.method.clone();
        let url = format!(
            "{}/{}",
            api_prefix.trim_end_matches('/'),
            action.endpoint.trim_start_matches('/')
        );
        let label = action.label.clone();
        move || {
            let c = client.clone();
            let m = method.clone();
            let u = url.clone();
            let lbl = label.clone();
            let map = values();
            let body = if map.is_empty() {
                None
            } else {
                Some(serde_json::to_value(map).unwrap_or(serde_json::Value::Null))
            };
            spawn(async move {
                match c.request_json(&m, &u, body).await {
                    Ok(res) => {
                        let msg = res
                            .get("message")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{lbl} succeeded"));
                        on_flash.call(Flash::success(msg));
                        on_done.call(());
                    }
                    Err(err) => on_flash.call(Flash::error(err.message)),
                }
            });
        }
    };

    rsx! {
        section { class: "set",
            h3 { "{action.label}" }
            div { class: "body",
                if !action.fields.is_empty() {
                    div { class: "fields",
                        for field in &action.fields {
                            {
                                let fname = field.name.clone();
                                let cur = values().get(&fname).cloned().unwrap_or_default();
                                let input_type = if field.secret { "password" } else { "text" };
                                rsx! {
                                    label { "{field.label}" }
                                    input {
                                        r#type: "{input_type}",
                                        placeholder: "{field.placeholder}",
                                        value: "{cur}",
                                        oninput: move |e| {
                                            values.write().insert(fname.clone(), e.value());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "tb", style: "margin-top: 10px;",
                    if action.confirm {
                        ConfirmButton {
                            label: action.label.clone(),
                            on_confirm: move |_| run_action(),
                        }
                    } else {
                        button {
                            onclick: move |_| run_action(),
                            "{action.label}"
                        }
                    }
                }
            }
        }
    }
}

fn render_value(kind: ExternalViewKind, val: &serde_json::Value) -> Element {
    match kind {
        ExternalViewKind::Dashboard => {
            if let Some(obj) = val.as_object() {
                let stats: Vec<(String, String)> = obj
                    .iter()
                    .filter(|(_, v)| v.is_string() || v.is_number() || v.is_boolean())
                    .map(|(k, v)| (k.clone(), scalar_string(v)))
                    .collect();
                let nested: Vec<(String, serde_json::Value)> = obj
                    .iter()
                    .filter(|(_, v)| v.is_array() || v.is_object())
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                rsx! {
                    if !stats.is_empty() {
                        StatGrid { items: stats }
                    }
                    for (k, v) in nested {
                        div { class: "card",
                            h3 { "{k}" }
                            {render_nested(&v)}
                        }
                    }
                }
            } else {
                render_nested(val)
            }
        }
        ExternalViewKind::Table => render_nested(val),
        ExternalViewKind::KeyValue => {
            if let Some(obj) = val.as_object() {
                rsx! {
                    div { class: "card",
                        table {
                            tbody {
                                for (k, v) in obj {
                                    tr {
                                        th { "{k}" }
                                        td { code { "{scalar_string(v)}" } }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                render_nested(val)
            }
        }
        ExternalViewKind::Markdown => {
            let text = val
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    val.get("markdown")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| serde_json::to_string_pretty(val).unwrap_or_default());
            rsx! { pre { class: "card", "{text}" } }
        }
        ExternalViewKind::Json => {
            let pretty = serde_json::to_string_pretty(val).unwrap_or_default();
            rsx! { pre { class: "card", "{pretty}" } }
        }
    }
}

fn render_nested(val: &serde_json::Value) -> Element {
    if let Some(arr) = val.as_array() {
        if arr.is_empty() {
            return rsx! { div { class: "empty", "Empty list." } };
        }
        if let Some(first) = arr.first().and_then(|v| v.as_object()) {
            let cols: Vec<String> = first.keys().cloned().collect();
            return rsx! {
                table {
                    thead {
                        tr {
                            for c in &cols {
                                th { "{c}" }
                            }
                        }
                    }
                    tbody {
                        for row in arr {
                            tr {
                                for c in &cols {
                                    td { "{row.get(c).map(scalar_string).unwrap_or_default()}" }
                                }
                            }
                        }
                    }
                }
            };
        }
    }
    let pretty = serde_json::to_string_pretty(val).unwrap_or_default();
    rsx! { pre { "{pretty}" } }
}

fn scalar_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => "-".to_owned(),
        other => other.to_string(),
    }
}
