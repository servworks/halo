//! Radicle Explorer views: consistent DID/NID identity badges and `/radicle/{rid}` external repository browser.

use super::{VecoPage, file_icon, rel_time, short_did, short_rid};
use crate::highlight::{detect_language, highlight_line};
use crate::protocol::{
    GitUserSummary, RadicleExternalBlobView, RadicleExternalTreeEntry, RadicleFetchExternalReq,
    RadicleImportExternalReq, RepoTab,
};
use crate::state::{LoadState, VecoStore};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, copy_with_feedback},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

/// Default public Radicle HTTP seed host used for external `app.radicle.xyz` links.
pub const DEFAULT_RADICLE_SEED_HOST: &str = "iris.radicle.network";

/// Preset public Radicle HTTP seed hosts offered in the viewer selector.
pub const RADICLE_SEED_PRESETS: &[&str] = &[
    "iris.radicle.network",
    "rosa.radicle.network",
    "seed.radicle.garden",
    "seed.cielago.xyz",
];

#[cfg(target_arch = "wasm32")]
const STORAGE_KEY_VIEWER_MODE: &str = "veco_radicle_viewer_mode";
#[cfg(target_arch = "wasm32")]
const STORAGE_KEY_VIEWER_SEED: &str = "veco_radicle_viewer_seed";

/// Target explorer used when opening a Radicle repository link in Veco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadicleViewerMode {
    Builtin,
    #[default]
    External,
}

/// Persisted browser preference for built-in vs external Radicle web explorer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadicleViewerPrefs {
    pub mode: RadicleViewerMode,
    pub seed_host: String,
}

impl Default for RadicleViewerPrefs {
    fn default() -> Self {
        Self {
            mode: RadicleViewerMode::External,
            seed_host: DEFAULT_RADICLE_SEED_HOST.to_owned(),
        }
    }
}

/// Builds an external Radicle web viewer URL for `rid` on `seed_host` (or a custom base URL).
pub fn external_radicle_repo_url(seed_host: &str, rid: &str) -> String {
    let trimmed = seed_host.trim().trim_end_matches('/');
    let host = if trimmed.is_empty() {
        DEFAULT_RADICLE_SEED_HOST
    } else {
        trimmed
    };
    if host.starts_with("https://") || host.starts_with("http://") {
        format!("{host}/{rid}")
    } else {
        format!("https://app.radicle.xyz/nodes/{host}/{rid}")
    }
}

/// Loads persisted Radicle viewer preferences from `window.localStorage`.
pub fn load_radicle_viewer_prefs() -> RadicleViewerPrefs {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let mode = match storage
                .get_item(STORAGE_KEY_VIEWER_MODE)
                .ok()
                .flatten()
                .as_deref()
            {
                Some("builtin") => RadicleViewerMode::Builtin,
                _ => RadicleViewerMode::External,
            };
            let seed_host = storage
                .get_item(STORAGE_KEY_VIEWER_SEED)
                .ok()
                .flatten()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| DEFAULT_RADICLE_SEED_HOST.to_owned());
            return RadicleViewerPrefs { mode, seed_host };
        }
    }
    RadicleViewerPrefs::default()
}

/// Saves Radicle viewer preferences to `window.localStorage`.
pub fn save_radicle_viewer_prefs(prefs: &RadicleViewerPrefs) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let mode_str = match prefs.mode {
                RadicleViewerMode::Builtin => "builtin",
                RadicleViewerMode::External => "external",
            };
            let _ = storage.set_item(STORAGE_KEY_VIEWER_MODE, mode_str);
            let host = prefs.seed_host.trim();
            let _ = storage.set_item(
                STORAGE_KEY_VIEWER_SEED,
                if host.is_empty() {
                    DEFAULT_RADICLE_SEED_HOST
                } else {
                    host
                },
            );
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = prefs;
}

/// Reusable settings card for configuring the default Radicle repository explorer and seed host.
#[component]
pub fn RadicleViewerSettingsCard() -> Element {
    let ctx = try_use_context::<Signal<RadicleViewerPrefs>>();
    let fallback = use_signal(load_radicle_viewer_prefs);
    let mut prefs = ctx.unwrap_or(fallback);
    let cur = prefs();
    let mut custom_host = use_signal(|| cur.seed_host.clone());

    use_effect(move || {
        let h = prefs().seed_host;
        if *custom_host.peek() != h {
            custom_host.set(h);
        }
    });

    let preview = external_radicle_repo_url(&cur.seed_host, "rad:z3gqcJUoA1n9HaHKufZs5FCSGgv5");

    rsx! {
        div { class: "gbox", style: "margin-bottom:var(--s4)",
            div { class: "gbox-head",
                span { class: "inline-actions", style: "gap:6px",
                    Icon { name: "radicle".to_owned(), size: 15 }
                    span { "Radicle Web Explorer" }
                }
                Badge {
                    label: if cur.mode == RadicleViewerMode::External {
                        "External seed (default)".to_owned()
                    } else {
                        "Built-in Veco viewer".to_owned()
                    },
                    tone: if cur.mode == RadicleViewerMode::External {
                        StatusTone::Ok
                    } else {
                        StatusTone::None
                    },
                }
            }
            div { class: "gbox-body stack",
                div { class: "options",
                    label { class: "choice",
                        input {
                            r#type: "radio",
                            name: "radicle_viewer_mode",
                            checked: cur.mode == RadicleViewerMode::External,
                            onchange: move |_| {
                                let mut next = prefs();
                                next.mode = RadicleViewerMode::External;
                                save_radicle_viewer_prefs(&next);
                                prefs.set(next);
                            },
                        }
                        b { "External Seed Explorer (app.radicle.xyz ↗)" }
                        span { "Opens Radicle repository links directly on the selected public or self-hosted seed explorer." }
                    }
                    label { class: "choice",
                        input {
                            r#type: "radio",
                            name: "radicle_viewer_mode",
                            checked: cur.mode == RadicleViewerMode::Builtin,
                            onchange: move |_| {
                                let mut next = prefs();
                                next.mode = RadicleViewerMode::Builtin;
                                save_radicle_viewer_prefs(&next);
                                prefs.set(next);
                            },
                        }
                        b { "Built-in Veco Radicle Explorer" }
                        span { "Browse seeded Radicle repositories, files, commits, and Heartwood COBs inside Veco." }
                    }
                }
                div { class: "fields",
                    label { "seed preset" }
                    select {
                        value: if RADICLE_SEED_PRESETS.contains(&cur.seed_host.as_str()) {
                            cur.seed_host.clone()
                        } else {
                            "custom".to_owned()
                        },
                        onchange: move |e| {
                            let v = e.value();
                            if v != "custom" {
                                custom_host.set(v.clone());
                                let mut next = prefs();
                                next.seed_host = v;
                                save_radicle_viewer_prefs(&next);
                                prefs.set(next);
                            }
                        },
                        for preset in RADICLE_SEED_PRESETS {
                            option { value: "{preset}", "{preset}" }
                        }
                        if !RADICLE_SEED_PRESETS.contains(&cur.seed_host.as_str()) {
                            option { value: "custom", "{cur.seed_host}" }
                        }
                    }
                    label { "seed host or base URL" }
                    input {
                        placeholder: "iris.radicle.network or https://seed.example.com/nodes/...",
                        value: "{custom_host}",
                        oninput: move |e| {
                            let val = e.value();
                            custom_host.set(val.clone());
                            let trimmed = val.trim().to_owned();
                            if !trimmed.is_empty() {
                                let mut next = prefs();
                                next.seed_host = trimmed;
                                save_radicle_viewer_prefs(&next);
                                prefs.set(next);
                            }
                        },
                    }
                }
                div { class: "mute", style: "font-size:var(--site-font-tiny)",
                    "Link target: "
                    code { "{preview}" }
                }
            }
        }
    }
}

/// Deterministic accent hue for a Radicle DID/NID identicon dot.
pub fn did_hue(raw: &str) -> u16 {
    let mut h: u32 = 2166136261;
    for b in raw.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(16777619);
    }
    (h % 360) as u16
}

/// Consistent DID / NID identity badge with deterministic identicon, alias/username link, delegate shield, and copy button.
#[component]
pub fn RadicleDidBadge(
    did_or_nid: String,
    #[props(default)] alias: Option<String>,
    #[props(default)] is_delegate: bool,
    #[props(default)] users: Vec<GitUserSummary>,
    #[props(default)] on_open_user: Option<EventHandler<String>>,
    #[props(default)] on_flash: Option<EventHandler<Flash>>,
) -> Element {
    let nid = did_or_nid
        .strip_prefix("did:key:")
        .unwrap_or(did_or_nid.as_str())
        .to_owned();
    let linked_user = users.iter().find(|u| {
        u.radicle_did.as_deref().is_some_and(|d| {
            let clean = d.strip_prefix("did:key:").unwrap_or(d);
            clean == nid || d == did_or_nid
        })
    });
    let hue = did_hue(&nid);
    let short = short_did(&did_or_nid);
    let label = linked_user
        .map(|u| format!("@{}", u.username))
        .or(alias)
        .unwrap_or_else(|| short.clone());
    let copy_val = did_or_nid.clone();
    let linked_username = linked_user.map(|u| u.username.clone());

    rsx! {
        span { class: "inline-actions", style: "gap:5px;display:inline-flex;align-items:center", title: "{did_or_nid}",
            span {
                style: "width:9px;height:9px;border-radius:50%;display:inline-block;background:hsl({hue}, 65%, 52%)",
            }
            if let (Some(uname), Some(cb)) = (linked_username, on_open_user) {
                a {
                    class: "row-link",
                    href: "/u/{uname}",
                    onclick: move |e| {
                        e.prevent_default();
                        cb.call(uname.clone());
                    },
                    strong { "{label}" }
                }
            } else {
                code { "{label}" }
            }
            if label != short {
                span { class: "mute", style: "font-size:var(--site-font-tiny)", "({short})" }
            }
            if is_delegate {
                span { title: "Repository delegate", Icon { name: "shield".to_owned(), size: 12 } }
            }
            if let Some(flash_cb) = on_flash {
                button {
                    r#type: "button",
                    class: "gbtn sm ghost",
                    style: "padding:1px 4px",
                    title: "Copy {did_or_nid}",
                    onclick: move |_| copy_with_feedback(&copy_val, flash_cb, "Copied DID/NID"),
                    Icon { name: "copy".to_owned(), size: 11 }
                }
            }
        }
    }
}

/// Live SSE event log showing real-time `radicle` P2P events from `/bff/v1/veco/events`.
#[component]
pub fn RadicleLiveEventLog() -> Element {
    let mut entries = use_signal(Vec::<(String, String, String, String)>::new);
    let mut status = use_signal(|| "connecting".to_owned());

    let sse_slot: std::rc::Rc<std::cell::RefCell<Option<halo_plugin::kit::SseHandle>>> =
        use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(None)));

    let slot_eff = std::rc::Rc::clone(&sse_slot);
    use_effect(move || {
        slot_eff.borrow_mut().take();
        let handle = halo_plugin::kit::open_sse(
            "/bff/v1/veco/events?type=radicle",
            &["radicle"],
            move || status.set("live".to_owned()),
            move || status.set("reconnecting".to_owned()),
            move |_ev_name, _id, data| {
                status.set("live".to_owned());
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&data) {
                    let kind = v
                        .get("kind")
                        .and_then(|x| x.as_str())
                        .unwrap_or("radicle")
                        .to_owned();
                    let rid = v
                        .get("rid")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let remote = v
                        .get("remote")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let detail = v
                        .get("detail")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned();
                    let mut list = entries.write();
                    list.insert(0, (kind, rid, remote, detail));
                    if list.len() > 50 {
                        list.truncate(50);
                    }
                }
            },
        );
        *slot_eff.borrow_mut() = handle;
    });

    let rows = entries();
    let st = status();
    rsx! {
        div { class: "gbox", style: "margin-top:var(--s4)",
            div { class: "gbox-head",
                div { class: "inline-actions", style: "gap:8px",
                    Icon { name: "activity".to_owned(), size: 15 }
                    span { "Live Radicle P2P Events ({rows.len()})" }
                    Badge {
                        label: st.clone(),
                        tone: if st == "live" { StatusTone::Ok } else { StatusTone::Warn },
                    }
                }
                if !rows.is_empty() {
                    button {
                        r#type: "button",
                        class: "gbtn sm ghost",
                        onclick: move |_| entries.set(Vec::new()),
                        "Clear"
                    }
                }
            }
            if rows.is_empty() {
                div { class: "gbox-body empty", "Listening for live P2P peer, seed, and fetch events via SSE…" }
            } else {
                for (kind, rid, remote, detail) in rows {
                    div { class: "gbox-row",
                        div { class: "inline-actions", style: "gap:8px;flex-wrap:wrap",
                            Badge { label: kind, tone: StatusTone::Ok }
                            if !rid.is_empty() {
                                code { title: "{rid}", "{short_rid(&rid)}" }
                            }
                            if !remote.is_empty() {
                                code { title: "{remote}", "{short_did(&remote)}" }
                            }
                            span { class: "mute", "{detail}" }
                        }
                    }
                }
            }
        }
    }
}

/// Read-only Radicle Explorer view for any seeded repository (`/radicle/{rid}`).
#[component]
pub fn RadicleRepoBrowserPage(
    rid: String,
    #[props(default)] signed_in: bool,
    is_admin: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let viewer_prefs = try_use_context::<Signal<RadicleViewerPrefs>>();
    let mut active_tab = use_signal(|| "code".to_owned());
    let mut selected_rev = use_signal(|| Option::<String>::None);
    let mut current_dir = use_signal(String::new);
    let mut sub_tree = use_signal(|| Option::<Vec<RadicleExternalTreeEntry>>::None);
    let mut active_blob = use_signal(|| Option::<RadicleExternalBlobView>::None);
    let mut show_clone = use_signal(|| false);
    let mut import_path = use_signal(String::new);
    let mut import_private = use_signal(|| false);
    let mut show_import = use_signal(|| false);
    let mut loaded_key = use_signal(String::new);
    let mut recovering = use_signal(|| false);

    let rid_eff = rid.clone();
    let t_eff = transport.clone();
    use_effect(move || {
        let rev_now = selected_rev();
        let key = format!("{rid_eff}:{}", rev_now.as_deref().unwrap_or("head"));
        if loaded_key() == key {
            return;
        }
        loaded_key.set(key.clone());
        current_dir.set(String::new());
        sub_tree.set(None);
        active_blob.set(None);
        store.write().radicle_external_repo = LoadState::Loading;
        let client = t_eff.clone();
        let r = rid_eff.clone();
        let key_for_task = key;
        spawn(async move {
            let mut st = store.read().clone();
            let _ = st
                .load_radicle_external_repo(&client, &r, rev_now.as_deref())
                .await;
            if *loaded_key.peek() == key_for_task {
                store.write().radicle_external_repo = st.radicle_external_repo;
            }
        });
    });

    let current = store.read().clone();
    let users = current
        .overview
        .data()
        .map(|o| o.users.clone())
        .unwrap_or_default();

    let detail = match &current.radicle_external_repo {
        LoadState::Idle | LoadState::Loading => {
            return rsx! {
                div { class: "gbox",
                    div { class: "gbox-body empty", "Loading Radicle repository {rid}…" }
                }
            };
        }
        LoadState::Error(err) => {
            let t_retry = transport.clone();
            let r_retry = rid.clone();
            let seed_host = viewer_prefs
                .map(|p| p().seed_host)
                .unwrap_or_else(|| DEFAULT_RADICLE_SEED_HOST.to_owned());
            let ext_url = external_radicle_repo_url(&seed_host, &rid);
            let matched_local = current.overview.data().and_then(|o| {
                o.repos
                    .iter()
                    .find(|r| r.radicle_rid.as_deref() == Some(rid.as_str()))
                    .cloned()
            });
            return rsx! {
                div { class: "gbox",
                    div { class: "gbox-head",
                        span { class: "inline-actions", style: "gap:6px",
                            Icon { name: "radicle".to_owned(), size: 15 }
                            span { "Radicle Repository" }
                            code { "{short_rid(&rid)}" }
                        }
                        div { class: "inline-actions", style: "gap:6px;flex-wrap:wrap",
                            a {
                                class: "gbtn sm ghost",
                                href: "{ext_url}",
                                target: "_blank",
                                rel: "noopener",
                                "Open on app.radicle.xyz ↗"
                            }
                            if let Some(ref local) = matched_local {
                                {
                                    let vp = local.full_name.clone();
                                    let t_open = transport.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm ghost",
                                            onclick: move |_| {
                                                page.set(VecoPage::Root);
                                                super::explore::open_repo_action(
                                                    vp.clone(),
                                                    RepoTab::Radicle,
                                                    t_open.clone(),
                                                    store,
                                                );
                                            },
                                            "Open in Veco"
                                        }
                                    }
                                }
                                if signed_in || is_admin {
                                    {
                                        let vp_sync = local.full_name.clone();
                                        let t_sync = transport.clone();
                                        let r_sync = rid.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "gbtn sm primary",
                                                disabled: recovering(),
                                                onclick: move |_| {
                                                    let client = t_sync.clone();
                                                    let repo_name = vp_sync.clone();
                                                    let old_r = r_sync.clone();
                                                    let rev_now = selected_rev();
                                                    recovering.set(true);
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.radicle_sync(&client, &repo_name).await {
                                                            Ok(res) => {
                                                                on_flash.call(Flash::success(res.message));
                                                                st.load_overview(&client).await;
                                                                let _ = st.load_radicle_node(&client).await;
                                                                let next_rid = st
                                                                    .overview
                                                                    .data()
                                                                    .and_then(|o| o.repos.iter().find(|x| x.full_name == repo_name))
                                                                    .and_then(|x| x.radicle_rid.clone())
                                                                    .unwrap_or(old_r);
                                                                let _ = st.load_radicle_external_repo(&client, &next_rid, rev_now.as_deref()).await;
                                                                let mut w = store.write();
                                                                w.overview = st.overview;
                                                                w.radicle_node = st.radicle_node;
                                                                w.radicle_external_repo = st.radicle_external_repo;
                                                                drop(w);
                                                                page.set(VecoPage::RadicleRepo(next_rid));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        recovering.set(false);
                                                    });
                                                },
                                                if recovering() { "Syncing…" } else { "Sync / Recover" }
                                            }
                                        }
                                    }
                                }
                            }
                            button {
                                r#type: "button",
                                class: "gbtn sm ghost",
                                onclick: move |_| {
                                    let client = t_retry.clone();
                                    let r = r_retry.clone();
                                    let rev_now = selected_rev();
                                    store.write().radicle_external_repo = LoadState::Loading;
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        let _ = st
                                            .load_radicle_external_repo(&client, &r, rev_now.as_deref())
                                            .await;
                                        store.write().radicle_external_repo = st.radicle_external_repo;
                                    });
                                },
                                "Retry"
                            }
                            button {
                                r#type: "button",
                                class: "gbtn sm ghost",
                                onclick: move |_| page.set(VecoPage::RadicleHub),
                                "Back to Radicle Hub"
                            }
                        }
                    }
                    div { class: "gbox-body",
                        if let Some(ref local) = matched_local {
                            p {
                                "Repository "
                                strong { "{local.full_name}" }
                                " is published to Radicle but is currently missing from local Radicle storage."
                            }
                        }
                        p { class: "mute", "{err.message}" }
                    }
                }
            };
        }
        LoadState::Ready(d) => d.clone(),
    };

    let rad_clone_cmd = format!("rad clone {}", detail.rid);
    let rad_seed_cmd = match &detail.local_nid {
        Some(nid) => format!("rad clone {} --seed {nid}", detail.rid),
        None => format!("rad seed {}", detail.rid),
    };
    let git_clone_cmd = format!("git clone {}", detail.git_http_url);
    let visible_tree = sub_tree().unwrap_or_else(|| detail.tree.clone());

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        button {
                            r#type: "button",
                            class: "gbtn sm ghost",
                            onclick: move |_| page.set(VecoPage::RadicleHub),
                            "← Radicle"
                        }
                        Icon { name: "radicle".to_owned(), size: 18 }
                        span { class: "repo-name", "{detail.name}" }
                    }
                    div { id: "repo-title-labels",
                        Badge {
                            label: if detail.visibility.is_empty() { "public".to_owned() } else { detail.visibility.clone() },
                            tone: if detail.visibility == "private" { StatusTone::Warn } else { StatusTone::Ok },
                        }
                        Badge {
                            label: format!("quorum {}/{}", detail.threshold, detail.delegates.len().max(1)),
                            tone: StatusTone::None,
                        }
                    }
                }
                div { class: "repo-actions",
                    span { class: "mute", style: "font-size:var(--site-font-tiny)", "Seeded by {detail.seeding.max(detail.seeds.len())} node(s)" }
                    CopyButton { text: detail.rid.clone(), title: format!("Copy {}", detail.rid) }
                    {
                        let seed_host = viewer_prefs
                            .map(|p| p().seed_host)
                            .unwrap_or_else(|| DEFAULT_RADICLE_SEED_HOST.to_owned());
                        let ext_url = external_radicle_repo_url(&seed_host, &detail.rid);
                        rsx! {
                            a {
                                class: "gbtn sm ghost",
                                href: "{ext_url}",
                                target: "_blank",
                                rel: "noopener",
                                title: "Open on external Radicle web explorer ({seed_host})",
                                "app.radicle.xyz ↗"
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        class: "gbtn sm primary",
                        onclick: move |_| show_clone.set(!show_clone()),
                        Icon { name: "download".to_owned(), size: 13 }
                        span { "Clone" }
                    }
                    if let Some(ref vp) = detail.veco_path {
                        {
                            let vp_open = vp.clone();
                            let t_open = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm ghost",
                                    onclick: move |_| {
                                        page.set(VecoPage::Root);
                                        super::explore::open_repo_action(
                                            vp_open.clone(),
                                            RepoTab::Code,
                                            t_open.clone(),
                                            store,
                                        );
                                    },
                                    "Open in Veco"
                                }
                            }
                        }
                    }
                    if is_admin {
                        {
                            let c_fetch = transport.clone();
                            let r_fetch = detail.rid.clone();
                            let c_unseed = transport.clone();
                            let r_unseed = detail.rid.clone();
                            let default_imp = format!("external/{}", detail.name);
                            let has_local = detail.veco_path.is_some();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm ghost",
                                    onclick: move |_| {
                                        let client = c_fetch.clone();
                                        let r = r_fetch.clone();
                                        let rev_now = selected_rev();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.radicle_fetch_rid(&client, RadicleFetchExternalReq { rid: r.clone(), from: None }).await {
                                                Ok(res) => {
                                                    on_flash.call(if res.ok { Flash::success(res.message) } else { Flash::error(res.message) });
                                                    let _ = st.load_radicle_external_repo(&client, &r, rev_now.as_deref()).await;
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            let mut w = store.write();
                                            w.radicle_external_repo = st.radicle_external_repo;
                                            w.radicle_node = st.radicle_node;
                                        });
                                    },
                                    "Fetch"
                                }
                                if !has_local {
                                    button {
                                        r#type: "button",
                                        class: "gbtn sm ghost",
                                        onclick: move |_| {
                                            if import_path().is_empty() {
                                                import_path.set(default_imp.clone());
                                            }
                                            show_import.set(!show_import());
                                        },
                                        "Import to Veco"
                                    }
                                }
                                ConfirmButton {
                                    label: "Unseed".to_owned(),
                                    on_confirm: move |_| {
                                        let client = c_unseed.clone();
                                        let r = r_unseed.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.radicle_unseed_external(&client, &r).await {
                                                Ok(res) => {
                                                    on_flash.call(Flash::success(res.message));
                                                    page.set(VecoPage::RadicleHub);
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.write().radicle_node = st.radicle_node;
                                        });
                                    },
                                }
                            }
                        }
                    }
                }
            }
            if !detail.description.is_empty() {
                p { class: "mute", style: "margin:4px 0 8px", "{detail.description}" }
            }
            nav { class: "tabs", aria_label: "Radicle repository sections",
                button {
                    r#type: "button",
                    class: if active_tab() == "code" { "on" } else { "" },
                    onclick: move |_| active_tab.set("code".to_owned()),
                    Icon { name: "code".to_owned(), size: 14 }
                    span { class: "label", "Code" }
                }
                button {
                    r#type: "button",
                    class: if active_tab() == "commits" { "on" } else { "" },
                    onclick: move |_| active_tab.set("commits".to_owned()),
                    Icon { name: "commit".to_owned(), size: 14 }
                    span { class: "label", "Commits" }
                    span { class: "count", "{detail.commits.len()}" }
                }
                button {
                    r#type: "button",
                    class: if active_tab() == "issues" { "on" } else { "" },
                    onclick: move |_| active_tab.set("issues".to_owned()),
                    Icon { name: "issue".to_owned(), size: 14 }
                    span { class: "label", "Issues" }
                    span { class: "count", "{detail.issues.len()}" }
                }
                button {
                    r#type: "button",
                    class: if active_tab() == "patches" { "on" } else { "" },
                    onclick: move |_| active_tab.set("patches".to_owned()),
                    Icon { name: "pr".to_owned(), size: 14 }
                    span { class: "label", "Patches" }
                    span { class: "count", "{detail.patches.len()}" }
                }
                button {
                    r#type: "button",
                    class: if active_tab() == "peers" { "on" } else { "" },
                    onclick: move |_| active_tab.set("peers".to_owned()),
                    Icon { name: "server".to_owned(), size: 14 }
                    span { class: "label", "Peers & Delegates" }
                    span { class: "count", "{detail.remotes.len()}" }
                }
            }
        }

        if show_clone() {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "Clone {detail.name}" }
                    button { r#type: "button", class: "gbtn sm ghost", onclick: move |_| show_clone.set(false), "Close" }
                }
                div { class: "gbox-body stack",
                    div { class: "inline-actions", style: "justify-content:space-between;gap:8px",
                        span { class: "mute", "Radicle CLI" }
                        code { "{rad_clone_cmd}" }
                        CopyButton { text: rad_clone_cmd.clone(), title: "Copy rad clone".to_owned() }
                    }
                    div { class: "inline-actions", style: "justify-content:space-between;gap:8px",
                        span { class: "mute", "Clone via this seed" }
                        code { "{rad_seed_cmd}" }
                        CopyButton { text: rad_seed_cmd.clone(), title: "Copy rad seed clone".to_owned() }
                    }
                    div { class: "inline-actions", style: "justify-content:space-between;gap:8px",
                        span { class: "mute", "Read-only Git HTTPS" }
                        code { "{git_clone_cmd}" }
                        CopyButton { text: git_clone_cmd.clone(), title: "Copy git clone".to_owned() }
                    }
                }
            }
        }

        if show_import() && is_admin {
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head", span { "Import into Veco" } }
                div { class: "gbox-body",
                    div { class: "fields",
                        label { "target path" }
                        input {
                            placeholder: "owner/repo",
                            value: "{import_path}",
                            oninput: move |e| import_path.set(e.value()),
                        }
                        label { "private" }
                        input {
                            r#type: "checkbox",
                            checked: import_private(),
                            onchange: move |_| import_private.set(!import_private()),
                        }
                    }
                    div { class: "actions", style: "margin-top:8px",
                        {
                            let c = transport.clone();
                            let r = detail.rid.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm primary",
                                    onclick: move |_| {
                                        let target = import_path().trim().to_owned();
                                        if target.is_empty() {
                                            on_flash.call(Flash::error("Target path is required"));
                                            return;
                                        }
                                        let client = c.clone();
                                        let rid_c = r.clone();
                                        let priv_flag = import_private();
                                        let rev_now = selected_rev();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.radicle_import_external(&client, &rid_c, RadicleImportExternalReq { target_path: target, private: priv_flag }).await {
                                                Ok(res) => {
                                                    show_import.set(false);
                                                    let _ = st.load_radicle_external_repo(&client, &rid_c, rev_now.as_deref()).await;
                                                    on_flash.call(Flash::success(res.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            let mut w = store.write();
                                            w.radicle_external_repo = st.radicle_external_repo;
                                            w.radicle_node = st.radicle_node;
                                            w.overview = st.overview;
                                        });
                                    },
                                    "Import Repository"
                                }
                            }
                        }
                    }
                }
            }
        }

        // Peer / Remote Namespace Switcher
        div { class: "toolbar", style: "margin-bottom:var(--s3);display:flex;gap:8px;align-items:center;flex-wrap:wrap",
            span { class: "mute", "Peer / Branch:" }
            select {
                value: "{selected_rev().unwrap_or_default()}",
                onchange: move |e| {
                    let v = e.value();
                    selected_rev.set(if v.is_empty() { None } else { Some(v) });
                },
                option { value: "", "Canonical ({detail.default_branch})" }
                for rem in &detail.remotes {
                    for (branch, oid) in &rem.heads {
                        {
                            let who = rem.alias.as_deref().unwrap_or(&rem.id);
                            let short_who = if rem.alias.is_some() { who.to_owned() } else { short_did(who) };
                            let role = if rem.delegate { "delegate" } else { "peer" };
                            rsx! {
                                option { value: "{oid}", "{short_who} ({role}) / {branch}" }
                            }
                        }
                    }
                }
            }
            if selected_rev().is_none() {
                Badge { label: "Canonical".to_owned(), tone: StatusTone::Ok }
            } else {
                Badge { label: "Peer ref".to_owned(), tone: StatusTone::None }
            }
            if let Some(ref h) = detail.head {
                code { class: "mute", title: "{h}", "HEAD {h.chars().take(7).collect::<String>()}" }
            }
        }

        if active_tab() == "code" {
            if let Some(blob) = active_blob() {
                div { class: "gbox", style: "margin-bottom:var(--s4)",
                    div { class: "gbox-head",
                        div { class: "inline-actions", style: "gap:8px",
                            button {
                                r#type: "button",
                                class: "gbtn sm ghost",
                                onclick: move |_| active_blob.set(None),
                                "← Tree"
                            }
                            code { "{blob.path}" }
                        }
                        span { class: "mute", "{blob.size} bytes" }
                    }
                    div { class: "gbox-body", style: "padding:0",
                        if blob.binary {
                            div { class: "empty", style: "padding:var(--s5)", "Binary file ({blob.size} bytes)" }
                        } else {
                            {
                                let lang = detect_language(&blob.path);
                                let lines: Vec<&str> = blob.content.lines().collect();
                                rsx! {
                                    div { class: "code-wrap",
                                        table { class: "code-table",
                                            tbody {
                                                for (i, line) in lines.iter().enumerate() {
                                                    {
                                                        let ln = i + 1;
                                                        let hl = highlight_line(line, lang);
                                                        rsx! {
                                                            tr {
                                                                td { class: "ln", "{ln}" }
                                                                td { class: "lc", dangerous_inner_html: "{hl}" }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                div { class: "gbox", style: "margin-bottom:var(--s4)",
                    div { class: "gbox-head",
                        div { class: "inline-actions", style: "gap:8px",
                            if !current_dir().is_empty() {
                                {
                                    let c = transport.clone();
                                    let r = detail.rid.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "gbtn sm ghost",
                                            onclick: move |_| {
                                                let parent = current_dir()
                                                    .rsplit_once('/')
                                                    .map(|(p, _)| p.to_owned())
                                                    .unwrap_or_default();
                                                let client = c.clone();
                                                let rid_c = r.clone();
                                                let rev_c = selected_rev();
                                                spawn(async move {
                                                    let st = store.read().clone();
                                                    match st.load_radicle_external_tree(&client, &rid_c, rev_c.as_deref(), &parent).await {
                                                        Ok(entries) => {
                                                            current_dir.set(parent);
                                                            sub_tree.set(Some(entries));
                                                        }
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                });
                                            },
                                            "← Up"
                                        }
                                    }
                                }
                            }
                            span {
                                if current_dir().is_empty() { "Files" } else { "{current_dir()}" }
                            }
                        }
                        span { class: "mute", "{visible_tree.len()} entries" }
                    }
                    if visible_tree.is_empty() {
                        div { class: "gbox-body empty", "No files available in this revision." }
                    } else {
                        for entry in visible_tree {
                            {
                                let is_dir = entry.kind == "dir" || entry.kind == "tree";
                                let epath = entry.path.clone();
                                let c = transport.clone();
                                let r = detail.rid.clone();
                                rsx! {
                                    div { class: "gbox-row",
                                        a {
                                            class: "row-link inline-actions",
                                            style: "gap:8px",
                                            href: "#",
                                            onclick: move |ev| {
                                                ev.prevent_default();
                                                let client = c.clone();
                                                let rid_c = r.clone();
                                                let target = epath.clone();
                                                let rev_c = selected_rev();
                                                spawn(async move {
                                                    let st = store.read().clone();
                                                    if is_dir {
                                                        match st.load_radicle_external_tree(&client, &rid_c, rev_c.as_deref(), &target).await {
                                                            Ok(entries) => {
                                                                current_dir.set(target);
                                                                sub_tree.set(Some(entries));
                                                            }
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    } else {
                                                        match st.load_radicle_external_blob(&client, &rid_c, rev_c.as_deref(), &target).await {
                                                            Ok(b) => active_blob.set(Some(b)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                    }
                                                });
                                            },
                                            {file_icon(&entry.name, is_dir)}
                                            span { "{entry.name}" }
                                        }
                                        span { class: "mute", "{entry.kind}" }
                                    }
                                }
                            }
                        }
                    }
                }

                if let (Some(rpath), Some(rcontent)) = (&detail.readme_path, &detail.readme_content) {
                    section { class: "readme-box gbox", aria_label: "Repository README",
                        div { class: "readme-head",
                            span { class: "inline-actions", style: "gap:6px;padding:var(--s2) var(--s3)",
                                Icon { name: "book".to_owned(), size: 15 }
                                strong { "{rpath}" }
                            }
                        }
                        if let Some(ref html) = detail.readme_html {
                            article {
                                class: "readme-body prose",
                                onmounted: move |_| halo_plugin::kit::document_mounted(),
                                dangerous_inner_html: "{html}"
                            }
                        } else {
                            pre { class: "readme-body", style: "white-space:pre-wrap;margin:0", "{rcontent}" }
                        }
                    }
                }
            }
        } else if active_tab() == "commits" {
            div { class: "gbox",
                div { class: "gbox-head", span { "Commits ({detail.commits.len()})" } }
                if detail.commits.is_empty() {
                    div { class: "gbox-body empty", "No commits found." }
                } else {
                    for c in &detail.commits {
                        div { class: "gbox-row",
                            div {
                                b { "{c.subject}" }
                                div { class: "mute", style: "font-size:var(--site-font-tiny)", "{c.author_name} · {rel_time(&c.committed_at)}" }
                            }
                            code { title: "{c.oid}", "{c.short_oid}" }
                        }
                    }
                }
            }
        } else if active_tab() == "issues" {
            div { class: "gbox",
                div { class: "gbox-head", span { "Heartwood Issues ({detail.issues.len()})" } }
                if detail.issues.is_empty() {
                    EmptyState {
                        icon: "issue",
                        title: "No Heartwood issues",
                        hint: "This repository has no signed xyz.radicle.issue COBs yet.",
                    }
                } else {
                    for iss in &detail.issues {
                        div { class: "gbox-row", style: "flex-direction:column;align-items:stretch;gap:6px",
                            div { class: "inline-actions", style: "justify-content:space-between",
                                div { class: "inline-actions", style: "gap:8px",
                                    Badge {
                                        label: iss.state.clone(),
                                        tone: if iss.state == "open" { StatusTone::Ok } else { StatusTone::None },
                                    }
                                    strong { "{iss.title}" }
                                    for l in &iss.labels {
                                        Badge { label: l.clone(), tone: StatusTone::None }
                                    }
                                }
                                code { class: "mute", "{iss.id.chars().take(7).collect::<String>()}" }
                            }
                            div { class: "inline-actions", style: "gap:8px",
                                RadicleDidBadge {
                                    did_or_nid: iss.author.clone(),
                                    users: users.clone(),
                                    on_flash: Some(on_flash),
                                }
                                span { class: "mute", "{iss.comments_count} comment(s)" }
                            }
                            if !iss.description.is_empty() {
                                p { class: "mute", style: "margin:0;white-space:pre-wrap", "{iss.description}" }
                            }
                            if !iss.comments.is_empty() {
                                div { class: "stack", style: "padding-left:14px;border-left:2px solid var(--line);gap:6px;margin-top:4px",
                                    for cm in &iss.comments {
                                        div {
                                            div { class: "inline-actions", style: "gap:6px",
                                                RadicleDidBadge {
                                                    did_or_nid: cm.author.clone(),
                                                    users: users.clone(),
                                                    on_flash: Some(on_flash),
                                                }
                                                span { class: "mute", style: "font-size:var(--site-font-tiny)",
                                                    "{rel_time(&halo_core::format::epoch_to_iso(cm.timestamp as i64))}"
                                                }
                                            }
                                            p { style: "margin:4px 0 0;white-space:pre-wrap", "{cm.body}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if active_tab() == "patches" {
            div { class: "gbox",
                div { class: "gbox-head", span { "Heartwood Patches ({detail.patches.len()})" } }
                if detail.patches.is_empty() {
                    EmptyState {
                        icon: "pr",
                        title: "No Heartwood patches",
                        hint: "This repository has no signed xyz.radicle.patch COBs yet.",
                    }
                } else {
                    for p in &detail.patches {
                        div { class: "gbox-row", style: "flex-direction:column;align-items:stretch;gap:6px",
                            div { class: "inline-actions", style: "justify-content:space-between",
                                div { class: "inline-actions", style: "gap:8px",
                                    Badge {
                                        label: p.state.clone(),
                                        tone: match p.state.as_str() {
                                            "open" => StatusTone::Ok,
                                            "merged" => StatusTone::Ok,
                                            "archived" => StatusTone::Warn,
                                            _ => StatusTone::None,
                                        },
                                    }
                                    strong { "{p.title}" }
                                    for l in &p.labels {
                                        Badge { label: l.clone(), tone: StatusTone::None }
                                    }
                                }
                                code { class: "mute", "{p.id.chars().take(7).collect::<String>()}" }
                            }
                            div { class: "inline-actions", style: "gap:10px",
                                RadicleDidBadge {
                                    did_or_nid: p.author.clone(),
                                    users: users.clone(),
                                    on_flash: Some(on_flash),
                                }
                                span { class: "mute", "{p.revisions_count} rev(s) · {p.merges_count} merge(s)" }
                            }
                            if !p.description.is_empty() {
                                p { class: "mute", style: "margin:0;white-space:pre-wrap", "{p.description}" }
                            }
                            if !p.revisions.is_empty() {
                                for rev in &p.revisions {
                                    div { class: "mute", style: "font-size:var(--site-font-tiny);padding-left:12px",
                                        code { "{rev.id.chars().take(7).collect::<String>()}" }
                                        " ({rev.base.chars().take(7).collect::<String>()} → {rev.oid.chars().take(7).collect::<String>()})"
                                        for rv in &rev.reviews {
                                            div { class: "inline-actions", style: "gap:6px;margin-top:3px;padding-left:8px;flex-wrap:wrap",
                                                Badge {
                                                    label: if rv.verdict.is_empty() { "comment".to_owned() } else { rv.verdict.clone() },
                                                    tone: if rv.verdict == "accept" { StatusTone::Ok } else if rv.verdict == "reject" { StatusTone::Fail } else { StatusTone::None },
                                                }
                                                if !rv.author.is_empty() {
                                                    code { title: "{rv.author}", "{short_did(&rv.author)}" }
                                                }
                                                if !rv.summary.is_empty() {
                                                    span { "{rv.summary}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            // Peers, Delegates & Seeds tab
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head",
                    span { "Delegates ({detail.delegates.len()}) · Quorum {detail.threshold} of {detail.delegates.len().max(1)}" }
                }
                for d in &detail.delegates {
                    div { class: "gbox-row",
                        RadicleDidBadge {
                            did_or_nid: d.clone(),
                            is_delegate: true,
                            users: users.clone(),
                            on_open_user: Some(EventHandler::new(move |u| {
                                page.set(VecoPage::User {
                                    username: u,
                                    folder: None,
                                })
                            })),
                            on_flash: Some(on_flash),
                        }
                    }
                }
            }
            div { class: "gbox", style: "margin-bottom:var(--s4)",
                div { class: "gbox-head", span { "Tracked Peer Namespaces ({detail.remotes.len()})" } }
                if detail.remotes.is_empty() {
                    div { class: "gbox-body empty", "No tracked peer namespaces." }
                } else {
                    for rem in &detail.remotes {
                        div { class: "gbox-row",
                            RadicleDidBadge {
                                did_or_nid: rem.did.clone(),
                                alias: rem.alias.clone(),
                                is_delegate: rem.delegate,
                                users: users.clone(),
                                on_flash: Some(on_flash),
                            }
                            span { class: "mute", "{rem.heads.len()} branch(es)" }
                        }
                    }
                }
            }
            div { class: "gbox",
                div { class: "gbox-head", span { "Known Seeds ({detail.seeds.len()})" } }
                if detail.seeds.is_empty() {
                    div { class: "gbox-body empty", "No seed sync telemetry available yet." }
                } else {
                    table {
                        thead { tr { th { "Seed" } th { "Status" } th { "Sync" } th { "Addresses" } } }
                        tbody {
                            for s in &detail.seeds {
                                tr {
                                    td {
                                        RadicleDidBadge {
                                            did_or_nid: s.nid.clone(),
                                            alias: s.alias.clone(),
                                            users: users.clone(),
                                            on_flash: Some(on_flash),
                                        }
                                    }
                                    td {
                                        Badge {
                                            label: if s.connected { "connected".to_owned() } else { "offline".to_owned() },
                                            tone: if s.connected { StatusTone::Ok } else { StatusTone::None },
                                        }
                                    }
                                    td {
                                        Badge {
                                            label: s.sync_status.clone(),
                                            tone: if s.sync_status == "synced" { StatusTone::Ok } else if s.sync_status == "out_of_sync" { StatusTone::Warn } else { StatusTone::None },
                                        }
                                    }
                                    td { code { "{s.addrs.join(\", \")}" } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Open an external Radicle repository page in a new browser tab.
#[cfg(target_arch = "wasm32")]
pub fn open_external_radicle_repo(seed_host: &str, rid: &str) {
    let url = external_radicle_repo_url(seed_host, rid);
    if let Some(w) = web_sys::window() {
        let _ = w.open_with_url_and_target(&url, "_blank");
    }
}

/// Non-wasm stub for opening an external Radicle repository page.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_external_radicle_repo(_seed_host: &str, _rid: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radicle_viewer_defaults_to_external_seed_explorer() {
        assert_eq!(RadicleViewerMode::default(), RadicleViewerMode::External);
        let prefs = RadicleViewerPrefs::default();
        assert_eq!(prefs.mode, RadicleViewerMode::External);
        assert_eq!(prefs.seed_host, DEFAULT_RADICLE_SEED_HOST);
    }

    #[test]
    fn external_radicle_repo_url_handles_hosts_and_custom_urls() {
        let rid = "rad:z35PGzifEZMhUEw4s3RBzsk33kNXk";
        assert_eq!(
            external_radicle_repo_url("", rid),
            format!("https://app.radicle.xyz/nodes/{DEFAULT_RADICLE_SEED_HOST}/{rid}")
        );
        assert_eq!(
            external_radicle_repo_url("seed.radicle.garden", rid),
            format!("https://app.radicle.xyz/nodes/seed.radicle.garden/{rid}")
        );
        assert_eq!(
            external_radicle_repo_url("https://app.radicle.xyz/nodes/rosa.radicle.network/", rid),
            format!("https://app.radicle.xyz/nodes/rosa.radicle.network/{rid}")
        );
    }
}
