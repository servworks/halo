//! Builders view: Systems assignment table FIRST + Machines grid with Edit/Add drawers.

use crate::protocol::{
    BuilderInput, BuilderSummary, CheckResultEntry, DEFAULT_SYSTEMS, SetSystemReq,
};
use crate::state::{CastStore, LoadState};
use crate::web::plural;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};
use std::collections::{BTreeMap, BTreeSet};

#[component]
fn CheckBadge(entry: Option<CheckResultEntry>) -> Element {
    let Some(e) = entry else {
        return rsx! { Badge { label: "not checked", tone: StatusTone::None } };
    };
    if let Some(reason) = e.text.strip_prefix("failed") {
        let trimmed = reason.trim_start_matches(':').trim();
        return rsx! {
            Badge { label: "failed", tone: StatusTone::Fail }
            " "
            span { class: "mute", "{e.at}" }
            if !trimmed.is_empty() {
                div { class: "reason", "{trimmed}" }
            }
        };
    }
    let tone = if matches!(e.text.as_str(), "running" | "queued" | "building") {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };
    rsx! {
        Badge { label: e.text, tone }
        " "
        span { class: "mute", "{e.at}" }
    }
}

#[component]
fn SystemRow(
    mut store: Signal<CastStore>,
    system: String,
    assigned: String,
    machine_names: Vec<String>,
    ver_status: String,
    ver_tone: StatusTone,
    ver_error: Option<String>,
    check_entry: Option<CheckResultEntry>,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut selected = use_signal(|| assigned.clone());
    let mut last_assigned = use_signal(|| assigned.clone());
    if last_assigned() != assigned {
        last_assigned.set(assigned.clone());
        selected.set(assigned.clone());
    }

    let needs_verify = matches!(
        ver_status.as_str(),
        "failed" | "cancelled" | "needs verification"
    );

    let sys_set = system.clone();
    let c_set = transport.clone();
    let on_set = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_set.clone();
        let sys = sys_set.clone();
        let builder_name = selected();
        spawn(async move {
            let mut st = store.read().clone();
            match st
                .set_system(&client, sys, SetSystemReq { builder_name })
                .await
            {
                Ok(res) => {
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let sys_ver = system.clone();
    let c_ver = transport.clone();
    let sys_test = system.clone();
    let c_test = transport.clone();

    rsx! {
        tr {
            td {
                span { class: "nowrap",
                    StatusDot { tone: ver_tone }
                    code { "{system}" }
                }
            }
            td {
                form { class: "row inline", onsubmit: on_set,
                    select {
                        value: "{selected}",
                        onchange: move |e| selected.set(e.value()),
                        option { value: "", selected: selected().is_empty(), "nobody" }
                        for mn in &machine_names {
                            option { value: "{mn}", selected: selected() == *mn, "{mn}" }
                        }
                    }
                    button { r#type: "submit", class: "ghost small", "Set" }
                }
            }
            td {
                Badge { label: ver_status, tone: ver_tone }
                if let Some(err) = ver_error {
                    div { class: "reason", "{err}" }
                }
                if needs_verify {
                    " "
                    button {
                        r#type: "button",
                        class: "ghost small",
                        onclick: move |_| {
                            let client = c_ver.clone();
                            let sys = sys_ver.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.verify_system(&client, &sys).await {
                                    Ok(res) => {
                                        store.set(st);
                                        on_flash.call(Flash::success(res.message));
                                    }
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                            });
                        },
                        "Verify"
                    }
                }
            }
            td { CheckBadge { entry: check_entry } }
            td { class: "num",
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        let client = c_test.clone();
                        let sys = sys_test.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.test_system(&client, &sys).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(err) => on_flash.call(Flash::error(err.message)),
                            }
                        });
                    },
                    "Test build"
                }
            }
        }
    }
}

#[component]
fn MachineTile(
    mut store: Signal<CastStore>,
    machine: BuilderSummary,
    assigned_systems: Vec<String>,
    check_entry: Option<CheckResultEntry>,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut address = use_signal(|| machine.address.clone());
    let mut user = use_signal(|| machine.user.clone());
    let mut jobs = use_signal(|| machine.jobs.to_string());
    let mut speed = use_signal(|| machine.speed.to_string());
    let mut features = use_signal(|| machine.features.join(","));
    let mut enabled = use_signal(|| machine.enabled);

    let tile_tone = if !machine.enabled {
        StatusTone::None
    } else if machine.host_key.is_empty() {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };
    let tile_cls = format!("tile {}", tile_tone.css_class());
    let used = if !assigned_systems.is_empty() {
        assigned_systems.join(", ")
    } else {
        machine.systems.join(", ")
    };
    let key_preview = if machine.host_key.is_empty() {
        None
    } else {
        let short: String = machine.host_key.chars().take(24).collect();
        Some(format!("{short}…"))
    };

    let bn_check = machine.name.clone();
    let bn_key = machine.name.clone();
    let bn_rm = machine.name.clone();
    let bn_save = machine.name.clone();
    let host_key_keep = machine.host_key.clone();
    let systems_keep = machine.systems.clone();

    let c_check = transport.clone();
    let c_key = transport.clone();
    let c_rm = transport.clone();
    let c_save = transport.clone();

    let on_save = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_save.clone();
        let feats: Vec<String> = features()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let req = BuilderInput {
            name: bn_save.clone(),
            address: address().trim().to_owned(),
            user: user().trim().to_owned(),
            jobs: jobs().trim().parse::<u32>().unwrap_or(4),
            speed: speed().trim().parse::<u32>().unwrap_or(1),
            features: feats,
            systems: systems_keep.clone(),
            host_key: host_key_keep.clone(),
            enabled: enabled(),
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.save_builder(&client, req).await {
                Ok(res) => {
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    rsx! {
        div { class: "{tile_cls}",
            h3 {
                StatusDot { tone: tile_tone }
                "{machine.name}"
                if !machine.enabled {
                    Badge { label: "off", tone: StatusTone::None }
                }
            }
            dl {
                dt { "address" }
                dd { code { "{machine.address}" } }
                dt { "user" }
                dd { "{machine.user}" }
                dt { "jobs" }
                dd {
                    "{machine.jobs} "
                    span { class: "mute", "· speed {machine.speed}" }
                }
                dt { "features" }
                dd {
                    if machine.features.is_empty() {
                        span { class: "mute", "none" }
                    } else {
                        "{machine.features.join(\", \")}"
                    }
                }
                dt { "builds" }
                dd {
                    if used.is_empty() {
                        span { class: "mute", "nothing yet" }
                    } else {
                        "{used}"
                    }
                }
                dt { "host key" }
                dd {
                    if let Some(kp) = key_preview {
                        code { "{kp}" }
                    } else {
                        Badge { label: "none, fetch it", tone: StatusTone::Warn }
                    }
                }
                dt { "check" }
                dd { CheckBadge { entry: check_entry } }
            }
            div { class: "foot",
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        let client = c_check.clone();
                        let name = bn_check.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.check_builder(&client, &name).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(err) => {
                                    st.load_builders(&client).await;
                                    store.set(st);
                                    on_flash.call(Flash::error(err.message));
                                }
                            }
                        });
                    },
                    "Check"
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    onclick: move |_| {
                        let client = c_key.clone();
                        let name = bn_key.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.refresh_hostkey(&client, &name).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(err) => on_flash.call(Flash::error(err.message)),
                            }
                        });
                    },
                    "Fetch host key"
                }
                ConfirmButton {
                    label: "Remove".to_owned(),
                    class: "danger small".to_owned(),
                    on_confirm: move |_| {
                        let client = c_rm.clone();
                        let name = bn_rm.clone();
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.delete_builder(&client, &name).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(err) => on_flash.call(Flash::error(err.message)),
                            }
                        });
                    }
                }
                details { class: "reveal ghost",
                    summary {
                        Icon { name: "settings".to_owned(), size: 14 }
                        "Edit"
                    }
                    div { class: "panel",
                        form { class: "fields", onsubmit: on_save,
                            label { "address" }
                            input { value: "{address}", oninput: move |e| address.set(e.value()) }
                            label { "ssh user" }
                            input { value: "{user}", oninput: move |e| user.set(e.value()) }
                            label { "jobs" }
                            input {
                                title: "parallel jobs",
                                value: "{jobs}",
                                oninput: move |e| jobs.set(e.value()),
                            }
                            label { "speed" }
                            input {
                                title: "speed factor",
                                value: "{speed}",
                                oninput: move |e| speed.set(e.value()),
                            }
                            label { "features" }
                            input { value: "{features}", oninput: move |e| features.set(e.value()) }
                            label { "enabled" }
                            label { class: "check",
                                input {
                                    r#type: "checkbox",
                                    checked: enabled(),
                                    onchange: move |e| enabled.set(e.checked()),
                                }
                                " builds"
                            }
                            span {}
                            button { r#type: "submit", class: "small", "Save" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn BuildersPage(
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut new_system = use_signal(String::new);
    let mut new_sys_machine = use_signal(String::new);

    let mut add_name = use_signal(String::new);
    let mut add_address = use_signal(String::new);
    let mut add_user = use_signal(|| "cast-worker".to_owned());
    let mut add_hostkey = use_signal(String::new);
    let mut add_system = use_signal(String::new);
    let mut add_jobs = use_signal(|| "4".to_owned());
    let mut add_speed = use_signal(|| "1".to_owned());
    let mut add_features = use_signal(|| "big-parallel,kvm,nixos-test,benchmark".to_owned());

    let current = store.read().clone();

    if !is_admin {
        return rsx! {
            PageBand { title: "Builders".to_owned(), icon: "cpu".to_owned() }
            div { class: "card empty", "only cast admins on gate.bresilla.com may do that" }
        };
    }

    let LoadState::Ready(bstate) = &current.builders else {
        return rsx! {
            PageBand { title: "Builders".to_owned(), icon: "cpu".to_owned() }
            match &current.builders {
                LoadState::Error(e) => rsx! { div { class: "flash fail", "{e}" } },
                _ => rsx! { div { class: "card mute", "Loading builders…" } },
            }
        };
    };

    let machine_map: BTreeMap<String, &BuilderSummary> = bstate
        .builders
        .iter()
        .map(|b| (b.name.clone(), b))
        .collect();
    let system_owner: BTreeMap<String, String> = bstate
        .systems
        .iter()
        .map(|s| (s.system.clone(), s.builder_name.clone()))
        .collect();
    let mut all_systems_set: BTreeSet<String> = system_owner.keys().cloned().collect();
    if bstate.default_systems.is_empty() {
        for s in DEFAULT_SYSTEMS {
            all_systems_set.insert((*s).to_owned());
        }
    } else {
        for s in &bstate.default_systems {
            all_systems_set.insert(s.clone());
        }
    }
    let all_systems: Vec<String> = all_systems_set.into_iter().collect();
    let machine_names: Vec<String> = machine_map.keys().cloned().collect();

    let idle_systems = all_systems
        .iter()
        .filter(|s| {
            system_owner
                .get(*s)
                .map(|m| !machine_map.contains_key(m))
                .unwrap_or(true)
        })
        .count();
    let keyless = bstate
        .builders
        .iter()
        .filter(|m| m.host_key.is_empty())
        .count();

    let c_add_sys = transport.clone();
    let on_add_system = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_add_sys.clone();
        let sys = new_system().trim().to_owned();
        let builder_name = new_sys_machine();
        spawn(async move {
            let mut st = store.read().clone();
            match st
                .set_system(&client, sys, SetSystemReq { builder_name })
                .await
            {
                Ok(res) => {
                    new_system.set(String::new());
                    new_sys_machine.set(String::new());
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let c_add_mach = transport.clone();
    let on_add_machine = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_add_mach.clone();
        let feats: Vec<String> = add_features()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let systems = {
            let s = add_system().trim().to_owned();
            if s.is_empty() { Vec::new() } else { vec![s] }
        };
        let req = BuilderInput {
            name: add_name().trim().to_owned(),
            address: add_address().trim().to_owned(),
            user: add_user().trim().to_owned(),
            jobs: add_jobs().trim().parse::<u32>().unwrap_or(4),
            speed: add_speed().trim().parse::<u32>().unwrap_or(1),
            features: feats,
            systems,
            host_key: add_hostkey().trim().to_owned(),
            enabled: true,
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.save_builder(&client, req).await {
                Ok(res) => {
                    add_name.set(String::new());
                    add_address.set(String::new());
                    add_hostkey.set(String::new());
                    add_system.set(String::new());
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    rsx! {
        PageBand {
            title: "Builders".to_owned(),
            icon: "cpu".to_owned(),
            summary: rsx! {
                Badge { label: plural(bstate.builders.len(), "machine", "machines"), tone: StatusTone::None }
                Badge { label: plural(all_systems.len(), "system", "systems"), tone: StatusTone::None }
                if idle_systems > 0 {
                    Badge { label: format!("{idle_systems} without a machine"), tone: StatusTone::Warn }
                }
                if keyless > 0 {
                    Badge { label: format!("{keyless} without a host key"), tone: StatusTone::Warn }
                }
            },
        }
        section { class: "set",
            h3 {
                "Systems"
                span { class: "note", "Assigned systems are verified after a settings change." }
            }
            div {
                table {
                    thead {
                        tr {
                            th { "system" }
                            th { "builds on" }
                            th { "verification" }
                            th { "last test" }
                            th { class: "num", "" }
                        }
                    }
                    tbody {
                        for sys in &all_systems {
                            {
                                let on = system_owner.get(sys).cloned().unwrap_or_default();
                                let machine = machine_map.get(&on).copied();
                                let record = bstate
                                    .capabilities
                                    .get(&on)
                                    .and_then(|m| m.get(sys));
                                let ver_status = match machine {
                                    None => "unassigned".to_owned(),
                                    Some(m) if m.host_key.is_empty() => "needs host key".to_owned(),
                                    Some(m) if !m.enabled => "disabled".to_owned(),
                                    Some(_) => match record {
                                        Some(r) if r.ready => "ready".to_owned(),
                                        Some(r) if r.current => r.status.clone(),
                                        _ => "needs verification".to_owned(),
                                    },
                                };
                                let ver_tone = match ver_status.as_str() {
                                    "ready" => StatusTone::Ok,
                                    "failed" => StatusTone::Fail,
                                    "disabled" | "unassigned" => StatusTone::None,
                                    _ => StatusTone::Warn,
                                };
                                let ver_error = if ver_status == "failed" {
                                    record.and_then(|r| r.error.clone())
                                } else {
                                    None
                                };
                                let check_entry = bstate
                                    .check_results
                                    .get(&format!("system:{sys}"))
                                    .cloned();
                                rsx! {
                                    SystemRow {
                                        key: "{sys}",
                                        store,
                                        system: sys.clone(),
                                        assigned: on,
                                        machine_names: machine_names.clone(),
                                        ver_status,
                                        ver_tone,
                                        ver_error,
                                        check_entry,
                                        transport: transport.clone(),
                                        on_flash,
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        details { class: "reveal",
            summary {
                Icon { name: "plus".to_owned(), size: 15 }
                "Add system"
            }
            div { class: "panel",
                form { class: "fields", onsubmit: on_add_system,
                    label { r#for: "new-system", "system" }
                    input {
                        id: "new-system",
                        required: true,
                        placeholder: "e.g. riscv64-linux",
                        value: "{new_system}",
                        oninput: move |e| new_system.set(e.value()),
                    }
                    label { "builds on" }
                    select {
                        value: "{new_sys_machine}",
                        onchange: move |e| new_sys_machine.set(e.value()),
                        option { value: "", selected: new_sys_machine().is_empty(), "nobody" }
                        for mn in &machine_names {
                            option { value: "{mn}", selected: new_sys_machine() == *mn, "{mn}" }
                        }
                    }
                    span {}
                    button { r#type: "submit", "Add system" }
                }
            }
        }
        section { class: "set",
            h3 { "Machines" }
            div {
                p { class: "mute",
                    "Hive connects with the configured SSH user and a pinned host key. Any IP address Hive reaches works (LAN or NetBird). Set a machine up with "
                    code { "ci-builder setup" }
                    ", or "
                    code { "bresilla.nix.ciBuilder" }
                    " on NixOS."
                }
                if machine_names.is_empty() {
                    div { class: "empty", "no machines yet" }
                } else {
                    div { class: "grid machines",
                        for mname in &machine_names {
                            if let Some(m) = machine_map.get(mname) {
                                {
                                    let assigned_systems: Vec<String> = system_owner
                                        .iter()
                                        .filter(|(_, owner)| *owner == mname)
                                        .map(|(sys, _)| sys.clone())
                                        .collect();
                                    let check_entry = bstate
                                        .check_results
                                        .get(&format!("machine:{mname}"))
                                        .cloned();
                                    rsx! {
                                        MachineTile {
                                            key: "{mname}",
                                            store,
                                            machine: (*m).clone(),
                                            assigned_systems,
                                            check_entry,
                                            transport: transport.clone(),
                                            on_flash,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add machine"
                    }
                    div { class: "panel",
                        form { class: "fields", onsubmit: on_add_machine,
                            label { r#for: "new-name", "name" }
                            input {
                                id: "new-name",
                                required: true,
                                placeholder: "a-z 0-9 -",
                                value: "{add_name}",
                                oninput: move |e| add_name.set(e.value()),
                            }
                            label { r#for: "new-address", "address" }
                            input {
                                id: "new-address",
                                required: true,
                                placeholder: "e.g. 10.20.3.8",
                                value: "{add_address}",
                                oninput: move |e| add_address.set(e.value()),
                            }
                            label { "ssh user" }
                            input {
                                value: "{add_user}",
                                oninput: move |e| add_user.set(e.value()),
                            }
                            label { "SSH host public key" }
                            input {
                                placeholder: "Fetch on first connection",
                                value: "{add_hostkey}",
                                oninput: move |e| add_hostkey.set(e.value()),
                            }
                            label { "build system" }
                            input {
                                placeholder: "Auto-detect if unassigned",
                                value: "{add_system}",
                                oninput: move |e| add_system.set(e.value()),
                            }
                            label { "jobs" }
                            input {
                                value: "{add_jobs}",
                                oninput: move |e| add_jobs.set(e.value()),
                            }
                            label { "speed" }
                            input {
                                value: "{add_speed}",
                                oninput: move |e| add_speed.set(e.value()),
                            }
                            label { "features" }
                            input {
                                value: "{add_features}",
                                oninput: move |e| add_features.set(e.value()),
                            }
                            span {}
                            button { r#type: "submit", "Add machine" }
                        }
                    }
                }
            }
        }
    }
}
