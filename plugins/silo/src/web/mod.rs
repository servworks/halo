//! Dioxus web plugin and views for the `silo` (S3 object storage) app.

mod buckets;
mod cluster;
mod keys;
mod object_detail;
mod objects;
mod settings;

use crate::state::{BucketTab, SiloStore};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Icon, PageBand, SshKeysPanel},
    web::{BrowserTransport, HaloWebPlugin, WebHost},
};
use halo_protocol::{Flash, PluginManifest, SessionInfo};

pub struct SiloWebPlugin;

impl HaloWebPlugin for SiloWebPlugin {
    fn id(&self) -> &'static str {
        "silo"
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
        crate::nav_tabs_for_session(session)
    }

    fn account_tabs(&self, is_admin: bool) -> Vec<(String, String)> {
        if is_admin {
            vec![
                ("keys".to_owned(), "Access Keys".to_owned()),
                ("ssh".to_owned(), "SSH Keys".to_owned()),
            ]
        } else {
            vec![("ssh".to_owned(), "SSH Keys".to_owned())]
        }
    }

    fn render(&self, host: WebHost, on_flash: EventHandler<Flash>) -> Element {
        let session_loaded = host.session.is_some();
        let is_admin = host
            .session
            .as_ref()
            .is_some_and(|s| s.is_admin || s.identity.is_admin_for("silo"));
        let can_write = host
            .session
            .as_ref()
            .is_some_and(|s| s.is_admin || s.identity.can_write_silo());
        let can_read = host
            .session
            .as_ref()
            .is_some_and(|s| s.is_admin || s.identity.can_read_silo());
        rsx! {
            SiloView {
                transport: host.transport,
                active_tab: host.active_tab,
                nav_seq: host.nav_seq,
                session_loaded,
                is_admin,
                can_write,
                can_read,
                on_flash,
            }
        }
    }
}

pub(crate) fn box_card(title: &str, icon: &str, body: Element) -> Element {
    rsx! {
        div { class: "box",
            div { class: "bh",
                Icon { name: icon.to_owned(), size: 15 }
                b { "{title}" }
            }
            div { class: "bb", {body} }
        }
    }
}

#[component]
pub fn SiloView(
    transport: BrowserTransport,
    active_tab: String,
    nav_seq: u64,
    session_loaded: bool,
    is_admin: bool,
    can_write: bool,
    can_read: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut store = use_signal(SiloStore::default);
    let mut overview_booted = use_signal(|| false);
    let mut last_nav_seq = use_signal(|| nav_seq);
    let mut cluster_loaded = use_signal(|| false);
    let mut keys_loaded = use_signal(|| false);

    // Load overview once session grants read permission.
    let t_ov = transport.clone();
    use_effect(use_reactive(
        (&session_loaded, &can_read),
        move |(loaded, read)| {
            if loaded && read && !overview_booted() {
                overview_booted.set(true);
                let c = t_ov.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.load_overview(&c).await;
                    store.set(st);
                });
            }
        },
    ));

    // Load cluster or access keys lazily when entering admin tabs.
    let t_tab = transport.clone();
    use_effect(use_reactive(
        (&active_tab, &is_admin),
        move |(tab, admin)| {
            if tab == "cluster" && admin && !cluster_loaded() {
                cluster_loaded.set(true);
                let c = t_tab.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.load_cluster(&c).await;
                    store.set(st);
                });
            } else if tab == "keys" && admin && !keys_loaded() {
                keys_loaded.set(true);
                let c = t_tab.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.load_keys(&c).await;
                    store.set(st);
                });
            }
        },
    ));

    // Clicking the Buckets top-nav resets nested bucket/object drill-down.
    let t_nav = transport.clone();
    use_effect(use_reactive((&nav_seq, &active_tab), move |(seq, tab)| {
        if seq != last_nav_seq() {
            last_nav_seq.set(seq);
            if tab == "buckets" {
                let mut w = store.write();
                w.active_bucket = None;
                w.active_object = None;
                w.active_object_version = None;
                w.share_link = None;
                drop(w);
                if can_read {
                    let c = t_nav.clone();
                    spawn(async move {
                        let mut st = store.read().clone();
                        st.load_overview(&c).await;
                        store.set(st);
                    });
                }
            } else if tab == "cluster" && is_admin {
                let c = t_nav.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.load_cluster(&c).await;
                    store.set(st);
                });
            } else if tab == "keys" && is_admin {
                let c = t_nav.clone();
                spawn(async move {
                    let mut st = store.read().clone();
                    st.load_keys(&c).await;
                    store.set(st);
                });
            }
        }
    }));

    if !session_loaded {
        return rsx! { div { class: "card empty mute", "Loading session…" } };
    }

    if !can_read && active_tab != "ssh" {
        return rsx! {
            PageBand { title: "Forbidden".to_owned(), icon: "lock".to_owned() }
            div { class: "card empty", "storage access requires a signed-in storage role" }
        };
    }

    let current = store.read().clone();

    if active_tab == "ssh" {
        return rsx! {
            PageBand { title: "SSH Keys".to_owned(), icon: "key".to_owned() }
            SshKeysPanel { transport: transport.clone(), on_flash }
        };
    }

    if active_tab == "keys" {
        if !is_admin {
            return rsx! {
                PageBand { title: "Forbidden".to_owned(), icon: "lock".to_owned() }
                div { class: "card empty", "only storage admins on gate.bresilla.com may do that" }
            };
        }
        return rsx! {
            keys::KeysView {
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if active_tab == "cluster" {
        if !is_admin {
            return rsx! {
                PageBand { title: "Forbidden".to_owned(), icon: "lock".to_owned() }
                div { class: "card empty", "only storage admins on gate.bresilla.com may do that" }
            };
        }
        return rsx! {
            cluster::ClusterView {
                transport: transport.clone(),
                store,
                on_flash,
            }
        };
    }

    if let Some(active_bucket) = current.active_bucket.clone() {
        if let Some(active_key) = current.active_object.clone() {
            return rsx! {
                object_detail::ObjectDetailView {
                    transport: transport.clone(),
                    store,
                    bucket: active_bucket,
                    object_key: active_key,
                    is_admin,
                    can_write,
                    on_flash,
                }
            };
        }
        if current.active_bucket_tab == BucketTab::Settings {
            if !is_admin {
                return rsx! {
                    PageBand { title: "Forbidden".to_owned(), icon: "lock".to_owned() }
                    div { class: "card empty", "only storage admins on gate.bresilla.com may do that" }
                };
            }
            return rsx! {
                settings::BucketSettingsView {
                    transport: transport.clone(),
                    store,
                    bucket: active_bucket,
                    on_flash,
                }
            };
        }
        return rsx! {
            objects::BucketObjectsView {
                transport: transport.clone(),
                store,
                bucket: active_bucket,
                is_admin,
                can_write,
                on_flash,
            }
        };
    }

    rsx! {
        buckets::BucketsOverviewView {
            transport: transport.clone(),
            store,
            is_admin,
            on_flash,
        }
    }
}
