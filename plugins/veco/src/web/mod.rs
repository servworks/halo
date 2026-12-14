//! Dioxus web plugin for `veco` (Git, Radicle & Forge) matching original `services/apps/veco` views.

mod code;
mod collab;
mod explore;
mod settings;

use crate::highlight::{detect_language, highlight_line};
use crate::protocol::{GitRepoSummary, MirrorLink, RepoTab};
use crate::state::VecoStore;
use dioxus::prelude::*;
use halo_core::format::format_ago_iso;
use halo_plugin::{
    kit::{Badge, Icon, page_now_secs},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo, StatusTone, routes::encode_repo_id};

#[derive(Debug, Clone, Copy, Default)]
pub struct VecoWebPlugin;

impl HaloWebPlugin for VecoWebPlugin {
    fn id(&self) -> &'static str {
        "veco"
    }

    fn manifest(&self) -> PluginManifest {
        crate::manifest()
    }

    fn nav_tabs(&self) -> Vec<(String, String)> {
        crate::manifest()
            .nav
            .into_iter()
            .map(|n| (n.id, n.label))
            .collect()
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        let signed_in = session
            .and_then(|s| s.identity.user.as_deref())
            .is_some_and(|u| !u.is_empty());
        if signed_in {
            self.nav_tabs()
        } else {
            vec![("explore".to_owned(), "Explore".to_owned())]
        }
    }

    fn create_tabs(&self) -> Vec<(String, String, String)> {
        vec![
            (
                "new-repo".to_owned(),
                "New Repository".to_owned(),
                "repo".to_owned(),
            ),
            (
                "new-org".to_owned(),
                "New Organization".to_owned(),
                "org".to_owned(),
            ),
        ]
    }

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        let mut items = vec![
            ("stars".to_owned(), "Your Starred".to_owned()),
            ("settings".to_owned(), "Settings".to_owned()),
            ("mirrors".to_owned(), "Mirrors".to_owned()),
            ("radicle".to_owned(), "Radicle".to_owned()),
            ("search".to_owned(), "Code Search".to_owned()),
        ];
        if is_admin {
            items.push(("admin".to_owned(), "Site Administration".to_owned()));
        }
        items
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let current_user = host
            .session
            .as_ref()
            .and_then(|s| s.identity.user.clone())
            .filter(|u| !u.is_empty());
        let signed_in = current_user.is_some();
        let is_admin = host.session.as_ref().is_some_and(|s| s.is_admin);
        rsx! {
            VecoView {
                transport: host.transport,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                signed_in,
                is_admin,
                current_user,
                on_flash,
            }
        }
    }
}

/// Active non-repo sub-page (e.g., viewing a specific org or user profile).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum VecoPage {
    #[default]
    Root,
    Org(String),
    OrgSettings(String),
    User(String),
    MirrorsHub,
    RadicleHub,
}

#[component]
pub fn VecoView(
    transport: BrowserTransport,
    active_tab: ReadSignal<String>,
    nav_seq: ReadSignal<u64>,
    signed_in: bool,
    is_admin: bool,
    current_user: Option<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(VecoStore::default);
    let mut loaded = use_signal(|| false);
    let mut last_nav_seq = use_signal(|| *nav_seq.peek());
    let mut page = use_signal(VecoPage::default);
    let mut active_settings_sub = use_signal(|| "options".to_owned());

    // Clicking any top header tab exits the current repository or org detail view
    use_effect(move || {
        let seq = nav_seq();
        if last_nav_seq() != seq {
            last_nav_seq.set(seq);
            let mut st = store.write();
            st.active_repo = None;
            st.blob = None;
            st.blame = None;
            st.active_commit = None;
            st.active_issue_num = None;
            st.active_patch_num = None;
            page.set(VecoPage::Root);
        }
    });

    // Keep repository settings subtab synchronized with RepoTab::Mirrors / RepoTab::Radicle
    use_effect(move || {
        let tab = store.read().active_tab;
        if tab == RepoTab::Mirrors && active_settings_sub.peek().as_str() != "mirrors" {
            active_settings_sub.set("mirrors".to_owned());
        } else if tab == RepoTab::Radicle && active_settings_sub.peek().as_str() != "radicle" {
            active_settings_sub.set("radicle".to_owned());
        }
    });

    let t_init = transport.clone();
    use_effect(move || {
        if !loaded() {
            loaded.set(true);
            let c = t_init.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_overview(&c).await;
                store.set(st);
            });
        }
    });

    let current = store.read().clone();
    let cur_tab_str = active_tab();

    // Active repository workspace view (.band.repo-band + repo tabs + inner view)
    if let Some(active) = current.active_repo.clone() {
        return rsx! {
            RepoShell {
                repo: active.clone(),
                active_tab: current.active_tab,
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
            match current.active_tab {
                RepoTab::Code
                | RepoTab::Commits
                | RepoTab::Branches
                | RepoTab::Tags
                | RepoTab::Compare
                | RepoTab::Search
                | RepoTab::Activity => rsx! {
                    code::RepoCodeSection {
                        repo: active,
                        signed_in,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
                RepoTab::Issues | RepoTab::Patches | RepoTab::Releases | RepoTab::Wiki => rsx! {
                    collab::RepoCollabSection {
                        repo: active,
                        signed_in,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
                RepoTab::Mirrors | RepoTab::Radicle | RepoTab::Settings => rsx! {
                    settings::RepoSettingsSection {
                        repo: active,
                        active_sub: active_settings_sub,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
            }
        };
    }

    // Account menu & top-level special tabs
    if cur_tab_str == "settings" || cur_tab_str == "tokens" || cur_tab_str == "trash" {
        let init_sub = match cur_tab_str.as_str() {
            "tokens" => "tokens",
            "trash" => "trash",
            _ => "profile",
        };
        return rsx! {
            settings::UserSettingsPage {
                initial_sub: init_sub.to_owned(),
                current_user: current_user.clone(),
                is_admin,
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if cur_tab_str == "admin" || cur_tab_str == "ops" {
        return rsx! {
            settings::SiteAdminPage {
                is_admin,
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if cur_tab_str == "search" {
        return rsx! {
            explore::GlobalSearchPage {
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if cur_tab_str == "mirrors" || page() == VecoPage::MirrorsHub {
        return rsx! {
            explore::MirrorsHubPage {
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
        };
    }

    if cur_tab_str == "radicle" || page() == VecoPage::RadicleHub {
        return rsx! {
            explore::RadicleHubPage {
                signed_in,
                transport: transport.clone(),
                store,
                page,
            }
        };
    }

    // Secondary navigated pages (Org detail / Org settings / User profile)
    if let VecoPage::OrgSettings(org_name) = page() {
        return rsx! {
            settings::OrgSettingsPage {
                org_name,
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
        };
    }

    if let VecoPage::Org(org_name) = page() {
        return rsx! {
            explore::OrgDetailPage {
                org_name,
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
        };
    }

    if let VecoPage::User(username) = page() {
        return rsx! {
            explore::ProfilePage {
                username,
                initial_sub: "repos".to_owned(),
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
        };
    }

    if cur_tab_str == "issues" || cur_tab_str == "patches" {
        return rsx! {
            explore::GlobalWorkPage {
                is_issues: cur_tab_str == "issues",
                transport: transport.clone(),
                store,
            }
        };
    }

    if (cur_tab_str == "profile" || cur_tab_str == "stars") && signed_in {
        let uname = current_user.clone().unwrap_or_default();
        return rsx! {
            explore::ProfilePage {
                username: uname,
                initial_sub: if cur_tab_str == "stars" { "stars".to_owned() } else { "repos".to_owned() },
                signed_in,
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
        };
    }

    let initial_explore_sub = if cur_tab_str == "new-org" {
        "orgs"
    } else {
        "repos"
    };
    let auto_open_new = cur_tab_str == "new-repo" || cur_tab_str == "new-org";

    rsx! {
        explore::ExplorePage {
            initial_sub: initial_explore_sub.to_owned(),
            auto_open_new,
            signed_in,
            current_user,
            transport,
            store,
            page,
            on_flash,
        }
    }
}

// ---------------------------------------------------------------------------
// Repo Shell Header (.band.repo-band) matching layout.ts repoShell()
// ---------------------------------------------------------------------------

#[component]
fn RepoShell(
    repo: GitRepoSummary,
    active_tab: RepoTab,
    signed_in: bool,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let owner_segs: Vec<String> = repo
        .owner
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let mirror_warn = repo
        .mirrors
        .iter()
        .any(|m| matches!(m.status.as_str(), "diverged" | "unreachable" | "hostkey"));
    let is_code_family = matches!(
        active_tab,
        RepoTab::Code | RepoTab::Commits | RepoTab::Branches | RepoTab::Compare | RepoTab::Search
    );
    let is_release_family = matches!(active_tab, RepoTab::Releases | RepoTab::Tags);
    let is_settings_family = matches!(
        active_tab,
        RepoTab::Settings | RepoTab::Mirrors | RepoTab::Radicle
    );
    let show_labels = repo.private
        || repo.archived
        || (repo.radicle_published && repo.radicle_rid.is_some())
        || !repo.mirrors.is_empty();

    let r_watch = repo.full_name.clone();
    let r_star = repo.full_name.clone();
    let r_fork = repo.full_name.clone();
    let cur_watching = repo.watching;
    let cur_starred = repo.starred;

    rsx! {
        div { class: "band repo-band",
            div { class: "repo-title-row",
                div { class: "repo-title-main",
                    div { class: "repo-title-name",
                        Icon { name: if repo.private { "lock".to_owned() } else { "repo".to_owned() }, size: 18 }
                        for (idx, seg) in owner_segs.iter().enumerate() {
                            {
                                let seg_click = seg.clone();
                                rsx! {
                                    a {
                                        class: "repo-owner",
                                        href: "#",
                                        onclick: move |e| {
                                            e.prevent_default();
                                            store.write().active_repo = None;
                                            if idx == 0 {
                                                let is_org = store
                                                    .read()
                                                    .overview
                                                    .data()
                                                    .is_some_and(|o| o.orgs.iter().any(|org| org.name.eq_ignore_ascii_case(&seg_click)));
                                                if is_org {
                                                    page.set(VecoPage::Org(seg_click.clone()));
                                                } else {
                                                    page.set(VecoPage::User(seg_click.clone()));
                                                }
                                            }
                                        },
                                        "{seg}"
                                    }
                                    span { class: "repo-sep", aria_hidden: "true", "/" }
                                }
                            }
                        }
                        a {
                            class: "repo-name",
                            href: "#",
                            onclick: move |e| {
                                e.prevent_default();
                                let c = transport.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    st.active_tab = RepoTab::Code;
                                    st.blob = None;
                                    st.blame = None;
                                    st.active_commit = None;
                                    st.load_active_tab(&c).await;
                                    store.set(st);
                                });
                            },
                            "{repo.name}"
                        }
                    }
                    if show_labels {
                        div { id: "repo-title-labels",
                            if repo.private {
                                span { class: "repo-label-pill private", "Private" }
                            }
                            if repo.archived {
                                span { class: "repo-label-pill archived", "Archived" }
                            }
                            if repo.radicle_published && let Some(rid) = &repo.radicle_rid {
                                a {
                                    class: "title-link",
                                    href: "https://app.radicle.xyz/nodes/seed.radicle.garden/{rid}",
                                    target: "_blank",
                                    rel: "noopener",
                                    title: "On Radicle: {rid}",
                                    Icon { name: "radicle".to_owned(), size: 14 }
                                    span { "Radicle" }
                                }
                            }
                            for m in &repo.mirrors {
                                if let Some((host, href)) = mirror_web_target(&m.url) {
                                    a {
                                        class: "title-link",
                                        href: "{href}",
                                        target: "_blank",
                                        rel: "noopener",
                                        title: "Mirrored ({m.mode}): {m.url}",
                                        Icon { name: "mirror".to_owned(), size: 13 }
                                        span { "{host}" }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "repo-actions",
                    a {
                        class: "repo-rss-btn",
                        href: "{rss_href(&repo.full_name, None)}",
                        target: "_blank",
                        rel: "noopener",
                        title: "RSS feed",
                        Icon { name: "rss".to_owned(), size: 15 }
                    }
                    div { class: "split-btn",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if cur_watching { "split-btn-act on" } else { "split-btn-act" },
                                    disabled: !signed_in,
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let rn = r_watch.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.toggle_watch(&client, &rn, !cur_watching).await {
                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "eye".to_owned(), size: 14 }
                                    span { if cur_watching { "Unwatch" } else { "Watch" } }
                                }
                            }
                        }
                        span { class: "split-btn-count", "{repo.watchers}" }
                    }
                    div { class: "split-btn",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: if cur_starred { "split-btn-act on is-starred" } else { "split-btn-act" },
                                    disabled: !signed_in,
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let rn = r_star.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.toggle_star(&client, &rn, !cur_starred).await {
                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: if cur_starred { "star-fill".to_owned() } else { "star".to_owned() }, size: 14 }
                                    span { if cur_starred { "Unstar" } else { "Star" } }
                                }
                            }
                        }
                        span { class: "split-btn-count", "{repo.stars}" }
                    }
                    div { class: "split-btn",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "split-btn-act",
                                    disabled: !signed_in,
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let rn = r_fork.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.fork_repo(&client, &rn).await {
                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "fork".to_owned(), size: 14 }
                                    span { "Fork" }
                                }
                            }
                        }
                        span { class: "split-btn-count", "{repo.forks}" }
                    }
                }
            }

            nav { class: "tabs", aria_label: "Repository navigation",
                {repo_tab_btn("Code", "code", RepoTab::Code, is_code_family, None, "", transport.clone(), store)}
                {repo_tab_btn(
                    "Issues",
                    "issue",
                    RepoTab::Issues,
                    active_tab == RepoTab::Issues,
                    (repo.issues_count > 0).then(|| repo.issues_count.to_string()),
                    "",
                    transport.clone(),
                    store,
                )}
                {repo_tab_btn(
                    "Patches",
                    "pr",
                    RepoTab::Patches,
                    active_tab == RepoTab::Patches,
                    (repo.patches_count > 0).then(|| repo.patches_count.to_string()),
                    "",
                    transport.clone(),
                    store,
                )}
                {repo_tab_btn(
                    "Releases",
                    "tag",
                    RepoTab::Releases,
                    is_release_family,
                    (repo.releases_count > 0).then(|| repo.releases_count.to_string()),
                    "",
                    transport.clone(),
                    store,
                )}
                {repo_tab_btn("Wiki", "book", RepoTab::Wiki, active_tab == RepoTab::Wiki, None, "", transport.clone(), store)}
                {repo_tab_btn("Activity", "activity", RepoTab::Activity, active_tab == RepoTab::Activity, None, "", transport.clone(), store)}
                if signed_in {
                    {repo_tab_btn(
                        "Settings",
                        "settings",
                        RepoTab::Settings,
                        is_settings_family,
                        mirror_warn.then(|| "!".to_owned()),
                        if mirror_warn { "warn" } else { "" },
                        transport.clone(),
                        store,
                    )}
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn repo_tab_btn(
    label: &str,
    icon: &str,
    tab: RepoTab,
    is_on: bool,
    count: Option<String>,
    count_state: &str,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
) -> Element {
    let cls = if is_on { "on" } else { "" };
    let cnt_cls = if count_state.is_empty() {
        "count".to_owned()
    } else {
        format!("count {count_state}")
    };
    rsx! {
        button {
            r#type: "button",
            class: "{cls}",
            onclick: move |_| {
                let c = transport.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.active_tab = tab;
                    st.blob = None;
                    st.blame = None;
                    st.active_commit = None;
                    st.active_issue_num = None;
                    st.active_patch_num = None;
                    st.load_active_tab(&c).await;
                    store.set(st);
                });
            },
            Icon { name: icon.to_owned(), size: 15 }
            span { class: "label", "{label}" }
            if let Some(n) = count {
                span { class: "{cnt_cls}", "{n}" }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Shared Formatting, File-Type Icons & Diff Renderers (layout.ts parity)
// ---------------------------------------------------------------------------

pub fn fmt_when(iso: &str) -> String {
    if iso.len() >= 16 {
        iso[..16].replace('T', " ")
    } else if !iso.is_empty() {
        iso.to_owned()
    } else {
        "—".to_owned()
    }
}

pub fn rel_time(iso: &str) -> String {
    if iso.is_empty() {
        return "—".to_owned();
    }
    format_ago_iso(iso, page_now_secs())
}

pub fn root_owner_of(owner: &str) -> &str {
    owner.trim_matches('/').split('/').next().unwrap_or("")
}

pub fn folder_subpath_of(owner: &str) -> &str {
    let trimmed = owner.trim_matches('/');
    trimmed.split_once('/').map(|(_, rest)| rest).unwrap_or("")
}

pub fn short_did(did: &str) -> String {
    let raw = did.strip_prefix("did:key:").unwrap_or(did);
    if raw.len() <= 14 {
        raw.to_owned()
    } else {
        format!("{}…{}", &raw[..8], &raw[raw.len() - 4..])
    }
}

pub fn short_rid(rid: &str) -> String {
    let raw = rid.strip_prefix("rad:").unwrap_or(rid);
    if raw.len() <= 14 {
        format!("rad:{raw}")
    } else {
        format!("rad:{}…{}", &raw[..6], &raw[raw.len() - 4..])
    }
}

pub fn mirror_web_target(url: &str) -> Option<(String, String)> {
    let clean = url.trim().trim_end_matches(".git");
    if let Some(rest) = clean.strip_prefix("https://") {
        let host = rest.split('/').next()?.to_owned();
        return Some((host, format!("https://{rest}")));
    }
    if let Some(rest) = clean.strip_prefix("git@")
        && let Some((host, path)) = rest.split_once(':')
    {
        return Some((host.to_owned(), format!("https://{host}/{path}")));
    }
    None
}

pub fn archive_href(repo: &str, git_ref: &str, format: &str) -> String {
    format!(
        "/bff/v1/veco/repo/{}/archive?ref={}&format={}",
        encode_repo_id(repo),
        halo_protocol::routes::encode_segment(git_ref),
        format
    )
}

pub fn raw_href(repo: &str, git_ref: &str, path: &str, download: bool) -> String {
    let mut url = format!(
        "/bff/v1/veco/repo/{}/raw?ref={}&path={}",
        encode_repo_id(repo),
        halo_protocol::routes::encode_segment(git_ref),
        halo_protocol::routes::encode_segment(path),
    );
    if download {
        url.push_str("&download=true");
    }
    url
}

pub fn rss_href(repo: &str, git_ref: Option<&str>) -> String {
    let mut url = format!("/bff/v1/veco/repo/{}/rss", encode_repo_id(repo));
    if let Some(r) = git_ref
        && !r.is_empty()
    {
        url.push_str("?ref=");
        url.push_str(&halo_protocol::routes::encode_segment(r));
    }
    url
}

pub fn mini_avatar(author: &str) -> Element {
    let ch = author
        .chars()
        .next()
        .unwrap_or('?')
        .to_ascii_uppercase()
        .to_string();
    rsx! { span { class: "mini-avatar", aria_hidden: "true", "{ch}" } }
}

pub fn mirror_badge(m: &MirrorLink) -> Element {
    let arrow = match m.mode.as_str() {
        "push" => "↗",
        "pull" => "↙",
        _ => "↔",
    };
    let tone = match m.status.as_str() {
        "ok" | "synced" => StatusTone::Ok,
        "diverged" | "ahead" => StatusTone::Warn,
        "unreachable" | "hostkey" | "error" => StatusTone::Fail,
        _ => StatusTone::None,
    };
    let label = if m.status.is_empty() || m.status == "ok" {
        format!("{arrow} {}", m.mode)
    } else {
        format!("{arrow} {} · {}", m.mode, m.status)
    };
    rsx! { Badge { label, tone } }
}

/// Colored file-type or filled directory SVG icon matching `fileIcon()` in `layout.ts`.
pub fn file_icon(name: &str, is_dir: bool) -> Element {
    if is_dir {
        return rsx! {
            svg {
                view_box: "0 0 24 24",
                width: "16",
                height: "16",
                class: "fi fi-dir",
                fill: "currentColor",
                path { d: "M3 6.5A2.5 2.5 0 0 1 5.5 4H10l2 2h6.5A2.5 2.5 0 0 1 21 8.5v9A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5z" }
            }
        };
    }
    let base = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    let (cls, icon) = if base.ends_with(".rs") {
        ("fi fi-rs", "code")
    } else if base.ends_with(".nix") {
        ("fi fi-nix", "snow")
    } else if base.ends_with(".lua") {
        ("fi fi-lua", "code")
    } else if base.ends_with(".lock") {
        ("fi fi-lock", "lock")
    } else if base.ends_with(".toml")
        || base.ends_with(".json")
        || base.ends_with(".yml")
        || base.ends_with(".yaml")
    {
        ("fi fi-cfg", "settings")
    } else if base.ends_with(".md") || base.ends_with(".markdown") {
        ("fi fi-md", "file-text")
    } else if base.ends_with(".sh") || base == ".envrc" {
        ("fi fi-sh", "code")
    } else if base == ".gitignore" || base == ".gitattributes" {
        ("fi fi-git", "branch")
    } else if base.ends_with(".ts")
        || base.ends_with(".tsx")
        || base.ends_with(".js")
        || base.ends_with(".jsx")
    {
        ("fi fi-ts", "code")
    } else {
        ("fi fi-file", "file")
    };
    rsx! { Icon { name: icon.to_owned(), size: 16, class: cls.to_owned() } }
}

/// Renders a unified or side-by-side split diff table with `.hl-*` syntax highlighting.
pub fn render_diff_table(patch: &str, file_path: Option<&str>, split: bool) -> Element {
    let lang = file_path.map(detect_language).unwrap_or("plain");
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;
    let mut rows: Vec<(&'static str, String, String, &'static str, String)> = Vec::new();
    for line in patch.lines() {
        if line.starts_with("@@") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if let Some(o) = parts.get(1).and_then(|s| s.strip_prefix('-')) {
                old_ln = o
                    .split(',')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
            }
            if let Some(n) = parts.get(2).and_then(|s| s.strip_prefix('+')) {
                new_ln = n
                    .split(',')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
            }
            rows.push(("hunk", "…".into(), "…".into(), "", line.to_owned()));
        } else if let Some(rest) = line.strip_prefix('+') {
            if line.starts_with("+++") {
                continue;
            }
            rows.push((
                "add",
                String::new(),
                new_ln.to_string(),
                "+",
                rest.to_owned(),
            ));
            new_ln += 1;
        } else if let Some(rest) = line.strip_prefix('-') {
            if line.starts_with("---") {
                continue;
            }
            rows.push((
                "del",
                old_ln.to_string(),
                String::new(),
                "-",
                rest.to_owned(),
            ));
            old_ln += 1;
        } else if let Some(rest) = line.strip_prefix(' ') {
            rows.push((
                "ctx",
                old_ln.to_string(),
                new_ln.to_string(),
                " ",
                rest.to_owned(),
            ));
            old_ln += 1;
            new_ln += 1;
        }
    }

    if !split {
        return rsx! {
            div { class: "diff-body",
                table { class: "diff-table",
                    tbody {
                        for (kind, o, n, sign, text) in rows {
                            if kind == "hunk" {
                                tr { class: "diff-hunk",
                                    td { class: "diff-ln", "…" }
                                    td { class: "diff-ln", "…" }
                                    td { class: "diff-code", "{text}" }
                                }
                            } else {
                                {
                                    let cls = match kind {
                                        "add" => "diff-add",
                                        "del" => "diff-del",
                                        _ => "",
                                    };
                                    let hl = highlight_line(&text, lang);
                                    rsx! {
                                        tr { class: "{cls}",
                                            td { class: "diff-ln", "{o}" }
                                            td { class: "diff-ln", "{n}" }
                                            td { class: "diff-code",
                                                span { class: "diff-sign", "{sign}" }
                                                span { dangerous_inner_html: "{hl}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
    }

    let mut split_rows: Vec<(
        bool,
        String,
        String,
        &'static str,
        String,
        String,
        &'static str,
    )> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let (kind, ref o, ref n, _, ref text) = rows[i];
        if kind == "hunk" {
            split_rows.push((
                true,
                "…".into(),
                text.clone(),
                "hunk",
                String::new(),
                String::new(),
                "hunk",
            ));
            i += 1;
        } else if kind == "ctx" {
            split_rows.push((
                false,
                o.clone(),
                text.clone(),
                "ctx",
                n.clone(),
                text.clone(),
                "ctx",
            ));
            i += 1;
        } else {
            let mut dels = Vec::new();
            while i < rows.len() && rows[i].0 == "del" {
                dels.push((rows[i].1.clone(), rows[i].4.clone()));
                i += 1;
            }
            let mut adds = Vec::new();
            while i < rows.len() && rows[i].0 == "add" {
                adds.push((rows[i].2.clone(), rows[i].4.clone()));
                i += 1;
            }
            let max_len = dels.len().max(adds.len());
            for j in 0..max_len {
                let (lo, lt, lk) = dels
                    .get(j)
                    .map(|(a, b)| (a.clone(), b.clone(), "del"))
                    .unwrap_or_else(|| (String::new(), String::new(), "empty"));
                let (rn, rt, rk) = adds
                    .get(j)
                    .map(|(a, b)| (a.clone(), b.clone(), "add"))
                    .unwrap_or_else(|| (String::new(), String::new(), "empty"));
                split_rows.push((false, lo, lt, lk, rn, rt, rk));
            }
        }
    }

    rsx! {
        div { class: "diff-body",
            table { class: "diff-table diff-split",
                colgroup {
                    col { style: "width:44px" }
                    col {}
                    col { style: "width:44px" }
                    col {}
                }
                tbody {
                    for (is_hunk, lo, lt, lk, rn, rt, rk) in split_rows {
                        if is_hunk {
                            tr { class: "diff-hunk",
                                td { class: "diff-ln", "…" }
                                td { class: "diff-code", colspan: "3", "{lt}" }
                            }
                        } else {
                            {
                                let lcls = match lk {
                                    "del" => "diff-del",
                                    "empty" => "diff-empty",
                                    _ => "",
                                };
                                let rcls = match rk {
                                    "add" => "diff-add",
                                    "empty" => "diff-empty",
                                    _ => "",
                                };
                                let lsign = if lk == "del" { "-" } else { " " };
                                let rsign = if rk == "add" { "+" } else { " " };
                                let lhl = if lk != "empty" {
                                    highlight_line(&lt, lang)
                                } else {
                                    String::new()
                                };
                                let rhl = if rk != "empty" {
                                    highlight_line(&rt, lang)
                                } else {
                                    String::new()
                                };
                                rsx! {
                                    tr {
                                        td { class: "diff-ln {lcls}", "{lo}" }
                                        td { class: "diff-code {lcls}",
                                            if lk != "empty" {
                                                span { class: "diff-sign", "{lsign}" }
                                                span { dangerous_inner_html: "{lhl}" }
                                            }
                                        }
                                        td { class: "diff-ln diff-mid-sep {rcls}", "{rn}" }
                                        td { class: "diff-code {rcls}",
                                            if rk != "empty" {
                                                span { class: "diff-sign", "{rsign}" }
                                                span { dangerous_inner_html: "{rhl}" }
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
