//! Dioxus web plugin for `veco` (Git, Radicle & Forge) matching original `services/apps/veco` views.

mod code;
mod collab;
mod explore;
pub(crate) mod radicle_explorer;
mod reader;
mod review;
mod settings;
mod visuals;
mod workspace;

use crate::highlight::{detect_language, highlight_line};
use crate::protocol::{ForkRepoReq, GitRepoSummary, MirrorLink, RepoTab};
use crate::state::VecoStore;
use dioxus::prelude::*;
use halo_core::{PaletteItem, PaletteKind, format::format_ago_iso};
use halo_plugin::{
    kit::{Badge, Icon, ShortcutHint, page_now_secs, set_palette_items, set_plugin_shortcuts},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{
    Flash, PluginManifest, SessionInfo, StatusTone,
    routes::{decode_percent, encode_path_segments, encode_repo_id, encode_segment},
};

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

    fn nav_section<'a>(&self, tab: &'a str) -> &'a str {
        match tab.split(':').next().unwrap_or(tab) {
            "new-repo" | "new-org" => "explore",
            section => section,
        }
    }

    fn nav_tabs_for_session(&self, session: Option<&SessionInfo>) -> Vec<(String, String)> {
        let signed_in = session
            .and_then(|s| s.identity.user.as_deref())
            .is_some_and(|u| !u.is_empty());
        if signed_in {
            self.nav_tabs()
        } else {
            vec![
                ("explore".to_owned(), "Explore".to_owned()),
                ("radicle".to_owned(), "Radicle".to_owned()),
            ]
        }
    }

    fn create_tabs(&self, _is_admin: bool) -> Vec<(String, String, String)> {
        vec![
            (
                "new-repo".to_owned(),
                "New repository".to_owned(),
                "repo".to_owned(),
            ),
            (
                "new-org".to_owned(),
                "New organization".to_owned(),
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

/// Context signal owned by `VecoView` so repo-open fetches outlive unmounted child pages.
#[derive(Clone, Copy)]
pub(crate) struct PendingRepoOpen(pub Signal<Option<(String, RepoTab)>>);

/// Context signal notifying the Book reader of keyboard Left/Right chapter navigation.
#[derive(Clone, Copy)]
pub(crate) struct BookKeyNav(pub Signal<i8>);

/// Renders `jj`-style shortest-unique-prefix Change-ID, `(empty)`, `conflict`, and `divergent` pills.
pub(crate) fn render_jj_badges(
    change_id: Option<&str>,
    prefix_len: Option<usize>,
    is_empty: bool,
    has_conflict: bool,
    divergent: bool,
) -> Element {
    rsx! {
        if let Some(cid) = change_id.filter(|s| !s.is_empty()) {
            {
                let short: String = cid.chars().take(8).collect();
                let plen = prefix_len.unwrap_or(4).clamp(2, short.len());
                let (head, tail) = short.split_at(plen.min(short.len()));
                rsx! {
                    span {
                        class: "jj-change-id",
                        title: "Jujutsu Change-ID: {cid}",
                        span { class: "jj-prefix", "{head}" }
                        span { class: "jj-rest", "{tail}" }
                    }
                }
            }
        }
        if is_empty {
            span { class: "jj-pill empty", title: "Empty change (tree matches parent)", "(empty)" }
        }
        if has_conflict {
            span { class: "jj-pill conflict", title: "Change contains unresolved conflict markers", "conflict" }
        }
        if divergent {
            span { class: "jj-pill divergent", title: "Divergent change (multiple visible commits share this change-id)", "divergent" }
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
    Snippet(String),
    MirrorsHub,
    RadicleHub,
    RadicleRepo(String),
}

/// Parsed browser URL route for Veco History API navigation (Back/Forward + deep links).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VecoRoute {
    Root,
    Page(VecoPage),
    RepoTab {
        repo: String,
        tab: RepoTab,
    },
    RepoTree {
        repo: String,
        git_ref: String,
        dir: String,
    },
    RepoBlob {
        repo: String,
        git_ref: String,
        path: String,
    },
    RepoCommit {
        repo: String,
        sha: String,
    },
    RepoIssue {
        repo: String,
        num: Option<u64>,
    },
    RepoPatch {
        repo: String,
        num: Option<u64>,
    },
    RepoDocs {
        repo: String,
        slug: Option<String>,
    },
}

pub(crate) fn canonical_veco_url(st: &VecoStore, pg: &VecoPage) -> String {
    if let Some(repo) = &st.active_repo {
        let base = format!("/{}", repo.full_name);
        let cur_ref = st
            .active_ref
            .as_deref()
            .filter(|r| !r.is_empty())
            .unwrap_or(if repo.default_branch.is_empty() {
                "main"
            } else {
                repo.default_branch.as_str()
            });
        return match st.active_tab {
            RepoTab::Code => {
                if let Some(blob) = &st.blob {
                    format!(
                        "{base}/-/blob/{}/{}",
                        encode_segment(cur_ref),
                        encode_path_segments(&blob.path)
                    )
                } else if let Some(tree) = st.tree.data()
                    && !tree.path.is_empty()
                {
                    format!(
                        "{base}/-/tree/{}/{}",
                        encode_segment(cur_ref),
                        encode_path_segments(&tree.path)
                    )
                } else {
                    base
                }
            }
            RepoTab::Commits => {
                if let Some(c) = &st.active_commit {
                    format!("{base}/-/commit/{}", c.sha)
                } else {
                    format!("{base}/-/commits")
                }
            }
            RepoTab::Graph => format!("{base}/-/graph"),
            RepoTab::Treemap => format!("{base}/-/treemap"),
            RepoTab::Branches => format!("{base}/-/branches"),
            RepoTab::Tags => format!("{base}/-/tags"),
            RepoTab::Compare => format!("{base}/-/compare"),
            RepoTab::Search => format!("{base}/-/search"),
            RepoTab::Issues => {
                if let Some(n) = st.active_issue_num {
                    format!("{base}/-/issues/{n}")
                } else {
                    format!("{base}/-/issues")
                }
            }
            RepoTab::Patches => {
                if let Some(n) = st.active_patch_num {
                    format!("{base}/-/patches/{n}")
                } else {
                    format!("{base}/-/patches")
                }
            }
            RepoTab::Releases => format!("{base}/-/releases"),
            RepoTab::Wiki => {
                if let Some(ch) = &st.book_chapter {
                    let is_first = st
                        .book
                        .as_ref()
                        .and_then(|b| b.flat.first())
                        .is_some_and(|f| f.slug == ch.slug);
                    if is_first || ch.slug.is_empty() {
                        format!("{base}/-/docs")
                    } else {
                        format!("{base}/-/docs/{}", ch.slug)
                    }
                } else {
                    format!("{base}/-/docs")
                }
            }
            RepoTab::Activity => format!("{base}/-/activity"),
            RepoTab::Radicle => format!("{base}/-/radicle"),
            RepoTab::Mirrors => format!("{base}/-/mirrors"),
            RepoTab::Settings => format!("{base}/-/settings"),
        };
    }
    match pg {
        VecoPage::Root => "/".to_owned(),
        VecoPage::Org(o) => format!("/org/{o}"),
        VecoPage::OrgSettings(o) => format!("/org/{o}/settings"),
        VecoPage::Snippet(id) => format!("/-/snippets/{}", encode_segment(id)),
        VecoPage::User(u) => format!("/u/{u}"),
        VecoPage::MirrorsHub => "/mirrors".to_owned(),
        VecoPage::RadicleHub => "/radicle".to_owned(),
        VecoPage::RadicleRepo(rid) => format!("/radicle/{}", encode_segment(rid)),
    }
}

pub(crate) fn parse_veco_url(path: &str) -> VecoRoute {
    let trimmed = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');
    if trimmed.is_empty() {
        return VecoRoute::Root;
    }
    if let Some(id) = trimmed.strip_prefix("-/snippets/")
        && crate::protocol::valid_uuid(id)
    {
        return VecoRoute::Page(VecoPage::Snippet(id.to_owned()));
    }
    if trimmed == "mirrors" {
        return VecoRoute::Page(VecoPage::MirrorsHub);
    }
    if trimmed == "radicle" {
        return VecoRoute::Page(VecoPage::RadicleHub);
    }
    if let Some(rid) = trimmed.strip_prefix("radicle/")
        && !rid.is_empty()
        && !rid.contains('/')
    {
        return VecoRoute::Page(VecoPage::RadicleRepo(decode_percent(rid)));
    }
    if let Some(rest) = trimmed.strip_prefix("org/")
        && !trimmed.contains("/-/")
    {
        if let Some(org) = rest.strip_suffix("/settings")
            && !org.is_empty()
            && !org.contains('/')
        {
            return VecoRoute::Page(VecoPage::OrgSettings(org.to_owned()));
        }
        if !rest.is_empty() && !rest.contains('/') {
            return VecoRoute::Page(VecoPage::Org(rest.to_owned()));
        }
    }
    if let Some(user) = trimmed.strip_prefix("u/")
        && !trimmed.contains("/-/")
        && !user.is_empty()
        && !user.contains('/')
    {
        return VecoRoute::Page(VecoPage::User(user.to_owned()));
    }
    if let Some((repo, op)) = trimmed.split_once("/-/")
        && repo.contains('/')
    {
        let repo = repo.to_owned();
        if let Some(rest) = op.strip_prefix("tree/")
            && let Some((git_ref, dir)) = rest.split_once('/')
        {
            return VecoRoute::RepoTree {
                repo,
                git_ref: decode_percent(git_ref),
                dir: decode_percent(dir),
            };
        }
        if let Some(rest) = op.strip_prefix("blob/")
            && let Some((git_ref, file_path)) = rest.split_once('/')
        {
            return VecoRoute::RepoBlob {
                repo,
                git_ref: decode_percent(git_ref),
                path: decode_percent(file_path),
            };
        }
        if let Some(sha) = op.strip_prefix("commit/")
            && !sha.is_empty()
        {
            return VecoRoute::RepoCommit {
                repo,
                sha: sha.to_owned(),
            };
        }
        if op == "issues" {
            return VecoRoute::RepoIssue { repo, num: None };
        }
        if let Some(n_str) = op.strip_prefix("issues/") {
            return VecoRoute::RepoIssue {
                repo,
                num: n_str.parse::<u64>().ok(),
            };
        }
        if op == "patches" {
            return VecoRoute::RepoPatch { repo, num: None };
        }
        if let Some(n_str) = op.strip_prefix("patches/") {
            return VecoRoute::RepoPatch {
                repo,
                num: n_str.parse::<u64>().ok(),
            };
        }
        if op == "docs" || op == "wiki" {
            return VecoRoute::RepoDocs { repo, slug: None };
        }
        if let Some(slug) = op
            .strip_prefix("docs/")
            .or_else(|| op.strip_prefix("wiki/"))
        {
            return VecoRoute::RepoDocs {
                repo,
                slug: (!slug.is_empty()).then(|| slug.to_owned()),
            };
        }
        let tab = match op {
            "commits" => RepoTab::Commits,
            "graph" => RepoTab::Graph,
            "treemap" => RepoTab::Treemap,
            "branches" => RepoTab::Branches,
            "tags" => RepoTab::Tags,
            "compare" => RepoTab::Compare,
            "search" => RepoTab::Search,
            "releases" => RepoTab::Releases,
            "activity" => RepoTab::Activity,
            "radicle" => RepoTab::Radicle,
            "mirrors" => RepoTab::Mirrors,
            "settings" => RepoTab::Settings,
            _ => RepoTab::Code,
        };
        return VecoRoute::RepoTab { repo, tab };
    }
    if trimmed.contains('/') {
        return VecoRoute::RepoTab {
            repo: trimmed.to_owned(),
            tab: RepoTab::Code,
        };
    }
    VecoRoute::Root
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
    workspace::use_workspace(
        transport.clone(),
        store,
        current_user.clone().unwrap_or_default(),
        on_flash,
    );
    let mut loaded = use_signal(|| false);
    let mut last_nav_seq = use_signal(|| *nav_seq.peek());
    let mut page = use_signal(VecoPage::default);
    use_context_provider(|| page);
    let mut active_settings_sub = use_signal(|| "options".to_owned());
    let mut pending_open = use_signal(|| Option::<(String, RepoTab)>::None);
    use_context_provider(|| PendingRepoOpen(pending_open));
    let mut book_key_nav = use_signal(|| 0i8);
    use_context_provider(|| BookKeyNav(book_key_nav));

    let init_path = use_hook(halo_plugin::kit::current_url_path);
    let mut last_synced_url = use_signal(|| init_path.clone());
    let mut restoring_history = use_signal(|| init_path != "/");
    let mut popstate_req = use_signal(|| (init_path != "/").then_some(init_path));
    let mut pop_bound = use_signal(|| false);

    // Bind browser Back/Forward (`popstate`) listener once (writes Signal only, never calls spawn).
    use_effect(move || {
        if pop_bound() {
            return;
        }
        pop_bound.set(true);
        halo_plugin::kit::bind_window_popstate(move |path| {
            popstate_req.set(Some(path));
        });
    });

    // Apply URL route on initial deep-link load or browser Back/Forward (`popstate`).
    let t_pop = transport.clone();
    use_effect(move || {
        let req = popstate_req.read().clone();
        if let Some(path) = req {
            popstate_req.set(None);
            restoring_history.set(true);
            last_synced_url.set(path.clone());
            let route = parse_veco_url(&path);
            let client = t_pop.clone();
            spawn(async move {
                match route {
                    VecoRoute::Root => {
                        let mut st = store.write();
                        st.active_repo = None;
                        st.blob = None;
                        st.blame = None;
                        st.active_commit = None;
                        st.active_issue_num = None;
                        st.active_patch_num = None;
                        drop(st);
                        page.set(VecoPage::Root);
                    }
                    VecoRoute::Page(pg) => {
                        let mut st = store.write();
                        st.active_repo = None;
                        st.blob = None;
                        st.blame = None;
                        st.active_commit = None;
                        st.active_issue_num = None;
                        st.active_patch_num = None;
                        drop(st);
                        page.set(pg);
                    }
                    VecoRoute::RepoTab { repo, tab } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        let same_repo =
                            st.active_repo.as_ref().is_some_and(|r| r.full_name == repo);
                        if !same_repo {
                            st.open_repo(&client, repo, tab).await;
                        } else {
                            st.active_tab = tab;
                            st.blob = None;
                            st.blame = None;
                            st.active_commit = None;
                            st.active_issue_num = None;
                            st.active_patch_num = None;
                            st.load_active_tab(&client).await;
                        }
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoTree { repo, git_ref, dir } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo.clone(), RepoTab::Code).await;
                        }
                        st.active_tab = RepoTab::Code;
                        st.active_ref = Some(git_ref.clone());
                        st.blob = None;
                        st.blame = None;
                        if let Ok(t) = st.fetch_tree(&client, &repo, Some(&git_ref), &dir).await {
                            st.tree = crate::state::LoadState::Ready(t);
                        }
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoBlob {
                        repo,
                        git_ref,
                        path: file_path,
                    } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo.clone(), RepoTab::Code).await;
                        }
                        st.active_tab = RepoTab::Code;
                        st.active_ref = Some(git_ref.clone());
                        st.blame = None;
                        if let Ok(b) = st
                            .fetch_blob(&client, &repo, Some(&git_ref), &file_path)
                            .await
                        {
                            st.blob = Some(b);
                        }
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoCommit { repo, sha } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo.clone(), RepoTab::Commits).await;
                        }
                        st.active_tab = RepoTab::Commits;
                        st.blob = None;
                        if let Ok(detail) = st.fetch_commit_detail(&client, &repo, &sha).await {
                            st.active_commit = Some(detail);
                        }
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoIssue { repo, num } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo, RepoTab::Issues).await;
                        } else {
                            st.active_tab = RepoTab::Issues;
                            st.load_active_tab(&client).await;
                        }
                        st.active_issue_num = num;
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoPatch { repo, num } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo, RepoTab::Patches).await;
                        } else {
                            st.active_tab = RepoTab::Patches;
                            st.load_active_tab(&client).await;
                        }
                        st.active_patch_num = num;
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                    VecoRoute::RepoDocs { repo, slug } => {
                        page.set(VecoPage::Root);
                        let mut st = store.read().clone();
                        if !st.active_repo.as_ref().is_some_and(|r| r.full_name == repo) {
                            st.open_repo(&client, repo.clone(), RepoTab::Wiki).await;
                        } else {
                            st.active_tab = RepoTab::Wiki;
                            if st.book.is_none() {
                                st.load_active_tab(&client).await;
                            }
                        }
                        let target_slug = slug.or_else(|| {
                            st.book
                                .as_ref()
                                .and_then(|b| b.flat.first())
                                .map(|f| f.slug.clone())
                        });
                        if let Some(sl) = target_slug {
                            let rref = st.active_ref.clone();
                            let _ = st
                                .load_book_chapter(&client, &repo, rref.as_deref(), &sl)
                                .await;
                        }
                        if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                            let cur_ov = store.peek().overview.clone();
                            if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                                st.overview = cur_ov;
                            }
                        }
                        store.set(st);
                    }
                }
                let final_url = canonical_veco_url(&store.peek(), &page.peek());
                last_synced_url.set(final_url);
                restoring_history.set(false);
            });
        }
    });

    // Push canonical URL to browser history whenever in-app navigation changes state.
    use_effect(move || {
        let next_url = canonical_veco_url(&store.read(), &page.read());
        if *restoring_history.peek() {
            return;
        }
        let prev = last_synced_url.peek().clone();
        if next_url != prev {
            last_synced_url.set(next_url.clone());
            halo_plugin::kit::push_url_path(&next_url);
        }
    });

    let t_open = transport.clone();
    use_effect(move || {
        let req = pending_open.read().clone();
        if let Some((repo_full, tab)) = req {
            pending_open.set(None);
            let client = t_open.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.open_repo(&client, repo_full, tab).await;
                if !matches!(st.overview, crate::state::LoadState::Ready(_)) {
                    let cur_ov = store.peek().overview.clone();
                    if matches!(cur_ov, crate::state::LoadState::Ready(_)) {
                        st.overview = cur_ov;
                    }
                }
                store.set(st);
            });
        }
    });

    // Register Veco keyboard shortcuts in the global `?` modal.
    use_effect(move || {
        set_plugin_shortcuts(vec![
            ShortcutHint {
                keys: "g c".to_owned(),
                label: "Go to repository Code".to_owned(),
            },
            ShortcutHint {
                keys: "g i".to_owned(),
                label: "Go to repository Issues".to_owned(),
            },
            ShortcutHint {
                keys: "g p".to_owned(),
                label: "Go to repository Patches".to_owned(),
            },
            ShortcutHint {
                keys: "g r".to_owned(),
                label: "Go to repository Releases".to_owned(),
            },
            ShortcutHint {
                keys: "g w".to_owned(),
                label: "Go to repository Wiki".to_owned(),
            },
            ShortcutHint {
                keys: "g s".to_owned(),
                label: "Go to repository Settings".to_owned(),
            },
            ShortcutHint {
                keys: "t".to_owned(),
                label: "Focus Go to file finder".to_owned(),
            },
            ShortcutHint {
                keys: "s".to_owned(),
                label: "Focus repository code search".to_owned(),
            },
            ShortcutHint {
                keys: "f".to_owned(),
                label: "Find in source · :42 or :42-60 for lines".to_owned(),
            },
            ShortcutHint {
                keys: "w / z".to_owned(),
                label: "Wrap lines / focus code".to_owned(),
            },
            ShortcutHint {
                keys: "y".to_owned(),
                label: "Copy file or selected line link".to_owned(),
            },
        ]);
    });

    // Global keyboard shortcut listener (`g c/g/m/i/p/r/w/s` + book Left/Right) using CSP-safe web-sys.
    let t_keys = transport.clone();
    let mut key_bound = use_signal(|| false);
    let mut chord_g_at = use_signal(|| 0i64);
    let mut chord_tab_req = use_signal(|| Option::<RepoTab>::None);
    use_effect(move || {
        let req = *chord_tab_req.read();
        if let Some(next) = req {
            chord_tab_req.set(None);
            {
                let mut st = store.write();
                st.active_tab = next;
                st.blob = None;
                st.blame = None;
                st.active_commit = None;
                st.active_issue_num = None;
                st.active_patch_num = None;
            }
            let c = t_keys.clone();
            spawn(async move {
                let mut st = store.read().clone();
                st.load_active_tab(&c).await;
                store.set(st);
            });
        }
    });
    use_effect(move || {
        if key_bound() {
            return;
        }
        key_bound.set(true);
        halo_plugin::kit::bind_window_keydown(move |key| {
            let now = halo_plugin::kit::page_now_secs();
            let active_tab_cur = store
                .try_peek()
                .ok()
                .and_then(|s| s.active_repo.as_ref().map(|_| s.active_tab));
            if active_tab_cur == Some(RepoTab::Wiki) {
                if key == "ArrowLeft" {
                    book_key_nav.set(-1);
                    return true;
                }
                if key == "ArrowRight" {
                    book_key_nav.set(1);
                    return true;
                }
            }
            let k = key.to_ascii_lowercase();
            let prev_g = chord_g_at.try_peek().map(|v| *v).unwrap_or(0);
            if prev_g > 0 && now - prev_g <= 1 {
                chord_g_at.set(0);
                if active_tab_cur.is_none() {
                    return false;
                }
                let next = match k.as_str() {
                    "c" => RepoTab::Code,
                    "g" => RepoTab::Graph,
                    "m" => RepoTab::Treemap,
                    "i" => RepoTab::Issues,
                    "p" => RepoTab::Patches,
                    "r" => RepoTab::Releases,
                    "w" => RepoTab::Wiki,
                    "s" => {
                        if !signed_in {
                            return false;
                        }
                        RepoTab::Settings
                    }
                    _ => return false,
                };
                chord_tab_req.set(Some(next));
                return true;
            }
            if k == "g" {
                chord_g_at.set(now);
            }
            false
        });
    });

    // Clicking any top header tab exits the current repository or org detail view,
    // or jumps straight into a repository when selected from `Ctrl+K` (`repo:<full_name>`).
    use_effect(move || {
        let seq = nav_seq();
        let tab_now = active_tab();
        if last_nav_seq() != seq {
            last_nav_seq.set(seq);
            if let Some(repo_full) = tab_now.strip_prefix("repo:") {
                let target = repo_full.to_owned();
                page.set(VecoPage::Root);
                store.write().prepare_open_repo(&target, RepoTab::Code);
                pending_open.set(Some((target, RepoTab::Code)));
                return;
            }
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

    // Push loaded accessible repositories + quick actions into the `Ctrl+K` palette.
    use_effect(move || {
        let st = store.read();
        let mut items: Vec<PaletteItem> = vec![
            PaletteItem {
                id: "veco:search".to_owned(),
                label: "Code Search".to_owned(),
                description: "Search source code and commits".to_owned(),
                icon: "search".to_owned(),
                kind: PaletteKind::Action,
                target: "tab:search".to_owned(),
                is_current: false,
            },
            PaletteItem {
                id: "veco:mirrors".to_owned(),
                label: "Git Mirrors Hub".to_owned(),
                description: "View mirrored repositories & sync status".to_owned(),
                icon: "mirror".to_owned(),
                kind: PaletteKind::Route,
                target: "tab:mirrors".to_owned(),
                is_current: false,
            },
            PaletteItem {
                id: "veco:radicle".to_owned(),
                label: "Radicle Node Hub".to_owned(),
                description: "View Radicle published repositories".to_owned(),
                icon: "radicle".to_owned(),
                kind: PaletteKind::Route,
                target: "tab:radicle".to_owned(),
                is_current: false,
            },
        ];
        if signed_in {
            for (id, label) in workspace::SECTIONS {
                items.push(PaletteItem {
                    id: format!("veco:workspace:{id}"),
                    label: label.to_owned(),
                    description: "Developer workspace".to_owned(),
                    icon: "repo".into(),
                    kind: PaletteKind::Route,
                    target: format!("tab:workspace:{id}"),
                    is_current: false,
                });
            }
            items.push(PaletteItem {
                id: "veco:new-repo".to_owned(),
                label: "New Repository".to_owned(),
                description: "Create a Git repository".to_owned(),
                icon: "plus".to_owned(),
                kind: PaletteKind::Action,
                target: "tab:new-repo".to_owned(),
                is_current: false,
            });
            items.push(PaletteItem {
                id: "veco:new-org".to_owned(),
                label: "New Organization".to_owned(),
                description: "Create an organization namespace".to_owned(),
                icon: "org".to_owned(),
                kind: PaletteKind::Action,
                target: "tab:new-org".to_owned(),
                is_current: false,
            });
        }
        if is_admin {
            items.push(PaletteItem {
                id: "veco:admin".to_owned(),
                label: "Site Administration & ACL".to_owned(),
                description: "Doctor, ACL policy editor, audit, users".to_owned(),
                icon: "shield".to_owned(),
                kind: PaletteKind::Route,
                target: "tab:admin".to_owned(),
                is_current: false,
            });
        }
        if let Some(ov) = st.overview.data() {
            for r in ov.repos.iter().take(120) {
                let desc = if r.description.is_empty() {
                    if r.private {
                        "Private repository".to_owned()
                    } else {
                        "Public repository".to_owned()
                    }
                } else {
                    r.description.clone()
                };
                items.push(PaletteItem {
                    id: format!("repo:{}", r.full_name),
                    label: r.full_name.clone(),
                    description: desc,
                    icon: if r.private {
                        "lock".to_owned()
                    } else {
                        "repo".to_owned()
                    },
                    kind: PaletteKind::Entity,
                    target: format!("tab:repo:{}", r.full_name),
                    is_current: st
                        .active_repo
                        .as_ref()
                        .is_some_and(|a| a.full_name == r.full_name),
                });
            }
        }
        set_palette_items(items);
    });

    // Keep repository settings subtab synchronized with RepoTab::Mirrors / RepoTab::Radicle
    use_effect(move || {
        let tab = store.read().active_tab;
        let cur_sub = active_settings_sub.peek().clone();
        if tab == RepoTab::Mirrors && cur_sub != "mirrors" {
            active_settings_sub.set("mirrors".to_owned());
        } else if tab == RepoTab::Radicle && cur_sub != "radicle" {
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
                store.write().overview = st.overview;
            });
        }
    });

    let current = store.read().clone();
    let cur_tab_str = active_tab();

    // Active repository workspace view (.band.repo-band + repo tabs + inner view)
    if let Some(active) = current.active_repo.clone() {
        let can_admin = can_admin_repo(
            is_admin,
            current_user.as_deref(),
            &active,
            current.overview.data(),
        );
        return rsx! {
            RepoShell {
                repo: active.clone(),
                active_tab: current.active_tab,
                signed_in,
                current_user: current_user.clone(),
                transport: transport.clone(),
                store,
                page,
                on_flash,
            }
            match current.active_tab {
                RepoTab::Code
                | RepoTab::Commits
                | RepoTab::Graph
                | RepoTab::Treemap
                | RepoTab::Branches
                | RepoTab::Tags
                | RepoTab::Compare
                | RepoTab::Search
                | RepoTab::Activity => rsx! {
                    code::RepoCodeSection {
                        key: "{active.full_name}",
                        repo: active,
                        signed_in,
                        can_admin,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
                RepoTab::Issues | RepoTab::Patches | RepoTab::Releases | RepoTab::Wiki => rsx! {
                    collab::RepoCollabSection {
                        key: "{active.full_name}",
                        repo: active,
                        signed_in,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
                RepoTab::Mirrors | RepoTab::Radicle | RepoTab::Settings => rsx! {
                    settings::RepoSettingsSection {
                        key: "{active.full_name}",
                        repo: active,
                        can_admin,
                        active_sub: active_settings_sub,
                        transport: transport.clone(),
                        store,
                        on_flash,
                    }
                },
            }
        };
    }

    // Account menu & top-level special tabs (only when on Root page so dedicated SPA routes work)
    if page() == VecoPage::Root
        && (cur_tab_str == "settings" || cur_tab_str == "tokens" || cur_tab_str == "trash")
    {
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

    if page() == VecoPage::Root && (cur_tab_str == "admin" || cur_tab_str == "ops") {
        return rsx! {
            settings::SiteAdminPage {
                is_admin,
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if signed_in && page() == VecoPage::Root && cur_tab_str.split(':').next() == Some("workspace") {
        let start = cur_tab_str
            .split_once(':')
            .map(|(_, s)| s)
            .unwrap_or("overview");
        return rsx! {for section in [start]{workspace::Workspace {key:"workspace-{section}", start:section.to_owned(), user:current_user.clone().unwrap_or_default(),store}}};
    }
    if page() == VecoPage::Root && cur_tab_str == "search" {
        return rsx! {
            explore::GlobalSearchPage {
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    // Dedicated SPA pages take precedence over root top-bar tabs
    match page() {
        VecoPage::RadicleRepo(rid) => {
            return rsx! {
                for rid_k in [rid] {
                    radicle_explorer::RadicleRepoBrowserPage {
                        key: "{rid_k}",
                        rid: rid_k,
                        is_admin,
                        transport: transport.clone(),
                        store,
                        page,
                        on_flash,
                    }
                }
            };
        }
        VecoPage::RadicleHub => {
            return rsx! {
                explore::RadicleHubPage {
                    signed_in,
                    is_admin,
                    transport: transport.clone(),
                    store,
                    page,
                    on_flash,
                }
            };
        }
        VecoPage::MirrorsHub => {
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
        VecoPage::OrgSettings(org_name) => {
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
        VecoPage::Org(org_name) => {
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
        VecoPage::Snippet(id) => {
            return rsx! {for key in [id]{workspace::snippets::SharedSnippet{key:"{key}",id:key}}};
        }
        VecoPage::User(username) => {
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
        VecoPage::Root => {}
    }

    if cur_tab_str == "mirrors" {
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

    if cur_tab_str == "radicle" {
        return rsx! {
            explore::RadicleHubPage {
                signed_in,
                is_admin,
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
    current_user: Option<String>,
    transport: BrowserTransport,
    mut store: Signal<VecoStore>,
    mut page: Signal<VecoPage>,
    on_flash: EventHandler<Flash>,
) -> Element {
    use_effect(use_reactive((&active_tab,), |_| {
        halo_plugin::kit::reveal_active_tab(".band .tabs > .on");
    }));
    let mut show_fork_picker = use_signal(|| false);
    let mut fork_owner = use_signal(|| current_user.clone().unwrap_or_default());
    let mut fork_folder = use_signal(String::new);
    let mut fork_name = use_signal(|| repo.name.clone());
    let mut fork_private = use_signal(|| repo.private);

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
        RepoTab::Code
            | RepoTab::Commits
            | RepoTab::Graph
            | RepoTab::Treemap
            | RepoTab::Branches
            | RepoTab::Compare
            | RepoTab::Search
    );
    let is_release_family = matches!(active_tab, RepoTab::Releases | RepoTab::Tags);
    let is_settings_family = matches!(
        active_tab,
        RepoTab::Settings | RepoTab::Mirrors | RepoTab::Radicle
    );
    let show_radicle_badge = !repo.private && repo.radicle_published && repo.radicle_rid.is_some();
    let show_labels =
        repo.private || repo.archived || show_radicle_badge || !repo.mirrors.is_empty();

    let mut fork_owners: Vec<String> = Vec::new();
    if let Some(u) = &current_user {
        fork_owners.push(u.clone());
    }
    if let Some(ov) = store.read().overview.data() {
        for o in &ov.orgs {
            if !fork_owners.contains(&o.name) {
                fork_owners.push(o.name.clone());
            }
        }
    }

    let r_watch = repo.full_name.clone();
    let r_star = repo.full_name.clone();
    let r_fork = repo.full_name.clone();
    let r_sync = repo.full_name.clone();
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
                            if !repo.private && repo.radicle_published && let Some(rid) = &repo.radicle_rid {
                                {
                                    let rid_nav = rid.clone();
                                    rsx! {
                                        a {
                                            class: "title-link",
                                            href: "/radicle/{rid}",
                                            title: "On Radicle: {rid}",
                                            onclick: move |e| {
                                                e.prevent_default();
                                                store.write().active_repo = None;
                                                page.set(VecoPage::RadicleRepo(rid_nav.clone()));
                                            },
                                            Icon { name: "radicle".to_owned(), size: 14 }
                                            span { "Radicle" }
                                        }
                                    }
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
                        if signed_in{workspace::WatchMenu{key:"{repo.full_name}",repo:repo.full_name.clone()}}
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
                        button {
                            r#type: "button",
                            class: if show_fork_picker() { "split-btn-act on" } else { "split-btn-act" },
                            disabled: !signed_in,
                            onclick: move |_| {
                                fork_name.set(repo.name.clone());
                                fork_private.set(repo.private);
                                show_fork_picker.set(!show_fork_picker());
                            },
                            Icon { name: "fork".to_owned(), size: 14 }
                            span { "Fork" }
                        }
                        span { class: "split-btn-count", "{repo.forks}" }
                    }
                }
            }

            if let Some(upstream) = &repo.forked_from {
                {
                    let up_open = upstream.clone();
                    let c_open = transport.clone();
                    let c_sync = transport.clone();
                    let rn_sync = r_sync.clone();
                    rsx! {
                        div { class: "fork-banner",
                            span { class: "inline-actions", style: "gap:6px",
                                Icon { name: "fork".to_owned(), size: 13 }
                                span { class: "mute", "Forked from" }
                                a {
                                    class: "row-link",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        let client = c_open.clone();
                                        let target = up_open.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            st.open_repo(&client, target, RepoTab::Code).await;
                                            store.set(st);
                                        });
                                    },
                                    "{upstream}"
                                }
                            }
                            if signed_in {
                                button {
                                    r#type: "button",
                                    class: "gbtn sm",
                                    onclick: move |_| {
                                        let client = c_sync.clone();
                                        let rn = rn_sync.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.sync_fork(&client, &rn).await {
                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "refresh".to_owned(), size: 13 }
                                    span { "Sync Fork" }
                                }
                            }
                        }
                    }
                }
            }

            if signed_in && show_fork_picker() {
                div { class: "ns-drawer fork-picker-drawer",
                    div { class: "ns-drawer-head",
                        span {
                            Icon { name: "fork".to_owned(), size: 14 }
                            " Fork "
                            code { "{repo.full_name}" }
                        }
                        button {
                            r#type: "button",
                            class: "ns-icon-btn",
                            onclick: move |_| show_fork_picker.set(false),
                            Icon { name: "x".to_owned(), size: 14 }
                        }
                    }
                    div { class: "stack",
                        div { class: "fields",
                            label { "owner" }
                            select {
                                value: "{fork_owner}",
                                onchange: move |e| fork_owner.set(e.value()),
                                for o in &fork_owners {
                                    option { value: "{o}", "{o}" }
                                }
                            }
                            label { "folder (optional)" }
                            input {
                                placeholder: "forks/experiments",
                                value: "{fork_folder}",
                                oninput: move |e| fork_folder.set(e.value()),
                            }
                            label { "repository name" }
                            input {
                                value: "{fork_name}",
                                oninput: move |e| fork_name.set(e.value()),
                            }
                        }
                        div { class: "options",
                            label { class: "choice",
                                input {
                                    r#type: "checkbox",
                                    checked: fork_private(),
                                    onchange: move |_| fork_private.set(!fork_private()),
                                }
                                b { "Private fork" }
                                span { "restrict fork visibility to signed-in collaborators" }
                            }
                        }
                        div { class: "actions",
                            {
                                let c = transport.clone();
                                let src = r_fork.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let owner = fork_owner().trim().trim_matches('/').to_owned();
                                            let folder = fork_folder().trim().trim_matches('/').to_owned();
                                            let name = fork_name().trim().trim_matches('/').to_owned();
                                            if owner.is_empty() || name.is_empty() {
                                                return;
                                            }
                                            let dst = if folder.is_empty() {
                                                format!("{owner}/{name}")
                                            } else {
                                                format!("{owner}/{folder}/{name}")
                                            };
                                            let req = ForkRepoReq {
                                                dst: Some(dst.clone()),
                                                private: fork_private(),
                                            };
                                            let client = c.clone();
                                            let rn = src.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.fork_repo_with(&client, &rn, req).await {
                                                    Ok(res) => {
                                                        show_fork_picker.set(false);
                                                        on_flash.call(Flash::success(res.message));
                                                        st.open_repo(&client, dst, RepoTab::Code).await;
                                                    }
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        Icon { name: "fork".to_owned(), size: 13 }
                                        span { "Create Fork" }
                                    }
                                }
                            }
                        }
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
                {repo_tab_btn(
                    if repo.has_book { "Docs" } else { "Wiki" },
                    "book",
                    RepoTab::Wiki,
                    active_tab == RepoTab::Wiki,
                    None,
                    "",
                    transport.clone(),
                    store,
                )}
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
            aria_current: is_on.then_some("page"),
            onclick: move |_| {
                {
                    let mut st = store.write();
                    st.active_tab = tab;
                    st.blob = None;
                    st.blame = None;
                    st.active_commit = None;
                    st.active_issue_num = None;
                    st.active_patch_num = None;
                }
                let c = transport.clone();
                spawn(async move {
                    let mut st = store.read().clone();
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

pub(crate) fn can_admin_repo(
    is_admin: bool,
    current_user: Option<&str>,
    repo: &GitRepoSummary,
    overview: Option<&crate::protocol::VecoOverview>,
) -> bool {
    let Some(user) = current_user.filter(|u| !u.is_empty()) else {
        return false;
    };
    if is_admin {
        return true;
    }
    let root = root_owner_of(&repo.owner);
    if root.eq_ignore_ascii_case(user) {
        return true;
    }
    if repo
        .collaborators
        .iter()
        .any(|c| c.username == user && c.permission.eq_ignore_ascii_case("admin"))
    {
        return true;
    }
    if let Some(ov) = overview
        && let Some(org) = ov.orgs.iter().find(|o| o.name == root)
        && org.teams.iter().any(|t| {
            t.permission.eq_ignore_ascii_case("admin") && t.members.iter().any(|m| m == user)
        })
    {
        return true;
    }
    false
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

pub fn badge_href(repo: &str, kind: &str) -> String {
    format!("/bff/v1/veco/repo/{}/badge/{kind}", encode_repo_id(repo))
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

/// Computes common-prefix/suffix inline word-diff HTML for a paired `-`/`+` line.
fn word_diff_html_pair(old_s: &str, new_s: &str) -> (String, String) {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let old_ch: Vec<char> = old_s.chars().collect();
    let new_ch: Vec<char> = new_s.chars().collect();
    let mut pre = 0usize;
    while pre < old_ch.len() && pre < new_ch.len() && old_ch[pre] == new_ch[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while suf + pre < old_ch.len()
        && suf + pre < new_ch.len()
        && old_ch[old_ch.len() - 1 - suf] == new_ch[new_ch.len() - 1 - suf]
    {
        suf += 1;
    }
    let o_pre: String = old_ch[..pre].iter().collect();
    let o_mid: String = old_ch[pre..old_ch.len() - suf].iter().collect();
    let o_suf: String = old_ch[old_ch.len() - suf..].iter().collect();
    let n_pre: String = new_ch[..pre].iter().collect();
    let n_mid: String = new_ch[pre..new_ch.len() - suf].iter().collect();
    let n_suf: String = new_ch[new_ch.len() - suf..].iter().collect();

    let o_html = if o_mid.is_empty() {
        esc(old_s)
    } else {
        format!(
            "{}<mark class=\"diff-word-del\">{}</mark>{}",
            esc(&o_pre),
            esc(&o_mid),
            esc(&o_suf)
        )
    };
    let n_html = if n_mid.is_empty() {
        esc(new_s)
    } else {
        format!(
            "{}<mark class=\"diff-word-add\">{}</mark>{}",
            esc(&n_pre),
            esc(&n_mid),
            esc(&n_suf)
        )
    };
    (o_html, n_html)
}

/// Renders a unified or side-by-side split diff table with `.hl-*` syntax highlighting.
pub fn render_diff_table(patch: &str, file_path: Option<&str>, split: bool) -> Element {
    render_diff_table_interactive(patch, file_path, split, None)
}

/// Renders a diff table with optional clickable `+` gutter buttons for inline comments (`(line, side)`).
pub fn render_diff_table_interactive(
    patch: &str,
    file_path: Option<&str>,
    split: bool,
    on_comment_line: Option<EventHandler<(u32, String)>>,
) -> Element {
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
        let mut word_overrides: Vec<Option<String>> = vec![None; rows.len()];
        let mut idx = 0usize;
        while idx < rows.len() {
            if rows[idx].0 == "del" {
                let d_start = idx;
                while idx < rows.len() && rows[idx].0 == "del" {
                    idx += 1;
                }
                let a_start = idx;
                while idx < rows.len() && rows[idx].0 == "add" {
                    idx += 1;
                }
                let pairs = (a_start - d_start).min(idx - a_start);
                for k in 0..pairs {
                    let (oh, nh) = word_diff_html_pair(&rows[d_start + k].4, &rows[a_start + k].4);
                    word_overrides[d_start + k] = Some(oh);
                    word_overrides[a_start + k] = Some(nh);
                }
            } else {
                idx += 1;
            }
        }
        return rsx! {
            div { class: "diff-body",
                table { class: "diff-table",
                    tbody {
                        for (row_i, (kind, o, n, sign, text)) in rows.into_iter().enumerate() {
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
                                    let hl = word_overrides[row_i]
                                        .clone()
                                        .unwrap_or_else(|| highlight_line(&text, lang));
                                    let comment_target = if kind == "del" {
                                        o.parse::<u32>().ok().map(|ln| (ln, "old".to_owned()))
                                    } else {
                                        n.parse::<u32>().ok().map(|ln| (ln, "new".to_owned()))
                                    };
                                    rsx! {
                                        tr { class: "{cls}",
                                            td { class: "diff-ln", "{o}" }
                                            td { class: "diff-ln", "{n}" }
                                            td { class: "diff-code",
                                                if let (Some(cb), Some((ln, side))) = (on_comment_line, comment_target) {
                                                    button {
                                                        r#type: "button",
                                                        class: "diff-add-comment-btn",
                                                        title: "Comment on line {ln} ({side})",
                                                        onclick: move |_| cb.call((ln, side.clone())),
                                                        "+"
                                                    }
                                                }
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
                                let (lhl, rhl) = if lk == "del" && rk == "add" {
                                    word_diff_html_pair(&lt, &rt)
                                } else {
                                    (
                                        if lk != "empty" {
                                            highlight_line(&lt, lang)
                                        } else {
                                            String::new()
                                        },
                                        if rk != "empty" {
                                            highlight_line(&rt, lang)
                                        } else {
                                            String::new()
                                        },
                                    )
                                };
                                let lo_num = lo.parse::<u32>().ok();
                                let rn_num = rn.parse::<u32>().ok();
                                rsx! {
                                    tr {
                                        td { class: "diff-ln {lcls}", "{lo}" }
                                        td { class: "diff-code {lcls}",
                                            if lk != "empty" {
                                                if let (Some(cb), Some(ln)) = (on_comment_line, lo_num) {
                                                    button {
                                                        r#type: "button",
                                                        class: "diff-add-comment-btn",
                                                        title: "Comment on old line {ln}",
                                                        onclick: move |_| cb.call((ln, "old".to_owned())),
                                                        "+"
                                                    }
                                                }
                                                span { class: "diff-sign", "{lsign}" }
                                                span { dangerous_inner_html: "{lhl}" }
                                            }
                                        }
                                        td { class: "diff-ln diff-mid-sep {rcls}", "{rn}" }
                                        td { class: "diff-code {rcls}",
                                            if rk != "empty" {
                                                if let (Some(cb), Some(ln)) = (on_comment_line, rn_num) {
                                                    button {
                                                        r#type: "button",
                                                        class: "diff-add-comment-btn",
                                                        title: "Comment on new line {ln}",
                                                        onclick: move |_| cb.call((ln, "new".to_owned())),
                                                        "+"
                                                    }
                                                }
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

#[cfg(test)]
mod route_tests {
    use super::*;

    #[test]
    fn parses_canonical_veco_urls_for_history_navigation() {
        assert_eq!(parse_veco_url("/"), VecoRoute::Root);
        assert_eq!(
            parse_veco_url("/bresilla/roc"),
            VecoRoute::RepoTab {
                repo: "bresilla/roc".to_owned(),
                tab: RepoTab::Code
            }
        );
        assert_eq!(
            parse_veco_url("/org/team/app/-/docs/arch/storage"),
            VecoRoute::RepoDocs {
                repo: "org/team/app".to_owned(),
                slug: Some("arch/storage".to_owned())
            }
        );
        assert_eq!(
            parse_veco_url("/bresilla/roc/-/blob/develop/src/main.rs"),
            VecoRoute::RepoBlob {
                repo: "bresilla/roc".to_owned(),
                git_ref: "develop".to_owned(),
                path: "src/main.rs".to_owned()
            }
        );
        assert_eq!(
            parse_veco_url("/org/team/project/-/blob/feature%2Fa/docs/First%20steps.md#install"),
            VecoRoute::RepoBlob {
                repo: "org/team/project".to_owned(),
                git_ref: "feature/a".to_owned(),
                path: "docs/First steps.md".to_owned(),
            }
        );
        assert_eq!(
            parse_veco_url("/bresilla/roc/-/graph"),
            VecoRoute::RepoTab {
                repo: "bresilla/roc".to_owned(),
                tab: RepoTab::Graph
            }
        );
        let id = "67e3ac56-2434-41d5-a8fe-8cd617b7c604";
        assert_eq!(
            parse_veco_url(&format!("/-/snippets/{id}")),
            VecoRoute::Page(VecoPage::Snippet(id.into()))
        );
        assert_eq!(
            parse_veco_url("/u/bresilla"),
            VecoRoute::Page(VecoPage::User("bresilla".to_owned()))
        );
        assert_eq!(
            parse_veco_url("/org/termworks/settings"),
            VecoRoute::Page(VecoPage::OrgSettings("termworks".to_owned()))
        );
        assert_eq!(
            parse_veco_url("/radicle"),
            VecoRoute::Page(VecoPage::RadicleHub)
        );
        assert_eq!(
            parse_veco_url("/radicle/rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5"),
            VecoRoute::Page(VecoPage::RadicleRepo(
                "rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5".to_owned()
            ))
        );
    }

    #[test]
    fn topology_nid_never_prepends_rad_prefix_and_did_hue_is_stable() {
        let nid = "z6MkrLMMsiPWUcNPHcRajuMi9mDfYckSoJyPwwnknocNYPm7";
        let formatted = visuals::format_topology_nid(nid);
        assert!(!formatted.starts_with("rad:"));
        assert!(formatted.starts_with("z6MkrL"));
        assert_eq!(
            radicle_explorer::did_hue(nid),
            radicle_explorer::did_hue(nid)
        );
    }
}
