//! Offsite dump targets overview, target detail, and disk selection / lifecycle controls.

use super::helpers::topic_tone;
use crate::protocol::{
    DumpAction, DumpChangeRequest, RcloneRemoteRequest, STALE_SEC, StatusSnapshot,
};
use crate::state::InfoStore;
use dioxus::prelude::*;
use halo_core::format::{format_bytes, format_relative_time};
use halo_plugin::{
    kit::{Badge, ConfirmButton, CopyButton, EmptyState, Icon, StatusDot, UsageBar},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::BTreeMap;

fn opt_non_empty(s: String) -> Option<String> {
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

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
    let mut new_remote = use_signal(String::new);
    let mut new_remote_path = use_signal(|| "backups/nest".to_owned());
    let mut new_password = use_signal(String::new);
    let mut new_keep = use_signal(|| "14d 8w 12m".to_owned());
    let mut wipe_serial = use_signal(String::new);
    let mut disk_confirms = use_signal(BTreeMap::<String, String>::new);

    let mut rc_provider = use_signal(|| "drive".to_owned());
    let mut rc_name = use_signal(|| "gdrive".to_owned());
    let mut rc_token = use_signal(String::new);
    let mut rc_client_id = use_signal(String::new);
    let mut rc_client_secret = use_signal(String::new);
    let mut rc_scope = use_signal(|| "drive.file".to_owned());
    let mut rc_root_folder = use_signal(String::new);
    let mut rc_s3_provider = use_signal(|| "Other".to_owned());
    let mut rc_endpoint = use_signal(String::new);
    let mut rc_region = use_signal(String::new);
    let mut rc_access_key = use_signal(String::new);
    let mut rc_secret_key = use_signal(String::new);
    let mut rc_raw = use_signal(String::new);

    if let Some(tname) = target_filter {
        let target_cfg = snap.targets.get(&tname);
        let mgr_state = snap.manager.targets.get(&tname);
        let report = snap.dumped.get(&tname).and_then(|r| r.as_ref());
        let is_removed = target_cfg.and_then(|t| t.state.as_deref()) == Some("removed");
        let is_queued = snap.pending_triggers.contains_key(&tname);
        let tname_disk = tname.clone();
        let tname_rm = tname.clone();
        let tname_fg = tname.clone();
        let tname_run = tname.clone();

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
                        {
                            let c = transport.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "small",
                                    disabled: is_queued,
                                    onclick: move |_| {
                                        let client = c.clone();
                                        let req = DumpChangeRequest {
                                            name: tname_run.clone(),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            let mut st = store.read().clone();
                                            match st.submit_dump(&client, DumpAction::Trigger, req).await {
                                                Ok(r) => on_flash.call(Flash::success(r.message)),
                                                Err(e) => on_flash.call(Flash::error(e.message)),
                                            }
                                            store.set(st);
                                        });
                                    },
                                    if is_queued { "Backup queued…" } else { "Run backup now" }
                                }
                            }
                        }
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
                    summary { Icon { name: "cloud".to_owned(), size: 15 } "Connect cloud remote (Google Drive / S3 / Rclone)" }
                    div { class: "panel",
                        div { class: "options",
                            for (pid, title, desc) in [
                                ("drive", "Google Drive", "paste OAuth token from `rclone authorize`"),
                                ("s3", "S3 / Silo / R2 / B2", "S3-compatible endpoint + access keys"),
                                ("raw", "Custom rclone.conf", "paste any rclone backend key=value lines"),
                            ] {
                                label { class: "choice",
                                    input {
                                        r#type: "radio",
                                        name: "rc_provider",
                                        checked: rc_provider() == pid,
                                        onchange: move |_| {
                                            rc_provider.set(pid.to_owned());
                                            if pid == "drive" && rc_name().is_empty() {
                                                rc_name.set("gdrive".to_owned());
                                            }
                                        },
                                    }
                                    b { "{title}" }
                                    span { "{desc}" }
                                }
                            }
                        }
                        if rc_provider() == "drive" {
                            {
                                let auth_cmd = {
                                    let cid = rc_client_id().trim().to_owned();
                                    let csec = rc_client_secret().trim().to_owned();
                                    let sc = rc_scope().trim().to_owned();
                                    let sc = if sc.is_empty() { "drive.file".to_owned() } else { sc };
                                    if !cid.is_empty() && !csec.is_empty() {
                                        format!("rclone authorize \"drive\" \"{cid}\" \"{csec}\" --drive-scope {sc}")
                                    } else {
                                        format!("rclone authorize \"drive\" --drive-scope {sc}")
                                    }
                                };
                                rsx! {
                                    div { class: "key-box", style: "margin-bottom:var(--s2)",
                                        pre { "{auth_cmd}" }
                                        CopyButton { text: auth_cmd, title: "Copy rclone authorize command".to_owned() }
                                    }
                                }
                            }
                        }
                        div { class: "fields",
                            label { "remote name" }
                            input {
                                placeholder: "gdrive",
                                value: "{rc_name}",
                                oninput: move |e| rc_name.set(e.value()),
                            }
                            if rc_provider() == "drive" {
                                label { "scope" }
                                select {
                                    value: "{rc_scope}",
                                    onchange: move |e| rc_scope.set(e.value()),
                                    option { value: "drive.file", "drive.file (app-created files only — recommended)" }
                                    option { value: "drive", "drive (full Google Drive access)" }
                                }
                                label { "client_id (optional)" }
                                input {
                                    placeholder: "Google Cloud OAuth client ID (avoids shared rate limit)",
                                    value: "{rc_client_id}",
                                    oninput: move |e| rc_client_id.set(e.value()),
                                }
                                label { "client_secret (optional)" }
                                input {
                                    r#type: "password",
                                    placeholder: "Google Cloud OAuth client secret",
                                    value: "{rc_client_secret}",
                                    oninput: move |e| rc_client_secret.set(e.value()),
                                }
                                label { "OAuth token JSON" }
                                textarea {
                                    rows: 3,
                                    placeholder: "{{\"access_token\":\"...\",\"refresh_token\":\"...\"}}",
                                    value: "{rc_token}",
                                    oninput: move |e| rc_token.set(e.value()),
                                }
                                label { "root_folder_id (optional)" }
                                input {
                                    placeholder: "optional Google Drive folder ID",
                                    value: "{rc_root_folder}",
                                    oninput: move |e| rc_root_folder.set(e.value()),
                                }
                            } else if rc_provider() == "s3" {
                                label { "S3 provider" }
                                select {
                                    value: "{rc_s3_provider}",
                                    onchange: move |e| rc_s3_provider.set(e.value()),
                                    option { value: "Other", "Other / Silo" }
                                    option { value: "Cloudflare", "Cloudflare R2" }
                                    option { value: "AWS", "AWS S3" }
                                    option { value: "Minio", "MinIO" }
                                    option { value: "Backblaze", "Backblaze B2 (S3)" }
                                }
                                label { "endpoint" }
                                input {
                                    placeholder: "https://silo.bresilla.com",
                                    value: "{rc_endpoint}",
                                    oninput: move |e| rc_endpoint.set(e.value()),
                                }
                                label { "region (optional)" }
                                input {
                                    placeholder: "auto / us-east-1",
                                    value: "{rc_region}",
                                    oninput: move |e| rc_region.set(e.value()),
                                }
                                label { "access_key_id" }
                                input {
                                    value: "{rc_access_key}",
                                    oninput: move |e| rc_access_key.set(e.value()),
                                }
                                label { "secret_access_key" }
                                input {
                                    r#type: "password",
                                    value: "{rc_secret_key}",
                                    oninput: move |e| rc_secret_key.set(e.value()),
                                }
                            } else {
                                label { "rclone.conf lines" }
                                textarea {
                                    rows: 5,
                                    placeholder: "type = webdav\nurl = https://...\nuser = ...\npass = ...",
                                    value: "{rc_raw}",
                                    oninput: move |e| rc_raw.set(e.value()),
                                }
                            }
                            span {}
                            {
                                let c = transport.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        onclick: move |_| {
                                            let client = c.clone();
                                            let rname = rc_name().trim().to_owned();
                                            let req = RcloneRemoteRequest {
                                                name: rname.clone(),
                                                provider: rc_provider(),
                                                token: opt_non_empty(rc_token()),
                                                client_id: opt_non_empty(rc_client_id()),
                                                client_secret: opt_non_empty(rc_client_secret()),
                                                scope: Some(rc_scope()),
                                                root_folder_id: opt_non_empty(rc_root_folder()),
                                                s3_provider: Some(rc_s3_provider()),
                                                endpoint: opt_non_empty(rc_endpoint()),
                                                region: opt_non_empty(rc_region()),
                                                access_key_id: opt_non_empty(rc_access_key()),
                                                secret_access_key: opt_non_empty(rc_secret_key()),
                                                raw_section: opt_non_empty(rc_raw()),
                                            };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.save_rclone_remote(&client, req).await {
                                                    Ok(res) => {
                                                        rc_token.set(String::new());
                                                        rc_secret_key.set(String::new());
                                                        rc_raw.set(String::new());
                                                        new_kind.set("restic".to_owned());
                                                        new_remote.set(rname.clone());
                                                        if new_name().is_empty() {
                                                            new_name.set(rname.to_ascii_lowercase());
                                                        }
                                                        on_flash.call(Flash::success(res.message));
                                                    }
                                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                                }
                                                store.set(st);
                                            });
                                        },
                                        "Save remote"
                                    }
                                }
                            }
                        }
                    }
                }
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
                                span { "encrypted snapshots pushed to Google Drive, S3, or rclone remote" }
                            }
                        }
                        div { class: "fields",
                            label { "name" }
                            input {
                                placeholder: "gdrive",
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
                                if !snap.rclone_remotes.is_empty() {
                                    label { "cloud remote" }
                                    select {
                                        value: "{new_remote}",
                                        onchange: move |e| new_remote.set(e.value()),
                                        option { value: "", "Manual repository URL" }
                                        for r in &snap.rclone_remotes {
                                            option { value: "{r.name}", "{r.name} ({r.kind})" }
                                        }
                                    }
                                }
                                if !new_remote().is_empty() {
                                    label { "folder path" }
                                    input {
                                        placeholder: "backups/nest",
                                        value: "{new_remote_path}",
                                        oninput: move |e| new_remote_path.set(e.value()),
                                    }
                                } else {
                                    label { "repository" }
                                    input {
                                        placeholder: "rclone:gdrive:backups/nest or s3:https://...",
                                        value: "{new_repo}",
                                        oninput: move |e| new_repo.set(e.value()),
                                    }
                                }
                                label { "encryption password" }
                                input {
                                    r#type: "password",
                                    placeholder: "optional — leave blank to auto-generate on nest",
                                    value: "{new_password}",
                                    oninput: move |e| new_password.set(e.value()),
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
                                            let computed_repo = if new_kind() == "restic" && !new_remote().is_empty() {
                                                let p = new_remote_path().trim().trim_start_matches('/').to_owned();
                                                format!("rclone:{}:{p}", new_remote())
                                            } else {
                                                new_repo()
                                            };
                                            let req = DumpChangeRequest {
                                                name: new_name(),
                                                kind: Some(new_kind()),
                                                host: Some(new_host()),
                                                user: Some(new_user()),
                                                repository: Some(computed_repo),
                                                keep: Some(new_keep()),
                                                password: opt_non_empty(new_password()),
                                                ..Default::default()
                                            };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.submit_dump(&client, DumpAction::Add, req).await {
                                                    Ok(res) => {
                                                        new_name.set(String::new());
                                                        new_password.set(String::new());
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

        if !snap.rclone_remotes.is_empty() {
            section { class: "set", style: "margin-bottom:var(--s3)",
                h3 { "Cloud remotes" span { class: "note", "{snap.rclone_remotes.len()} configured" } }
                div { class: "grid",
                    for remote in &snap.rclone_remotes {
                        {
                            let rname = remote.name.clone();
                            let c_del = transport.clone();
                            let synced = snap.manager.rclone_remotes.iter().any(|m| m.name == remote.name);
                            rsx! {
                                div { class: "card",
                                    div { class: "row", style: "justify-content:space-between",
                                        div { class: "row", style: "gap:8px",
                                            StatusDot { tone: if synced { StatusTone::Ok } else { StatusTone::Warn } }
                                            b { "{remote.name}" }
                                            Badge { label: remote.kind.clone(), tone: StatusTone::None }
                                            Badge {
                                                label: if synced { "synced to nest".to_owned() } else { "pending sync".to_owned() },
                                                tone: if synced { StatusTone::Ok } else { StatusTone::Warn },
                                            }
                                        }
                                        if is_admin {
                                            ConfirmButton {
                                                label: "Delete".to_owned(),
                                                on_confirm: move |_| {
                                                    let client = c_del.clone();
                                                    let rn = rname.clone();
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.delete_rclone_remote(&client, &rn).await {
                                                            Ok(res) => on_flash.call(Flash::success(res.message)),
                                                            Err(err) => on_flash.call(Flash::error(err.message)),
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
                        let tname_run = name.clone();
                        let c_del = transport.clone();
                        let c_run = transport.clone();
                        let rep = snap.dumped.get(name).and_then(|r| r.as_ref());
                        let mgr = snap.manager.targets.get(name);
                        let is_removed = target.state.as_deref() == Some("removed");
                        let is_queued = snap.pending_triggers.contains_key(name);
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
                                        if !is_removed {
                                            button {
                                                r#type: "button",
                                                class: "small",
                                                disabled: is_queued,
                                                onclick: move |_| {
                                                    let client = c_run.clone();
                                                    let req = DumpChangeRequest {
                                                        name: tname_run.clone(),
                                                        ..Default::default()
                                                    };
                                                    spawn(async move {
                                                        let mut st = store.read().clone();
                                                        match st.submit_dump(&client, DumpAction::Trigger, req).await {
                                                            Ok(r) => on_flash.call(Flash::success(r.message)),
                                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                                        }
                                                        store.set(st);
                                                    });
                                                },
                                                if is_queued { "Queued…" } else { "Run now" }
                                            }
                                        }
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
