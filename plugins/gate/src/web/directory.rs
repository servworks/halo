//! Kanidm directory views: People, Groups, OAuth2 Clients, and Service Accounts.

use super::cred_badge;
use crate::protocol::{
    AddRedirectUrlReq, CreateGroupReq, CreateOAuth2Req, CreatePersonReq, CreateSaReq,
    CreateSaTokenReq, GateSnapshot, IdGroup, IdPerson, IdServiceAccount, OAuth2Client,
    PersonSshKeyReq, UpdateGroupReq, UpdatePersonReq,
};
use crate::state::GateStore;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub(crate) fn PersonsListView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    initial_open_drawer: bool,
    on_select: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut person_q = use_signal(String::new);
    let mut status_filter = use_signal(|| "all".to_owned());
    let mut show_drawer = use_signal(move || initial_open_drawer);
    let mut p_name = use_signal(String::new);
    let mut p_display = use_signal(String::new);
    let mut p_mail = use_signal(String::new);

    let q = person_q().trim().to_lowercase();
    let sf = status_filter();
    let shown: Vec<_> = snap
        .persons
        .iter()
        .filter(|p| {
            let status_ok = match sf.as_str() {
                "passkey" => {
                    p.credential_type == "passkey" || p.credential_type == "attested_passkey"
                }
                "unenrolled" => p.credential_type == "none" || p.credential_type.is_empty(),
                "locked" => p.locked,
                _ => true,
            };
            status_ok
                && (q.is_empty()
                    || format!(
                        "{} {} {} {}",
                        p.name,
                        p.display_name,
                        p.mail.join(" "),
                        p.groups.join(" ")
                    )
                    .to_lowercase()
                    .contains(&q))
        })
        .collect();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "user".to_owned(), size: 20 }
                span { "People ({shown.len()})" }
            }
            div { class: "id-actions",
                halo_plugin::kit::FilterField {
                    placeholder: "Filter people…",
                    value: "{person_q}",
                    on_filter: move |value| person_q.set(value),
                }
                div { class: "seg",
                    for (id, lbl) in [("all", "All"), ("passkey", "Passkey"), ("unenrolled", "Unenrolled"), ("locked", "Locked")] {
                        button {
                            r#type: "button",
                            aria_pressed: status_filter() == id,
                            class: if status_filter() == id { "on" } else { "" },
                            onclick: move |_| status_filter.set(id.to_owned()),
                            "{lbl}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "id-btn primary",
                    onclick: move |_| show_drawer.set(!show_drawer()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New person" }
                }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Create Person" }
                    button {
                        r#type: "button",
                        class: "iconbtn",
                        aria_label: "Close form",
                        onclick: move |_| show_drawer.set(false),
                        Icon { name: "x".to_owned(), size: 14 }
                    }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Username" }
                            input { placeholder: "alice", value: "{p_name}", oninput: move |e| p_name.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Display name" }
                            input { placeholder: "Alice Smith", value: "{p_display}", oninput: move |e| p_display.set(e.value()) }
                        }
                        div { class: "id-field span2",
                            label { "Email (optional)" }
                            input { placeholder: "alice@bresilla.com", value: "{p_mail}", oninput: move |e| p_mail.set(e.value()) }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = CreatePersonReq {
                                            name: p_name().trim().to_owned(),
                                            display_name: p_display().trim().to_owned(),
                                            mail: Some(p_mail().trim().to_owned()).filter(|s| !s.is_empty()),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_person(&client, req).await {
                                                Ok(r) => {
                                                    p_name.set(String::new());
                                                    p_display.set(String::new());
                                                    p_mail.set(String::new());
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create person"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            if shown.is_empty() {
                EmptyState {
                    icon: "user".to_owned(),
                    title: "No matching people".to_owned(),
                    hint: "Adjust your search query or status filter.".to_owned(),
                }
            } else {
                for p in shown {
                    {
                        let pname = p.name.clone();
                        let (clabel, ctone) = cred_badge(&p.credential_type);
                        rsx! {
                            div { class: "id-row open-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{p.display_name}" }
                                        span { class: "id-mono mute", "@{p.name}" }
                                        Badge { label: clabel, tone: ctone }
                                        if p.locked { Badge { label: "locked", tone: StatusTone::Fail } }
                                    }
                                    div { class: "id-row-sub",
                                        if !p.mail.is_empty() { span { "{p.mail.join(\", \")}" } }
                                        span { "{p.groups.len()} groups · {p.passkey_count} passkeys · {p.ssh_keys.len()} SSH keys · {p.sessions.len()} sessions" }
                                    }
                                }
                                button {
                                    r#type: "button",
                                    class: "id-btn row-target",
                                    onclick: move |_| on_select.call(pname.clone()),
                                    "Manage"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn PersonDetailView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    person: IdPerson,
    is_admin: bool,
    on_back: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut edit_disp = use_signal(|| person.display_name.clone());
    let mut edit_legal = use_signal(|| person.legal_name.clone().unwrap_or_default());
    let mut edit_mail = use_signal(|| person.mail.join(", "));
    let mut add_grp_name = use_signal(String::new);
    let mut reset_ttl = use_signal(|| 86_400u64);
    let mut ssh_tag = use_signal(String::new);
    let mut ssh_pubkey = use_signal(String::new);

    let (clabel, ctone) = cred_badge(&person.credential_type);
    let is_locked = person.locked;
    let p_save = person.name.clone();
    let p_reset = person.name.clone();
    let p_lock = person.name.clone();
    let p_del = person.name.clone();
    let p_addg = person.name.clone();
    let p_add_ssh = person.name.clone();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "user".to_owned(), size: 20 }
                span { "{person.display_name}" }
                Badge { label: clabel, tone: ctone }
                if is_locked { Badge { label: "locked", tone: StatusTone::Fail } }
            }
            div { class: "id-actions",
                button { r#type: "button", class: "id-btn", onclick: move |_| on_back.call(()), "← Back" }
                if is_admin {
                    div { class: "seg",
                        for (secs, lbl) in [(3600u64, "1h"), (86_400, "24h"), (604_800, "7d")] {
                            button {
                                r#type: "button",
                                class: if reset_ttl() == secs { "on" } else { "" },
                                onclick: move |_| reset_ttl.set(secs),
                                "{lbl}"
                            }
                        }
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let nm = p_reset.clone();
                                    let ttl = reset_ttl();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.create_reset_token(&client, &nm, ttl).await {
                                            Ok(r) => on_flash.call(Flash::success(format!("Generated {}", r.label))),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                Icon { name: "key".to_owned(), size: 14 }
                                span { "Create enroll link" }
                            }
                        }
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn",
                                onclick: move |_| {
                                    let client = c.clone();
                                    let nm = p_lock.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.set_person_lock(&client, &nm, !is_locked).await {
                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                if is_locked { "Unlock" } else { "Lock" }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head",
                span { "Profile" }
                span { class: "id-mono mute", "{person.spn} · {person.uuid}" }
            }
            div { class: "id-box-body",
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Display name" }
                            input { value: "{edit_disp}", oninput: move |e| edit_disp.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Legal name" }
                            input { value: "{edit_legal}", oninput: move |e| edit_legal.set(e.value()) }
                        }
                        div { class: "id-field span2",
                            label { "Email(s) (comma-separated)" }
                            input { placeholder: "a@b.com, c@d.com", value: "{edit_mail}", oninput: move |e| edit_mail.set(e.value()) }
                        }
                    }
                    if is_admin {
                        div { class: "id-actions",
                            {
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "id-btn primary",
                                        onclick: move |_| {
                                            let mails: Vec<String> = edit_mail()
                                                .split(',')
                                                .map(|s| s.trim().to_owned())
                                                .filter(|s| !s.is_empty())
                                                .collect();
                                            let req = UpdatePersonReq {
                                                display_name: Some(edit_disp().trim().to_owned()).filter(|s| !s.is_empty()),
                                                legal_name: Some(edit_legal().trim().to_owned()),
                                                mail: mails,
                                            };
                                            let client = c.clone();
                                            let nm = p_save.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.update_person(&client, nm, req).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save profile"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head", span { "Groups ({person.groups.len()})" } }
            div { class: "id-box-body",
                div { class: "id-chips",
                    for g in &person.groups {
                        {
                            let g_rm = g.clone();
                            let p_rm = person.name.clone();
                            let c = transport.clone();
                            rsx! {
                                span { class: "id-chip",
                                    "{g}"
                                    if is_admin {
                                        button {
                                            r#type: "button",
                                            class: "iconbtn",
                                            title: "Remove from {g}",
                                            onclick: move |_| {
                                                let client = c.clone();
                                                let grp = g_rm.clone();
                                                let mem = p_rm.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.remove_group_member(&client, &grp, &mem).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                            "×"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if is_admin {
                    div { class: "row",
                        select {
                            value: "{add_grp_name}",
                            onchange: move |e| add_grp_name.set(e.value()),
                            option { value: "", "Add to group…" }
                            for g in &snap.groups {
                                option { value: "{g.name}", "{g.name}" }
                            }
                        }
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn",
                                    onclick: move |_| {
                                        let grp = add_grp_name();
                                        if grp.is_empty() { return; }
                                        let client = c.clone();
                                        let mem = p_addg.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.add_group_member(&client, &grp, mem).await {
                                                Ok(r) => {
                                                    add_grp_name.set(String::new());
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Add"
                                }
                            }
                        }
                    }
                }
            }
        }

        // SSH Keys CRUD
        div { class: "id-box",
            div { class: "id-box-head",
                span { Icon { name: "key".to_owned(), size: 15 } "SSH Keys ({person.ssh_keys.len()})" }
            }
            if person.ssh_keys.is_empty() {
                EmptyState {
                    icon: "key".to_owned(),
                    title: "No SSH keys".to_owned(),
                    hint: "Add an OpenSSH key below to attach it to this person's directory entry.".to_owned(),
                }
            } else {
                for k in &person.ssh_keys {
                    {
                        let tag = k.title.clone();
                        let pname = person.name.clone();
                        let copy_val = k.public_key.clone().unwrap_or_else(|| k.fingerprint.clone());
                        let c = transport.clone();
                        rsx! {
                            div { class: "id-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{k.title}" }
                                        Badge { label: k.key_type.clone(), tone: StatusTone::None }
                                    }
                                    div { class: "id-row-sub",
                                        code { class: "id-mono", "{k.fingerprint}" }
                                        CopyButton { text: copy_val, title: "Copy public key".to_owned() }
                                    }
                                }
                                if is_admin {
                                    ConfirmButton {
                                        label: "Delete".to_owned(),
                                        on_confirm: move |_| {
                                            let client = c.clone();
                                            let nm = pname.clone();
                                            let tg = tag.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.delete_person_ssh_key(&client, &nm, &tg).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if is_admin {
                div { class: "id-box-body",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Tag" }
                            input { placeholder: "laptop", value: "{ssh_tag}", oninput: move |e| ssh_tag.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "OpenSSH public key" }
                            input { placeholder: "ssh-ed25519 AAAA...", value: "{ssh_pubkey}", oninput: move |e| ssh_pubkey.set(e.value()) }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = PersonSshKeyReq {
                                            tag: ssh_tag().trim().to_owned(),
                                            pubkey: ssh_pubkey().trim().to_owned(),
                                        };
                                        let client = c.clone();
                                        let nm = p_add_ssh.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.add_person_ssh_key(&client, &nm, req).await {
                                                Ok(r) => {
                                                    ssh_tag.set(String::new());
                                                    ssh_pubkey.set(String::new());
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    Icon { name: "plus".to_owned(), size: 14 }
                                    span { "Add SSH key" }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Active Kanidm Sessions
        div { class: "id-box",
            div { class: "id-box-head",
                span { Icon { name: "activity".to_owned(), size: 15 } "Active Sessions ({person.sessions.len()})" }
            }
            if person.sessions.is_empty() {
                EmptyState {
                    icon: "activity".to_owned(),
                    title: "No active sessions".to_owned(),
                    hint: "Active sign-in sessions appear here.".to_owned(),
                }
            } else {
                for sess in &person.sessions {
                    div { class: "id-row",
                        div { class: "id-row-info",
                            div { class: "id-row-title",
                                code { class: "id-mono", "{sess.id}" }
                                Badge {
                                    label: sess.scope.clone(),
                                    tone: if sess.scope == "privileged" { StatusTone::Warn } else { StatusTone::None },
                                }
                            }
                            div { class: "id-row-sub",
                                span { "{sess.label}" }
                                if !sess.issued_at.is_empty() { span { "· issued {sess.issued_at}" } }
                                if let Some(exp) = &sess.expiry { span { "· expires {exp}" } }
                            }
                        }
                    }
                }
            }
        }

        if is_admin {
            div { class: "id-box danger",
                div { class: "id-box-head", span { "Danger Zone" } }
                div { class: "id-row",
                    span { "Move {person.name} to recycle bin" }
                    {
                        let c = transport.clone();
                        rsx! {
                            ConfirmButton {
                                label: "Delete person".to_owned(),
                                on_confirm: move |_| {
                                    let client = c.clone();
                                    let nm = p_del.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.delete_person(&client, &nm).await {
                                            Ok(r) => {
                                                on_back.call(());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn GroupsListView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    initial_open_drawer: bool,
    on_select: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut group_cat = use_signal(|| "all".to_owned());
    let mut group_q = use_signal(String::new);
    let mut show_drawer = use_signal(move || initial_open_drawer);
    let mut g_name = use_signal(String::new);
    let mut g_desc = use_signal(String::new);

    let q = group_q().trim().to_lowercase();
    let cat = group_cat();
    let shown: Vec<_> = snap
        .groups
        .iter()
        .filter(|g| {
            (cat == "all" || GateStore::group_category(&g.name) == cat)
                && (q.is_empty()
                    || g.name.to_lowercase().contains(&q)
                    || g.description.to_lowercase().contains(&q))
        })
        .collect();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "users".to_owned(), size: 20 }
                span { "Groups ({shown.len()})" }
            }
            div { class: "id-actions",
                halo_plugin::kit::FilterField {
                    placeholder: "Filter groups…",
                    value: "{group_q}",
                    on_filter: move |value| group_q.set(value),
                }
                div { class: "seg",
                    for (id, lbl) in [("all", "All"), ("site", "Site"), ("custom", "Custom"), ("system", "System")] {
                        button {
                            r#type: "button",
                            class: if group_cat() == id { "on" } else { "" },
                            onclick: move |_| group_cat.set(id.to_owned()),
                            "{lbl}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "id-btn primary",
                    onclick: move |_| show_drawer.set(!show_drawer()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New group" }
                }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Create Group" }
                    button { r#type: "button", class: "iconbtn", aria_label: "Close form", onclick: move |_| show_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Name" }
                            input { placeholder: "dev_team", value: "{g_name}", oninput: move |e| g_name.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Description" }
                            input { value: "{g_desc}", oninput: move |e| g_desc.set(e.value()) }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = CreateGroupReq {
                                            name: g_name().trim().to_owned(),
                                            description: g_desc().trim().to_owned(),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_group(&client, req).await {
                                                Ok(r) => {
                                                    g_name.set(String::new());
                                                    g_desc.set(String::new());
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create group"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            if shown.is_empty() {
                EmptyState { icon: "users".to_owned(), title: "No matching groups".to_owned() }
            } else {
                for g in shown {
                    {
                        let gname = g.name.clone();
                        rsx! {
                            div { class: "id-row open-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{g.name}" }
                                        if g.account_policy_enabled { Badge { label: "policy", tone: StatusTone::Ok } }
                                    }
                                    div { class: "id-row-sub",
                                        span { "{g.members.len()} member(s)" }
                                        if !g.description.is_empty() { span { "· {g.description}" } }
                                    }
                                }
                                button { r#type: "button", class: "id-btn row-target", onclick: move |_| on_select.call(gname.clone()), "Manage" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn GroupDetailView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    group: IdGroup,
    on_back: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut add_member_name = use_signal(String::new);
    let mut edit_g_desc = use_signal(|| group.description.clone());
    let mut edit_g_cred = use_signal(|| group.credential_type_minimum.clone().unwrap_or_default());

    let g_add = group.name.clone();
    let g_upd = group.name.clone();
    let g_del = group.name.clone();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "users".to_owned(), size: 20 }
                span { "{group.name}" }
                if group.account_policy_enabled {
                    Badge { label: "account policy", tone: StatusTone::Ok }
                }
            }
            button { r#type: "button", class: "id-btn", onclick: move |_| on_back.call(()), "← Back" }
        }

        div { class: "id-box",
            div { class: "id-box-head", span { "Members ({group.members.len()})" } }
            div { class: "id-box-body",
                div { class: "id-chips",
                    for m in &group.members {
                        {
                            let m_rm = m.clone();
                            let grp_rm = group.name.clone();
                            let c = transport.clone();
                            rsx! {
                                span { class: "id-chip",
                                    "{m}"
                                    button {
                                        r#type: "button",
                                        class: "iconbtn",
                                        aria_label: "Remove {m} from group",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let g = grp_rm.clone();
                                            let mem = m_rm.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.remove_group_member(&client, &g, &mem).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "row",
                    input {
                        list: "gate-members-datalist",
                        placeholder: "Username, service account, or group…",
                        value: "{add_member_name}",
                        oninput: move |e| add_member_name.set(e.value()),
                    }
                    datalist { id: "gate-members-datalist",
                        for p in &snap.persons { option { value: "{p.name}" } }
                        for sa in &snap.service_accounts { option { value: "{sa.name}" } }
                        for g in &snap.groups { option { value: "{g.name}" } }
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let mem = add_member_name().trim().to_owned();
                                    if mem.is_empty() { return; }
                                    let client = c.clone();
                                    let g = g_add.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_group_member(&client, &g, mem).await {
                                            Ok(r) => {
                                                add_member_name.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Add member"
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head", span { "Settings & Account Policy" } }
            div { class: "id-box-body",
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Description" }
                            input { value: "{edit_g_desc}", oninput: move |e| edit_g_desc.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Minimum credential" }
                            select { value: "{edit_g_cred}", onchange: move |e| edit_g_cred.set(e.value()),
                                option { value: "", "Unchanged" }
                                option { value: "any", "any" }
                                option { value: "mfa", "mfa" }
                                option { value: "passkey", "passkey" }
                                option { value: "attested_passkey", "attested_passkey" }
                            }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = UpdateGroupReq {
                                            description: Some(edit_g_desc()),
                                            credential_type_minimum: Some(edit_g_cred()).filter(|s| !s.is_empty()),
                                        };
                                        let client = c.clone();
                                        let g = g_upd.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.update_group(&client, &g, req).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Save group"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box danger",
            div { class: "id-box-head", span { "Danger Zone" } }
            div { class: "id-row",
                span { "Delete group {group.name}" }
                {
                    let c = transport.clone();
                    rsx! {
                        ConfirmButton {
                            label: "Delete group".to_owned(),
                            on_confirm: move |_| {
                                let client = c.clone();
                                let g = g_del.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_group(&client, &g).await {
                                        Ok(r) => {
                                            on_back.call(());
                                            on_flash.call(Flash::success(r.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn OAuth2ListView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    initial_open_drawer: bool,
    on_select: EventHandler<String>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut oauth_q = use_signal(String::new);
    let mut show_drawer = use_signal(move || initial_open_drawer);
    let mut oa_name = use_signal(String::new);
    let mut oa_disp = use_signal(String::new);
    let mut oa_landing = use_signal(String::new);
    let mut oa_public = use_signal(|| false);

    let q = oauth_q().trim().to_lowercase();
    let shown: Vec<_> = snap
        .oauth2_clients
        .iter()
        .filter(|cl| {
            q.is_empty()
                || cl.name.to_lowercase().contains(&q)
                || cl.display_name.to_lowercase().contains(&q)
                || cl.origin_landing.to_lowercase().contains(&q)
        })
        .collect();

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "shield".to_owned(), size: 20 }
                span { "OAuth2 Clients ({shown.len()})" }
            }
            div { class: "id-actions",
                halo_plugin::kit::FilterField {
                    placeholder: "Filter OAuth2 clients…",
                    value: "{oauth_q}",
                    on_filter: move |value| oauth_q.set(value),
                }
                button {
                    r#type: "button",
                    class: "id-btn primary",
                    onclick: move |_| show_drawer.set(!show_drawer()),
                    Icon { name: "plus".to_owned(), size: 14 }
                    span { "New OAuth2 client" }
                }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Create OAuth2 Client" }
                    button { r#type: "button", class: "iconbtn", aria_label: "Close form", onclick: move |_| show_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Client ID" }
                            input { placeholder: "myapp", value: "{oa_name}", oninput: move |e| oa_name.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Display name" }
                            input { placeholder: "My App", value: "{oa_disp}", oninput: move |e| oa_disp.set(e.value()) }
                        }
                        div { class: "id-field span2",
                            label { "Landing URL" }
                            input { placeholder: "https://myapp.bresilla.com", value: "{oa_landing}", oninput: move |e| oa_landing.set(e.value()) }
                        }
                    }
                    label { class: "choice",
                        input { r#type: "checkbox", checked: oa_public(), onchange: move |_| oa_public.set(!oa_public()) }
                        b { "Public client (PKCE only, no client secret)" }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = CreateOAuth2Req {
                                            name: oa_name().trim().to_owned(),
                                            display_name: oa_disp().trim().to_owned(),
                                            origin_landing: oa_landing().trim().to_owned(),
                                            public: oa_public(),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_oauth2(&client, req).await {
                                                Ok(r) => {
                                                    oa_name.set(String::new());
                                                    oa_disp.set(String::new());
                                                    oa_landing.set(String::new());
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create client"
                                }
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            if shown.is_empty() {
                EmptyState { icon: "shield".to_owned(), title: "No matching OAuth2 clients".to_owned() }
            } else {
                for cl in shown {
                    {
                        let cname = cl.name.clone();
                        rsx! {
                            div { class: "id-row open-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{cl.display_name}" }
                                        code { "{cl.name}" }
                                        if cl.pkce_enabled { Badge { label: "PKCE", tone: StatusTone::Ok } }
                                        if cl.prefer_short_username { Badge { label: "short-user", tone: StatusTone::None } }
                                    }
                                    div { class: "id-row-sub",
                                        span { "{cl.origin_landing}" }
                                        span { "· {cl.redirect_urls.len()} redirects · {cl.scope_maps.len()} scope maps · {cl.claim_maps.len()} claim maps" }
                                    }
                                }
                                button { r#type: "button", class: "id-btn row-target", onclick: move |_| on_select.call(cname.clone()), "Configure" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn OAuth2DetailView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    client: OAuth2Client,
    on_back: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut redir_url = use_signal(String::new);
    let mut sm_group = use_signal(String::new);
    let mut sm_scopes = use_signal(|| "openid, profile, email, groups".to_owned());
    let mut cm_claim = use_signal(String::new);
    let mut cm_group = use_signal(String::new);
    let mut cm_values = use_signal(String::new);

    let origin = snap.domain.public_origin.trim_end_matches('/');
    let issuer = format!("{origin}/oauth2/openid/{}", client.name);
    let disc = format!("{issuer}/.well-known/openid-configuration");
    let first_redir = client.redirect_urls.first().cloned().unwrap_or_else(|| {
        format!(
            "{}/oauth2/callback",
            client.origin_landing.trim_end_matches('/')
        )
    });
    let env_snippet = format!(
        "OIDC_ISSUER={issuer}\nOIDC_CLIENT_ID={}\nOIDC_REDIRECT_URL={first_redir}\nOIDC_GROUPS_CLAIM=groups",
        client.name
    );

    let cl_sec = client.name.clone();
    let cl_pkce = client.name.clone();
    let cl_short = client.name.clone();
    let cl_redir = client.name.clone();
    let cl_sm = client.name.clone();
    let cl_cm = client.name.clone();
    let cl_del = client.name.clone();
    let cur_pkce = client.pkce_enabled;
    let cur_short = client.prefer_short_username;

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "shield".to_owned(), size: 20 }
                span { "{client.display_name}" }
                code { "{client.name}" }
            }
            div { class: "id-actions",
                button { r#type: "button", class: "id-btn", onclick: move |_| on_back.call(()), "← Back" }
                {
                    let c = transport.clone();
                    rsx! {
                        button {
                            r#type: "button",
                            class: "id-btn primary",
                            onclick: move |_| {
                                let http = c.clone();
                                let nm = cl_sec.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.reveal_oauth2_secret(&http, &nm).await {
                                        Ok(_) => on_flash.call(Flash::success("Client secret revealed")),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            },
                            Icon { name: "eye".to_owned(), size: 14 }
                            span { "Reveal secret" }
                        }
                    }
                }
            }
        }

        div { class: "id-box",
            div { class: "id-box-head", span { "Endpoints & Security" } }
            div { class: "id-box-body",
                dl { class: "id-kv",
                    dt { "Client ID" }
                    dd { span { class: "id-inline", code { "{client.name}" } CopyButton { text: client.name.clone(), title: "Copy Client ID".to_owned() } } }
                    dt { "Issuer URL" }
                    dd { span { class: "id-inline", code { "{issuer}" } CopyButton { text: issuer.clone(), title: "Copy Issuer URL".to_owned() } } }
                    dt { "Discovery URL" }
                    dd { span { class: "id-inline", code { "{disc}" } CopyButton { text: disc.clone(), title: "Copy Discovery URL".to_owned() } } }
                    dt { "Landing URL" }
                    dd { span { class: "id-inline", code { "{client.origin_landing}" } CopyButton { text: client.origin_landing.clone(), title: "Copy Landing URL".to_owned() } } }
                    dt { "PKCE" }
                    dd {
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn",
                                    onclick: move |_| {
                                        let http = c.clone();
                                        let nm = cl_pkce.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.toggle_oauth2_flag(&http, &nm, "pkce", !cur_pkce).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    if cur_pkce { "Enabled (disable)" } else { "Disabled (enable)" }
                                }
                            }
                        }
                    }
                    dt { "Short username" }
                    dd {
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn",
                                    onclick: move |_| {
                                        let http = c.clone();
                                        let nm = cl_short.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.toggle_oauth2_flag(&http, &nm, "short-username", !cur_short).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    if cur_short { "Enabled (disable)" } else { "Disabled (enable)" }
                                }
                            }
                        }
                    }
                }

                details { class: "id-details",
                    summary { "OIDC Client Env Snippet" }
                    div { class: "id-code-box",
                        pre { class: "id-mono", "{env_snippet}" }
                        CopyButton { text: env_snippet, title: "Copy OIDC env snippet".to_owned() }
                    }
                }
            }
        }

        // Redirect URLs
        div { class: "id-box",
            div { class: "id-box-head", span { "Redirect URLs ({client.redirect_urls.len()})" } }
            for u in &client.redirect_urls {
                {
                    let url_val = u.clone();
                    let cname = client.name.clone();
                    let c = transport.clone();
                    rsx! {
                        div { class: "id-row",
                            span { class: "id-inline",
                                code { class: "id-mono", "{u}" }
                                CopyButton { text: u.clone(), title: "Copy redirect URL".to_owned() }
                            }
                            ConfirmButton {
                                label: "Remove".to_owned(),
                                on_confirm: move |_| {
                                    let http = c.clone();
                                    let nm = cname.clone();
                                    let target = url_val.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.remove_redirect_url(&http, &nm, target).await {
                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                            }
                        }
                    }
                }
            }
            div { class: "id-box-body",
                div { class: "row",
                    input { placeholder: "https://app.bresilla.com/oauth2/callback", value: "{redir_url}", oninput: move |e| redir_url.set(e.value()) }
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let http = c.clone();
                                    let nm = cl_redir.clone();
                                    let req = AddRedirectUrlReq { url: redir_url().trim().to_owned() };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_redirect_url(&http, nm, req).await {
                                            Ok(r) => {
                                                redir_url.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Add redirect URL"
                            }
                        }
                    }
                }
            }
        }

        // Scope Maps CRUD
        div { class: "id-box",
            div { class: "id-box-head", span { "Scope Maps ({client.scope_maps.len()})" } }
            if client.scope_maps.is_empty() {
                EmptyState {
                    icon: "shield".to_owned(),
                    title: "No scope maps configured".to_owned(),
                    hint: "Map a group to OAuth2 scopes below.".to_owned(),
                }
            } else {
                for (grp, scopes) in &client.scope_maps {
                    {
                        let g_edit = grp.clone();
                        let s_edit = scopes.join(", ");
                        let g_del = grp.clone();
                        let cname = client.name.clone();
                        let c = transport.clone();
                        rsx! {
                            div { class: "id-row",
                                div { class: "id-row-info",
                                    div { class: "id-row-title",
                                        b { "{grp}" }
                                        for s in scopes {
                                            span { class: "id-chip", "{s}" }
                                        }
                                    }
                                }
                                div { class: "id-row-side",
                                    button {
                                        r#type: "button",
                                        class: "id-btn",
                                        onclick: move |_| {
                                            sm_group.set(g_edit.clone());
                                            sm_scopes.set(s_edit.clone());
                                        },
                                        "Edit"
                                    }
                                    ConfirmButton {
                                        label: "Delete".to_owned(),
                                        on_confirm: move |_| {
                                            let http = c.clone();
                                            let nm = cname.clone();
                                            let g = g_del.clone();
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.delete_oauth2_scope_map(&http, &nm, &g).await {
                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "id-box-body",
                div { class: "id-form-grid",
                    div { class: "id-field",
                        label { "Group" }
                        input {
                            list: "gate-oauth2-groups",
                            placeholder: "halo_users",
                            value: "{sm_group}",
                            oninput: move |e| sm_group.set(e.value()),
                        }
                    }
                    div { class: "id-field",
                        label { "Scopes (comma or space separated)" }
                        input {
                            placeholder: "openid, profile, email, groups",
                            value: "{sm_scopes}",
                            oninput: move |e| sm_scopes.set(e.value()),
                        }
                    }
                }
                datalist { id: "gate-oauth2-groups",
                    for g in &snap.groups { option { value: "{g.name}" } }
                }
                div { class: "id-actions",
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let grp = sm_group().trim().to_owned();
                                    let scopes: Vec<String> = sm_scopes()
                                        .split([',', ' '])
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    if grp.is_empty() || scopes.is_empty() {
                                        on_flash.call(Flash::error("Group and at least one scope are required"));
                                        return;
                                    }
                                    let http = c.clone();
                                    let nm = cl_sm.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.upsert_oauth2_scope_map(&http, &nm, &grp, scopes).await {
                                            Ok(r) => {
                                                sm_group.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Save scope map"
                            }
                        }
                    }
                }
            }
        }

        // Claim Maps CRUD
        div { class: "id-box",
            div { class: "id-box-head", span { "Claim Maps ({client.claim_maps.len()})" } }
            if client.claim_maps.is_empty() {
                EmptyState {
                    icon: "key".to_owned(),
                    title: "No custom claim maps configured".to_owned(),
                    hint: "Map group memberships to custom JWT claims below.".to_owned(),
                }
            } else {
                for (claim_name, grp_map) in &client.claim_maps {
                    for (grp, vals) in grp_map {
                        {
                            let cl_e = claim_name.clone();
                            let gr_e = grp.clone();
                            let vl_e = vals.join(", ");
                            let cl_d = claim_name.clone();
                            let gr_d = grp.clone();
                            let cname = client.name.clone();
                            let c = transport.clone();
                            rsx! {
                                div { class: "id-row",
                                    div { class: "id-row-info",
                                        div { class: "id-row-title",
                                            code { "{claim_name}" }
                                            span { class: "mute", "←" }
                                            b { "{grp}" }
                                            for v in vals {
                                                span { class: "id-chip", "{v}" }
                                            }
                                        }
                                    }
                                    div { class: "id-row-side",
                                        button {
                                            r#type: "button",
                                            class: "id-btn",
                                            onclick: move |_| {
                                                cm_claim.set(cl_e.clone());
                                                cm_group.set(gr_e.clone());
                                                cm_values.set(vl_e.clone());
                                            },
                                            "Edit"
                                        }
                                        ConfirmButton {
                                            label: "Delete".to_owned(),
                                            on_confirm: move |_| {
                                                let http = c.clone();
                                                let nm = cname.clone();
                                                let clm = cl_d.clone();
                                                let g = gr_d.clone();
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.delete_oauth2_claim_map(&http, &nm, &clm, &g).await {
                                                        Ok(r) => on_flash.call(Flash::success(r.message)),
                                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                                    }
                                                    store.set(st);
                                                });
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "id-box-body",
                div { class: "id-form-grid",
                    div { class: "id-field",
                        label { "Claim name" }
                        input { placeholder: "roles", value: "{cm_claim}", oninput: move |e| cm_claim.set(e.value()) }
                    }
                    div { class: "id-field",
                        label { "Group" }
                        input { list: "gate-oauth2-groups", placeholder: "halo_admins", value: "{cm_group}", oninput: move |e| cm_group.set(e.value()) }
                    }
                    div { class: "id-field span2",
                        label { "Claim values (comma-separated)" }
                        input { placeholder: "admin, gate_admin", value: "{cm_values}", oninput: move |e| cm_values.set(e.value()) }
                    }
                }
                div { class: "id-actions",
                    {
                        let c = transport.clone();
                        rsx! {
                            button {
                                r#type: "button",
                                class: "id-btn primary",
                                onclick: move |_| {
                                    let clm = cm_claim().trim().to_owned();
                                    let grp = cm_group().trim().to_owned();
                                    let vals: Vec<String> = cm_values()
                                        .split(',')
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    if clm.is_empty() || grp.is_empty() || vals.is_empty() {
                                        on_flash.call(Flash::error("Claim, group, and values are required"));
                                        return;
                                    }
                                    let http = c.clone();
                                    let nm = cl_cm.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.upsert_oauth2_claim_map(&http, &nm, &clm, &grp, vals).await {
                                            Ok(r) => {
                                                cm_claim.set(String::new());
                                                cm_group.set(String::new());
                                                cm_values.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                                "Save claim map"
                            }
                        }
                    }
                }
            }
        }

        div { class: "id-box danger",
            div { class: "id-box-head", span { "Danger Zone" } }
            div { class: "id-row",
                span { "Delete OAuth2 client {client.name}" }
                {
                    let c = transport.clone();
                    rsx! {
                        ConfirmButton {
                            label: "Delete client".to_owned(),
                            on_confirm: move |_| {
                                let http = c.clone();
                                let nm = cl_del.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_oauth2(&http, &nm).await {
                                        Ok(r) => {
                                            on_back.call(());
                                            on_flash.call(Flash::success(r.message));
                                        }
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                    store.set(st);
                                });
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(crate) fn ServiceAccountsView(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    snap: GateSnapshot,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut show_drawer = use_signal(|| false);
    let mut sa_name = use_signal(String::new);
    let mut sa_disp = use_signal(String::new);
    let mut sa_managed_by = use_signal(String::new);

    rsx! {
        div { class: "id-head",
            div { class: "id-title",
                Icon { name: "bot".to_owned(), size: 20 }
                span { "Service Accounts ({snap.service_accounts.len()})" }
            }
            button {
                r#type: "button",
                class: "id-btn primary",
                onclick: move |_| show_drawer.set(!show_drawer()),
                Icon { name: "plus".to_owned(), size: 14 }
                span { "New service account" }
            }
        }

        if show_drawer() {
            div { class: "id-drawer",
                div { class: "id-drawer-head",
                    span { "Create Service Account" }
                    button { r#type: "button", class: "iconbtn", aria_label: "Close form", onclick: move |_| show_drawer.set(false), Icon { name: "x".to_owned(), size: 14 } }
                }
                div { class: "id-form",
                    div { class: "id-form-grid",
                        div { class: "id-field",
                            label { "Name" }
                            input { placeholder: "ci-bot", value: "{sa_name}", oninput: move |e| sa_name.set(e.value()) }
                        }
                        div { class: "id-field",
                            label { "Display name" }
                            input { placeholder: "CI Bot", value: "{sa_disp}", oninput: move |e| sa_disp.set(e.value()) }
                        }
                        div { class: "id-field span2",
                            label { "Managed by (person or group, optional)" }
                            input {
                                list: "gate-sa-managers",
                                placeholder: "idm_admins",
                                value: "{sa_managed_by}",
                                oninput: move |e| sa_managed_by.set(e.value()),
                            }
                            datalist { id: "gate-sa-managers",
                                for g in &snap.groups { option { value: "{g.name}" } }
                                for p in &snap.persons { option { value: "{p.name}" } }
                            }
                        }
                    }
                    div { class: "id-actions",
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "id-btn primary",
                                    onclick: move |_| {
                                        let req = CreateSaReq {
                                            name: sa_name().trim().to_owned(),
                                            display_name: sa_disp().trim().to_owned(),
                                            managed_by: Some(sa_managed_by().trim().to_owned()).filter(|s| !s.is_empty()),
                                        };
                                        let client = c.clone();
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.create_service_account(&client, req).await {
                                                Ok(r) => {
                                                    sa_name.set(String::new());
                                                    sa_disp.set(String::new());
                                                    sa_managed_by.set(String::new());
                                                    show_drawer.set(false);
                                                    on_flash.call(Flash::success(r.message));
                                                }
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    "Create service account"
                                }
                            }
                        }
                    }
                }
            }
        }

        if snap.service_accounts.is_empty() {
            div { class: "id-box",
                EmptyState { icon: "bot".to_owned(), title: "No service accounts".to_owned() }
            }
        } else {
            for sa in &snap.service_accounts {
                ServiceAccountCard {
                    key: "{sa.name}",
                    transport: transport.clone(),
                    store,
                    sa: sa.clone(),
                    on_flash,
                }
            }
        }
    }
}

#[component]
fn ServiceAccountCard(
    transport: BrowserTransport,
    store: Signal<GateStore>,
    sa: IdServiceAccount,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tok_label = use_signal(String::new);
    let mut tok_rw = use_signal(|| false);
    let mut tok_expiry = use_signal(|| "90".to_owned());

    let sa_del = sa.name.clone();
    let sa_tok = sa.name.clone();
    let c_del = transport.clone();
    let c_tok = transport.clone();

    rsx! {
        div { class: "id-box",
            div { class: "id-box-head",
                span {
                    b { "{sa.display_name}" }
                    code { "{sa.name}" }
                    if !sa.managed_by.is_empty() {
                        Badge { label: format!("managed by {}", sa.managed_by), tone: StatusTone::None }
                    }
                }
                ConfirmButton {
                    label: "Delete".to_owned(),
                    on_confirm: move |_| {
                        let client = c_del.clone();
                        let nm = sa_del.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.delete_service_account(&client, &nm).await {
                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                Err(e) => on_flash.call(Flash::error(e.message)),
                            }
                            store.set(st);
                        });
                    },
                }
            }
            if !sa.groups.is_empty() {
                div { class: "id-row",
                    div { class: "id-chips",
                        span { class: "mute", style: "font-size:var(--site-font-tiny)", "Groups:" }
                        for g in &sa.groups {
                            span { class: "id-chip", "{g}" }
                        }
                    }
                }
            }
            for t in &sa.tokens {
                {
                    let sa_r = sa.name.clone();
                    let tid = t.id.clone();
                    let c_r = transport.clone();
                    rsx! {
                        div { class: "id-row",
                            div { class: "id-row-info",
                                div { class: "id-row-title",
                                    span { "{t.label}" }
                                    Badge {
                                        label: if t.read_write { "read-write" } else { "read-only" },
                                        tone: if t.read_write { StatusTone::Warn } else { StatusTone::None },
                                    }
                                    if let Some(exp) = &t.expiry {
                                        span { class: "mute", style: "font-size:var(--site-font-tiny)", "expires {exp}" }
                                    }
                                }
                            }
                            ConfirmButton {
                                label: "Revoke".to_owned(),
                                on_confirm: move |_| {
                                    let client = c_r.clone();
                                    let nm = sa_r.clone();
                                    let id = tid.clone();
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.revoke_sa_token(&client, &nm, &id).await {
                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                },
                            }
                        }
                    }
                }
            }
            div { class: "id-box-body",
                div { class: "row",
                    input { placeholder: "API token label", value: "{tok_label}", oninput: move |e| tok_label.set(e.value()) }
                    select { value: "{tok_expiry}", onchange: move |e| tok_expiry.set(e.value()),
                        option { value: "30", "Expires in 30d" }
                        option { value: "90", "Expires in 90d" }
                        option { value: "365", "Expires in 1y" }
                        option { value: "0", "Never expires" }
                    }
                    label { class: "row",
                        input { r#type: "checkbox", checked: tok_rw(), onchange: move |_| tok_rw.set(!tok_rw()) }
                        "read-write"
                    }
                    button {
                        r#type: "button",
                        class: "id-btn primary",
                        onclick: move |_| {
                            let lbl = tok_label().trim().to_owned();
                            if lbl.is_empty() { return; }
                            let expiry_days = tok_expiry().parse::<u64>().ok().filter(|&d| d > 0);
                            let req = CreateSaTokenReq {
                                label: lbl,
                                read_write: tok_rw(),
                                expiry_days,
                            };
                            let client = c_tok.clone();
                            let nm = sa_tok.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.create_sa_token(&client, &nm, req).await {
                                    Ok(_) => {
                                        tok_label.set(String::new());
                                        on_flash.call(Flash::success("API token generated"));
                                    }
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                                store.set(st);
                            });
                        },
                        "Generate API token"
                    }
                }
            }
        }
    }
}
