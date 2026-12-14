//! Access keys management page: one-time secret banner, create key drawer, filter toggles, and keys table.

use crate::protocol::CreateAccessKeyReq;
use crate::state::{LoadState, SiloStore};
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn KeysView(
    transport: BrowserTransport,
    mut store: Signal<SiloStore>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut key_name = use_signal(String::new);
    let mut key_description = use_signal(String::new);
    let mut key_access = use_signal(String::new);
    let mut key_secret = use_signal(String::new);
    let mut key_expiry = use_signal(String::new);
    let mut creating = use_signal(|| false);

    let current = store.read().clone();
    let visible = current.visible_keys();

    rsx! {
        PageBand {
            title: "Access Keys".to_owned(),
            icon: "key".to_owned(),
            summary: Some(rsx! {
                Badge { label: format!("{} keys", visible.len()), tone: StatusTone::None }
            }),
        }

        if let Some(created) = &current.last_created_key {
            div { class: "cred-banner",
                div { class: "top",
                    h4 { "Access key created — save the secret key now (shown once)" }
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| store.write().last_created_key = None,
                        "dismiss"
                    }
                }
                div { class: "cred-row",
                    span { "Access key:" }
                    code { "{created.access_key_id}" }
                    CopyButton { text: created.access_key_id.clone(), title: "Copy access key".to_owned() }
                }
                div { class: "cred-row",
                    span { "Secret key:" }
                    code { "{created.secret_access_key}" }
                    CopyButton { text: created.secret_access_key.clone(), title: "Copy secret key".to_owned() }
                }
            }
        }

        details { class: "reveal",
            summary {
                Icon { name: "plus".to_owned(), size: 16 }
                "Create access key"
            }
            div { class: "panel",
                div { class: "fields",
                    label { "name (optional)" }
                    input {
                        placeholder: "e.g. restic-backup",
                        value: "{key_name}",
                        oninput: move |e| key_name.set(e.value()),
                    }
                    label { "description" }
                    input {
                        placeholder: "optional description",
                        value: "{key_description}",
                        oninput: move |e| key_description.set(e.value()),
                    }
                    label { "access key (optional)" }
                    input {
                        placeholder: "leave blank to auto-generate",
                        value: "{key_access}",
                        oninput: move |e| key_access.set(e.value()),
                    }
                    label { "secret key (optional)" }
                    input {
                        r#type: "password",
                        autocomplete: "new-password",
                        placeholder: "leave blank to auto-generate",
                        value: "{key_secret}",
                        oninput: move |e| key_secret.set(e.value()),
                    }
                    label { "expiry" }
                    input {
                        placeholder: "optional, e.g. 30d or 2027-01-01T00:00:00Z",
                        value: "{key_expiry}",
                        oninput: move |e| key_expiry.set(e.value()),
                    }
                    span {}
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "small",
                                disabled: creating(),
                                onclick: move |_| {
                                    creating.set(true);
                                    let client = c.clone();
                                    let req = CreateAccessKeyReq {
                                        name: key_name().trim().to_owned(),
                                        description: key_description().trim().to_owned(),
                                        access_key: Some(key_access().trim().to_owned()).filter(|s| !s.is_empty()),
                                        secret_key: Some(key_secret().trim().to_owned()).filter(|s| !s.is_empty()),
                                        expiry: Some(key_expiry().trim().to_owned()).filter(|s| !s.is_empty()),
                                        scopes: Vec::new(),
                                        ttl_seconds: None,
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_key(&client, req).await {
                                            Ok(created) => {
                                                key_name.set(String::new());
                                                key_description.set(String::new());
                                                key_access.set(String::new());
                                                key_secret.set(String::new());
                                                key_expiry.set(String::new());
                                                on_flash.call(Flash::success(format!("created access key {}", created.access_key_id)));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                        creating.set(false);
                                    });
                                },
                                if creating() { "Creating…" } else { "Create access key" }
                            }
                        }
                    }
                }
            }
        }

        div { class: "tb",
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: current.show_revoked_keys,
                    onchange: move |_| {
                        let mut w = store.write();
                        w.show_revoked_keys = !w.show_revoked_keys;
                    }
                }
                "Show revoked keys"
            }
            label { class: "check",
                input {
                    r#type: "checkbox",
                    checked: current.show_ephemeral_keys,
                    onchange: move |_| {
                        let mut w = store.write();
                        w.show_ephemeral_keys = !w.show_ephemeral_keys;
                    }
                }
                "Show ephemeral keys"
            }
        }

        section { class: "set",
            h3 { "Service & Access Keys" }
            div {
                match &current.keys {
                    LoadState::Error(e) => rsx! { div { class: "warn-note", "access keys: {e}" } },
                    LoadState::Idle | LoadState::Loading => rsx! { div { class: "empty mute", "Loading access keys…" } },
                    LoadState::Ready(_) => rsx! {
                        if visible.is_empty() {
                            div { class: "empty", "no access keys yet" }
                        } else {
                            table {
                                thead {
                                    tr {
                                        th { "access key" }
                                        th { "owner" }
                                        th { "name" }
                                        th { "status" }
                                        th { "expires" }
                                        th { class: "num", "" }
                                    }
                                }
                                tbody {
                                    for k in visible {
                                        {
                                            let ak = k.access_key_id.clone();
                                            let c = transport.clone();
                                            let display_name = if !k.name.is_empty() {
                                                k.name.as_str()
                                            } else if !k.description.is_empty() {
                                                k.description.as_str()
                                            } else {
                                                "—"
                                            };
                                            let (status_label, status_tone) = if k.revoked {
                                                ("revoked", StatusTone::Fail)
                                            } else if k.ephemeral {
                                                ("ephemeral", StatusTone::Warn)
                                            } else {
                                                ("active", StatusTone::Ok)
                                            };
                                            let owner = if k.owner_sub.is_empty() { "—" } else { k.owner_sub.as_str() };
                                            rsx! {
                                                tr {
                                                    td { code { "{k.access_key_id}" } }
                                                    td { "{owner}" }
                                                    td { "{display_name}" }
                                                    td { Badge { label: status_label, tone: status_tone } }
                                                    td { class: "mute", "{k.expires_at.as_deref().unwrap_or(\"never\")}" }
                                                    td { class: "num",
                                                        span { class: "actions",
                                                            if !k.revoked {
                                                                ConfirmButton {
                                                                    label: "Revoke".to_owned(),
                                                                    on_confirm: move |_| {
                                                                        let client = c.clone();
                                                                        let id = ak.clone();
                                                                        spawn(async move {
                                                                            let mut st = store.read().clone();
                                                                            match st.revoke_key(&client, id).await {
                                                                                Ok(res) => on_flash.call(Flash::success(res.message)),
                                                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                                                            }
                                                                            store.set(st);
                                                                        });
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
                    },
                }
            }
        }
    }
}
