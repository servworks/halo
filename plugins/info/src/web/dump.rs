//! Offsite dump targets overview, target detail, and disk selection / lifecycle controls.

use super::helpers::topic_tone;
use crate::protocol::{DumpAction, DumpChangeRequest, STALE_SEC, StatusSnapshot};
use crate::state::InfoStore;
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, StatusDot, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

#[component]
pub fn DumpView(
    snap: StatusSnapshot,
    target_filter: Option<String>,
    is_admin: bool,
    transport: BrowserTransport,
    store: Signal<InfoStore>,
    on_select_target: EventHandler<String>,
    on_back_overview: EventHandler<()>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut new_name = use_signal(String::new);
    let mut new_kind = use_signal(|| "btrbk".to_owned());
    let mut new_host = use_signal(String::new);
    let mut new_user = use_signal(|| "dump".to_owned());
    let mut new_repo = use_signal(String::new);
    let mut new_keep = use_signal(|| "14d 8w 12m".to_owned());
    let mut wipe_serial = use_signal(String::new);
    let mut disk_confirms = use_signal(BTreeMap::<String, String>::new);

    if let Some(tname) = target_filter {
        let target_cfg = snap.targets.get(&tname);
        let mgr_state = snap.manager.targets.get(&tname);
        let report = snap.dumped.get(&tname).and_then(|r| r.as_ref());
        let is_removed = target_cfg.and_then(|t| t.state.as_deref()) == Some("removed");
        let tname_disk = tname.clone();
        let tname_rm = tname.clone();
        let tname_fg = tname.clone();

        return rsx! {
            if let Some(detail) = mgr_state.and_then(|m| m.detail.as_deref()) {
                if !detail.is_empty() {
                    div { class: "flash warn", span { "{detail}" } }
                }
            }

            if is_admin && mgr_state.and_then(|m| m.state.as_deref()) == Some("pick-disk") {
                section { class: "set",
                    h3 { "Pick disk for {tname}" }
                    div { class: "stack",
                        if let Some(m) = mgr_state {
                            if m.disks.is_empty() {
                                div { class: "empty mute", "No disks reported by target host." }
                            } else {
                                for disk in &m.disks {
                                    {
                                        let did = disk.id.clone().or_else(|| disk.path.clone()).unwrap_or_default();
                                        let dserial = disk.serial.clone().unwrap_or_default();
                                        let disk_key = if !dserial.is_empty() {
                                            dserial.clone()
                                        } else {
                                            did.clone()
                                        };
                                        let is_blank = disk.blank == Some(true);
                                        let tran = disk.tran.as_deref().unwrap_or("").trim();
                                        let typed = disk_confirms
                                            .read()
                                            .get(&disk_key)
                                            .cloned()
                                            .unwrap_or_default();
                                        let key_in = disk_key.clone();
                                        let key_submit = disk_key.clone();
                                        let c = transport.clone();
                                        let tn = tname_disk.clone();
                                        let row_cls = if is_blank { "card disk-row" } else { "card disk-row in-use" };
                                        rsx! {
                                            div { key: "{disk_key}", class: "{row_cls}",
                                                div { class: "row",
                                                    b { "{disk.model.as_deref().unwrap_or(&did)}" }
                                                    if !tran.is_empty() {
                                                        Badge { label: tran.to_owned(), tone: StatusTone::None }
                                                    }
                                                    span { class: "mute", "{disk.size.map(format_bytes).unwrap_or_else(|| \"—\".into())}" }
                                                    if let Some(path) = &disk.path {
                                                        code { "{path}" }
                                                    }
                                                    if !dserial.is_empty() {
                                                        code { "{dserial}" }
                                                    }
                                                    if is_blank {
                                                        Badge { label: "blank", tone: StatusTone::Ok }
                                                    } else {
                                                        Badge { label: "in use", tone: StatusTone::Warn }
                                                    }
                                                    input {
                                                        disabled: !is_blank,
                                                        placeholder: if is_blank {
                                                            format!("Confirm serial {dserial}")
                                                        } else {
                                                            "Disk already contains data".to_owned()
                                                        },
                                                        value: "{typed}",
                                                        oninput: move |e| {
                                                            disk_confirms.write().insert(key_in.clone(), e.value());
                                                        },
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "small",
                                                        disabled: !is_blank || typed.trim().is_empty(),
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let confirm_val = disk_confirms
                                                                .read()
                                                                .get(&key_submit)
                                                                .cloned()
                                                                .unwrap_or_default();
                                                            let req = DumpChangeRequest {
                                                                name: tn.clone(),
                                                                disk: Some(did.clone()),
                                                                confirm: Some(confirm_val),
                                                                ..Default::default()
                                                            };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.submit_dump(&client, DumpAction::Disk, req).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Use this disk"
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

            div { class: "grid",
                if let Some(m) = mgr_state {
                    div { class: "tile",
                        h3 {
                            StatusDot {
                                tone: match m.state.as_deref() {
                                    Some("ready") => StatusTone::Ok,
                                    Some("error") => StatusTone::Fail,
                                    _ => StatusTone::Warn,
                                },
                            }
                            "Manager state"
                            Badge {
                                label: m.state.clone().unwrap_or_else(|| "unknown".into()),
                                tone: match m.state.as_deref() {
                                    Some("ready") => StatusTone::Ok,
                                    Some("error") => StatusTone::Fail,
                                    _ => StatusTone::Warn,
                                },
                            }
                        }
                        dl {
                            dt { "synced" } dd { "{format_relative_time(m.at, snap.now)}" }
                            if let Some(dev) = &m.device {
                                dt { "device" } dd { code { "{dev}" } }
                            }
                            if let Some(mnt) = &m.mount {
                                dt { "mount" } dd { code { "{mnt}" } }
                            }
                            if let Some(cfg) = target_cfg {
                                dt { "kind" } dd { "{cfg.kind}" }
                                if let Some(keep) = &cfg.keep {
                                    dt { "keeps" } dd { "{keep}" }
                                }
                            }
                        }
                    }
                }
                if let Some(rep) = report {
                    div { class: "tile",
                        h3 { "{tname} report" }
                        dl {
                            dt { "report" } dd { "{format_relative_time(rep.at, snap.now)}" }
                            if let Some(h) = &rep.host {
                                dt { "host" } dd { code { "{h}" } }
                            }
                            dt { "mounted" } dd { if rep.mounted == Some(true) { "yes" } else { "no" } }
                            if let Some(d) = &rep.disk && d.size > 0 {
                                dt { "disk" }
                                dd {
                                    UsageBar { ratio: d.used as f64 / d.size as f64 }
                                    " "
                                    span { class: "mute", "{format_bytes(d.used)} / {format_bytes(d.size)}" }
                                }
                                dt { "available" } dd { "{format_bytes(d.avail)}" }
                            }
                            dt { "copies" } dd { "{rep.copies.len()}" }
                            dt { "btrfs errors" } dd { "{rep.btrfs_errors.unwrap_or(0)}" }
                        }
                    }
                } else {
                    div { class: "tile",
                        h3 { "{tname} report" }
                        div { class: "empty mute", "No report yet for target '{tname}'." }
                    }
                }
            }

            if let Some(rep) = report {
                if !rep.copies.is_empty() {
                    section { class: "set",
                        h3 { "Copies on {tname}" span { class: "note", "{rep.copies.len()}" } }
                        div {
                            pre { "{rep.copies.join(\"\\n\")}" }
                        }
                    }
                }
                if let Some(run) = rep.push.as_ref().or(rep.restic.as_ref()) {
                    section { class: "set",
                        h3 {
                            StatusDot { tone: if run.ok == Some(true) { StatusTone::Ok } else { StatusTone::Fail } }
                            if rep.push.is_some() { "Last push" } else { "Last backup" }
                            span { class: "note", "{format_relative_time(run.at, snap.now)}" }
                        }
                        div {
                            pre { "{run.output.join(\"\\n\")}" }
                        }
                    }
                }
            }

            if is_admin {
                div { class: "actions",
                    if !is_removed {
                        details { class: "reveal danger",
                            summary { "Remove & wipe disk" }
                            div { class: "panel",
                                div { class: "fields",
                                    label { "wipe disk serial (optional)" }
                                    input {
                                        placeholder: "leave empty to keep disk",
                                        value: "{wipe_serial}",
                                        oninput: move |e| wipe_serial.set(e.value()),
                                    }
                                    span {}
                                    {
                                        let c = transport.clone();
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                class: "danger small",
                                                onclick: move |_| {
                                                    let client = c.clone();
                                                    let w = wipe_serial().trim().to_owned();
                                                    let req = DumpChangeRequest {
                                                        name: tname_rm.clone(),
                                                        wipe: (!w.is_empty()).then_some(w),
                                                        ..Default::default()
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.submit_dump(&client, DumpAction::Remove, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                "Confirm remove"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    {
                        let c = transport.clone();
                        rsx! {
                            ConfirmButton {
                                label: "Delete target".to_owned(),
                                on_confirm: move |_| {
                                    let client = c.clone();
                                    let req = DumpChangeRequest { name: tname_fg.clone(), ..Default::default() };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.submit_dump(&client, DumpAction::Forget, req).await {
                                            Ok(r) => {
                                                on_flash.call(Flash::success(r.message));
                                                on_back_overview.call(());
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
        };
    }

    // Dump Overview
    let mgr_stale = snap.manager.at.is_some_and(|at| snap.now - at > STALE_SEC);
    let mgr_tone = match snap.manager.at {
        None => StatusTone::None,
        Some(_) if mgr_stale => StatusTone::Fail,
        Some(_) => StatusTone::Ok,
    };

    rsx! {
        div { class: "card dump-mgr-bar",
            div { class: "row",
                StatusDot { tone: mgr_tone }
                b { "Dump manager" }
                span { class: "mute",
                    if snap.manager.at.is_some() {
                        "last sync {format_relative_time(snap.manager.at, snap.now)}"
                    } else {
                        "no manager heartbeat yet"
                    }
                }
                if mgr_stale {
                    Badge { label: "stale".to_owned(), tone: StatusTone::Fail }
                }
                span { class: "mute", "· {snap.targets.len()} targets configured" }
            }
        }

        div { class: "actions",
            if let Some(key) = &snap.manager.key {
                details { class: "reveal ghost",
                    summary { Icon { name: "key".to_owned(), size: 15 } "Getting a machine ready" }
                    div { class: "panel",
                        div { class: "key-box",
                            pre { "{key}" }
                            CopyButton { text: key.clone(), title: "Copy manager SSH key".to_owned() }
                        }
                        ol { class: "steps",
                            li { "Create a `dump` user with this SSH public key authorized on the target machine." }
                            li { "Connect the machine to NetBird so `nest` can reach it over the overlay." }
                            li { "Add the target here and pick the blank btrfs disk when prompted." }
                        }
                    }
                }
            }
            if is_admin {
                details { class: "reveal",
                    summary { Icon { name: "plus".to_owned(), size: 16 } "Add dump target" }
                    div { class: "panel",
                        div { class: "options",
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "kind",
                                    checked: new_kind() == "btrbk",
                                    onchange: move |_| new_kind.set("btrbk".to_owned()),
                                }
                                b { "btrbk" }
                                span { "btrfs send/receive to a dedicated disk on another machine" }
                            }
                            label { class: "choice",
                                input {
                                    r#type: "radio",
                                    name: "kind",
                                    checked: new_kind() == "restic",
                                    onchange: move |_| new_kind.set("restic".to_owned()),
                                }
                                b { "restic" }
                                span { "encrypted snapshots pushed to S3 or rclone remote" }
                            }
                        }
                        div { class: "fields",
                            label { "name" }
                            input {
                                placeholder: "offsite-1",
                                value: "{new_name}",
                                oninput: move |e| new_name.set(e.value()),
                            }
                            if new_kind() == "btrbk" {
                                label { "host" }
                                input {
                                    placeholder: "pc2.warp",
                                    value: "{new_host}",
                                    oninput: move |e| new_host.set(e.value()),
                                }
                                label { "user" }
                                input {
                                    value: "{new_user}",
                                    oninput: move |e| new_user.set(e.value()),
                                }
                            } else {
                                label { "repository" }
                                input {
                                    placeholder: "s3:https://silo.bresilla.com/backups",
                                    value: "{new_repo}",
                                    oninput: move |e| new_repo.set(e.value()),
                                }
                            }
                            label { "keep" }
                            input {
                                value: "{new_keep}",
                                oninput: move |e| new_keep.set(e.value()),
                            }
                            span {}
                            {
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let req = DumpChangeRequest {
                                                name: new_name(),
                                                kind: Some(new_kind()),
                                                host: Some(new_host()),
                                                user: Some(new_user()),
                                                repository: Some(new_repo()),
                                                keep: Some(new_keep()),
                                                ..Default::default()
                                            };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.submit_dump(&client, DumpAction::Add, req).await {
                                                    Ok(res) => {
                                                        new_name.set(String::new());
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Add target"
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if snap.targets.is_empty() {
            EmptyState {
                icon: "drive".to_owned(),
                title: "No dump targets configured".to_owned(),
                hint: "Add a btrbk disk or restic remote target above.".to_owned(),
            }
        } else {
            div { class: "grid",
                for (name, target) in &snap.targets {
                    {
                        let tname = name.clone();
                        let tname_del = name.clone();
                        let c_del = transport.clone();
                        let rep = snap.dumped.get(name).and_then(|r| r.as_ref());
                        let mgr = snap.manager.targets.get(name);
                        let is_removed = target.state.as_deref() == Some("removed");
                        let state_lbl = if is_removed {
                            "removed".to_owned()
                        } else {
                            mgr.and_then(|m| m.state.clone())
                                .or_else(|| target.state.clone())
                                .unwrap_or_else(|| "active".to_owned())
                        };
                        let (_, tone) = topic_tone(&snap.problems, name, Some("dump"));
                        let dest = rep
                            .and_then(|r| r.host.as_deref())
                            .or(target.host.as_deref())
                            .or(target.repository.as_deref())
                            .unwrap_or("—");
                        rsx! {
                            div { class: "tile",
                                a {
                                    style: "display:block;color:inherit;text-decoration:none",
                                    href: "#",
                                    onclick: move |e| {
                                        e.prevent_default();
                                        on_select_target.call(tname.clone());
                                    },
                                    h3 {
                                        StatusDot { tone }
                                        "{name}"
                                        Badge { label: state_lbl, tone }
                                    }
                                    dl {
                                        dt { "kind" } dd { "{target.kind} · {dest}" }
                                        if let Some(m) = mgr {
                                            if let Some(at) = m.at {
                                                dt { "synced" } dd { "{format_relative_time(Some(at), snap.now)}" }
                                            }
                                            if let Some(dev) = &m.device {
                                                dt { "device" } dd { code { "{dev}" } }
                                            }
                                            if let Some(mnt) = &m.mount {
                                                dt { "mount" } dd { code { "{mnt}" } }
                                            }
                                        }
                                        if let Some(r) = rep {
                                            if let Some(d) = &r.disk && d.size > 0 {
                                                dt { "disk" }
                                                dd {
                                                    UsageBar { ratio: d.used as f64 / d.size as f64 }
                                                    " "
                                                    span { class: "mute", "{format_bytes(d.avail)} free" }
                                                }
                                            }
                                            dt { "last push" }
                                            dd { "{format_relative_time(r.push.as_ref().or(r.restic.as_ref()).and_then(|x| x.at), snap.now)}" }
                                        }
                                        dt { "keeps" } dd { "{target.keep.as_deref().unwrap_or(\"—\")}" }
                                    }
                                }
                                if is_admin {
                                    div { class: "actions", style: "margin-top:var(--s2)",
                                        ConfirmButton {
                                            label: "Delete".to_owned(),
                                            on_confirm: move |_| {
                                                let client = c_del.clone();
                                                let req = DumpChangeRequest {
                                                    name: tname_del.clone(),
                                                    ..Default::default()
                                                };
                                                spawn(async move {
                                                    let mut st = store.read().clone();
                                                    match st.submit_dump(&client, DumpAction::Forget, req).await {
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
        }
    }
}
