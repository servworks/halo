//! Builders view: Systems assignment table + Machines grid with TOFU hostkey, live telemetry, policy & probes.

use crate::protocol::{
    BuilderInput, BuilderInspectResult, BuilderPolicy, BuilderSummary, CheckResultEntry,
    DEFAULT_SYSTEMS, HostkeyCandidateResult, SetSystemReq,
};
use crate::state::{CastStore, LoadState};
use crate::web::plural;
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::{
    kit::{Badge, ConfirmButton, Icon, PageBand, StatusDot, UsageBar},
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
fn TelemetryCard(inspect: BuilderInspectResult) -> Element {
    let mem_ratio = match (
        inspect.inventory.memory_total_bytes,
        inspect.inventory.memory_available_bytes,
    ) {
        (Some(tot), Some(avail)) if tot > 0 => {
            Some((tot.saturating_sub(avail)) as f64 / tot as f64)
        }
        _ => None,
    };
    let store_used = inspect.inventory.store_used_bytes.or_else(|| {
        match (
            inspect.inventory.store_total_bytes,
            inspect.inventory.store_free_bytes,
        ) {
            (Some(tot), Some(free)) => Some(tot.saturating_sub(free)),
            _ => None,
        }
    });
    let store_ratio = match (inspect.inventory.store_total_bytes, store_used) {
        (Some(tot), Some(used)) if tot > 0 => Some(used as f64 / tot as f64),
        _ => None,
    };

    let slots_text = [
        inspect.profile.cores.map(|c| format!("{c} cores")),
        inspect.profile.max_jobs.map(|j| format!("max-jobs {j}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    rsx! {
        div { class: "telemetry-box",
            div { class: "telemetry-head",
                strong { "Live telemetry" }
                if let Some(nv) = &inspect.profile.nix_version {
                    Badge { label: format!("nix {nv}"), tone: StatusTone::None }
                }
                if let Some(ps) = &inspect.package_system {
                    Badge { label: ps.clone(), tone: StatusTone::None }
                }
            }
            dl {
                if !slots_text.is_empty() {
                    dt { "nix slots" }
                    dd { "{slots_text}" }
                }
                if inspect.inventory.processors_total.is_some() || inspect.inventory.processors_online.is_some() {
                    dt { "processors" }
                    dd {
                        match (inspect.inventory.processors_online, inspect.inventory.processors_total) {
                            (Some(on), Some(tot)) => format!("{on} / {tot} online"),
                            (None, Some(tot)) => format!("{tot} total"),
                            (Some(on), None) => format!("{on} online"),
                            _ => "—".to_owned(),
                        }
                    }
                }
                if let Some(tot) = inspect.inventory.memory_total_bytes {
                    dt { "memory" }
                    dd {
                        if let Some(r) = mem_ratio {
                            UsageBar { ratio: r }
                            " "
                        }
                        span { class: "mute",
                            if let Some(avail) = inspect.inventory.memory_available_bytes {
                                "{format_bytes(tot.saturating_sub(avail))} / {format_bytes(tot)}"
                            } else {
                                "{format_bytes(tot)}"
                            }
                        }
                    }
                }
                if let Some(tot) = inspect.inventory.store_total_bytes {
                    dt { "nix store" }
                    dd {
                        if let Some(r) = store_ratio {
                            UsageBar { ratio: r }
                            " "
                        }
                        span { class: "mute",
                            if let Some(used) = store_used {
                                "{format_bytes(used)} / {format_bytes(tot)}"
                            } else {
                                "{format_bytes(tot)}"
                            }
                        }
                    }
                }
            }
            if !inspect.caches.is_empty() {
                div { class: "telemetry-caches",
                    for c in &inspect.caches {
                        {
                            let ratio = if c.limit_bytes > 0 {
                                Some(c.bytes as f64 / c.limit_bytes as f64)
                            } else {
                                None
                            };
                            rsx! {
                                div { class: "telemetry-cache-row",
                                    code { "{c.name}" }
                                    if let Some(r) = ratio {
                                        UsageBar { ratio: r }
                                    }
                                    span { class: "mute",
                                        "{format_bytes(c.bytes)}"
                                        if c.limit_bytes > 0 {
                                            " / {format_bytes(c.limit_bytes)}"
                                        }
                                        " · {c.entries} entries"
                                        if c.evicted_entries > 0 {
                                            " · {c.evicted_entries} evicted ({format_bytes(c.evicted_bytes)})"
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
    let probe_active = !assigned.is_empty()
        && matches!(
            ver_status.as_str(),
            "queued" | "running" | "building" | "probing"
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
    let sys_cancel = system.clone();
    let b_cancel = assigned.clone();
    let c_cancel = transport.clone();
    let sys_del = system.clone();
    let c_del = transport.clone();
    let has_assigned = !assigned.is_empty();

    rsx! {
        tr {
            td { "data-label": "System",
                span { class: "nowrap",
                    StatusDot { tone: ver_tone }
                    code { "{system}" }
                }
            }
            td { "data-label": "Builds on",
                form { class: "row inline", onsubmit: on_set,
                    select {
                        aria_label: "Builder for {system}",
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
            td { "data-label": "Verification",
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
                if probe_active {
                    " "
                    button {
                        r#type: "button",
                        class: "danger small",
                        onclick: move |_| {
                            let client = c_cancel.clone();
                            let bname = b_cancel.clone();
                            let sys = sys_cancel.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.cancel_probe(&client, &bname, &sys).await {
                                    Ok(res) => {
                                        store.set(st);
                                        on_flash.call(Flash::success(res.message));
                                    }
                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                }
                            });
                        },
                        "Cancel probe"
                    }
                }
            }
            td { "data-label": "Last test", CheckBadge { entry: check_entry } }
            td { "data-label": "", class: "num",
                span { class: "actions",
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
                    if has_assigned {
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| {
                                let client = c_del.clone();
                                let sys = sys_del.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.delete_system(&client, &sys).await {
                                        Ok(res) => {
                                            store.set(st);
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                    }
                                });
                            },
                            "Unassign"
                        }
                    }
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
    hostkey_candidate: Option<HostkeyCandidateResult>,
    inspect_result: Option<BuilderInspectResult>,
    policy_cached: Option<BuilderPolicy>,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut address = use_signal(|| machine.address.clone());
    let mut user = use_signal(|| machine.user.clone());
    let mut jobs = use_signal(|| machine.jobs.to_string());
    let mut speed = use_signal(|| machine.speed.to_string());
    let mut features = use_signal(|| machine.features.join(","));
    let mut enabled = use_signal(|| machine.enabled);
    let mut inspecting = use_signal(|| false);

    // Policy drawer fields
    let mut policy_loaded = use_signal(|| policy_cached.is_some());
    let mut pol_trusted = use_signal(|| policy_cached.as_ref().is_some_and(|p| p.trusted));
    let mut pol_labels = use_signal(|| {
        policy_cached
            .as_ref()
            .map(|p| p.labels.join(", "))
            .unwrap_or_default()
    });
    let mut pol_slots = use_signal(|| {
        policy_cached
            .as_ref()
            .map(|p| p.slots.to_string())
            .unwrap_or_else(|| "1".to_owned())
    });

    let tile_tone = if !machine.enabled {
        StatusTone::None
    } else if machine.draining || machine.host_key.is_empty() {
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
    let bn_drain = machine.name.clone();
    let bn_key = machine.name.clone();
    let bn_rm = machine.name.clone();
    let bn_save = machine.name.clone();
    let bn_inspect = machine.name.clone();
    let bn_jprobe = machine.name.clone();
    let bn_pol_load = machine.name.clone();
    let bn_pol_save = machine.name.clone();
    let bn_dismiss = machine.name.clone();
    let host_key_keep = machine.host_key.clone();
    let systems_keep = machine.systems.clone();
    let machine_for_trust = machine.clone();

    let c_check = transport.clone();
    let c_drain = transport.clone();
    let c_key = transport.clone();
    let c_rm = transport.clone();
    let c_save = transport.clone();
    let c_trust = transport.clone();
    let c_inspect = transport.clone();
    let c_jprobe = transport.clone();
    let c_pol_load = transport.clone();
    let c_pol_save = transport.clone();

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
            match st.update_builder(&client, req).await {
                Ok(res) => {
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let on_save_policy = move |e: Event<FormData>| {
        e.prevent_default();
        let client = c_pol_save.clone();
        let name = bn_pol_save.clone();
        let labels: Vec<String> = pol_labels()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let slots = pol_slots().trim().parse::<u32>().unwrap_or(0);
        let policy = BuilderPolicy {
            trusted: pol_trusted(),
            labels,
            slots,
        };
        spawn(async move {
            let mut st = store.read().clone();
            match st.save_builder_policy(&client, &name, policy).await {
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
                if machine.draining {
                    Badge { label: "draining", tone: StatusTone::Warn }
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
            if let Some(cand) = hostkey_candidate {
                if !cand.candidate.is_empty() {
                    {
                        let key_to_trust = cand.candidate.clone();
                        let m_trust = machine_for_trust.clone();
                        let client_t = c_trust.clone();
                        let dismiss_name = bn_dismiss.clone();
                        rsx! {
                            div { class: "tofu-box",
                                div { class: "tofu-head",
                                    Badge { label: "TOFU candidate (not saved)", tone: StatusTone::Warn }
                                }
                                code { class: "tofu-key", "{cand.candidate}" }
                                div { class: "actions",
                                    button {
                                        r#type: "button",
                                        class: "small",
                                        onclick: move |_| {
                                            let client = client_t.clone();
                                            let req = BuilderInput {
                                                name: m_trust.name.clone(),
                                                address: m_trust.address.clone(),
                                                user: m_trust.user.clone(),
                                                jobs: m_trust.jobs,
                                                speed: m_trust.speed,
                                                features: m_trust.features.clone(),
                                                systems: m_trust.systems.clone(),
                                                host_key: key_to_trust.clone(),
                                                enabled: m_trust.enabled,
                                            };
                                            spawn(async move {
                                                let mut st = store.read().clone();
                                                match st.update_builder(&client, req).await {
                                                    Ok(_) => {
                                                        store.set(st);
                                                        on_flash.call(Flash::success("host key trusted and saved"));
                                                    }
                                                    Err(err) => on_flash.call(Flash::error(err.message)),
                                                }
                                            });
                                        },
                                        "Trust & save"
                                    }
                                    button {
                                        r#type: "button",
                                        class: "ghost small",
                                        onclick: move |_| {
                                            store.write().hostkey_candidates.remove(&dismiss_name);
                                        },
                                        "Dismiss"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(insp) = inspect_result {
                TelemetryCard { inspect: insp }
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
                                    if res.ok {
                                        on_flash.call(Flash::success(res.message));
                                    } else {
                                        on_flash.call(Flash::error(res.message));
                                    }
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
                        let client = c_drain.clone();
                        let name = bn_drain.clone();
                        let next_drain = !machine.draining;
                        spawn(async move {
                            let mut st = store.read().clone();
                            match st.set_builder_draining(&client, &name, next_drain).await {
                                Ok(res) => {
                                    store.set(st);
                                    on_flash.call(Flash::success(res.message));
                                }
                                Err(err) => on_flash.call(Flash::error(err.message)),
                            }
                        });
                    },
                    if machine.draining { "Resume" } else { "Drain" }
                }
                button {
                    r#type: "button",
                    class: "ghost small",
                    disabled: inspecting(),
                    onclick: move |_| {
                        let client = c_inspect.clone();
                        let name = bn_inspect.clone();
                        inspecting.set(true);
                        spawn(async move {
                            let mut st = store.read().clone();
                            let res = st.inspect_builder(&client, &name).await;
                            inspecting.set(false);
                            match res {
                                Ok(_) => {
                                    store.set(st);
                                    on_flash.call(Flash::info(format!("inspected {name}")));
                                }
                                Err(err) => on_flash.call(Flash::error(err.message)),
                            }
                        });
                    },
                    if inspecting() { "Inspecting…" } else { "Inspect" }
                }
                details { class: "menu",
                    summary { "Tools ▾" }
                    div {
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: move |_| {
                                let client = c_jprobe.clone();
                                let name = bn_jprobe.clone();
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.job_probe_builder(&client, &name).await {
                                        Ok(res) => {
                                            store.set(st);
                                            on_flash.call(Flash::success(res.message));
                                        }
                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                    }
                                });
                            },
                            "Probe CI jobs"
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
                                            if res.saved {
                                                on_flash.call(Flash::success(res.message));
                                            } else {
                                                on_flash.call(Flash::warn(res.message));
                                            }
                                        }
                                        Err(err) => on_flash.call(Flash::error(err.message)),
                                    }
                                });
                            },
                            "Fetch host key"
                        }
                    }
                }
                details {
                    class: "reveal ghost",
                    ontoggle: move |_| {
                        if !policy_loaded() {
                            policy_loaded.set(true);
                            let client = c_pol_load.clone();
                            let name = bn_pol_load.clone();
                            spawn(async move {
                                let mut st = store.read().clone();
                                if let Ok(pol) = st.load_builder_policy(&client, &name).await {
                                    pol_trusted.set(pol.trusted);
                                    pol_labels.set(pol.labels.join(", "));
                                    pol_slots.set(pol.slots.to_string());
                                    store.set(st);
                                }
                            });
                        }
                    },
                    summary { "Policy" }
                    div { class: "panel",
                        form { class: "fields", onsubmit: on_save_policy,
                            label { "trusted" }
                            label { class: "check",
                                input {
                                    r#type: "checkbox",
                                    checked: pol_trusted(),
                                    onchange: move |e| pol_trusted.set(e.checked()),
                                }
                                " allow secrets & trusted CI jobs"
                            }
                            label { "labels" }
                            input {
                                placeholder: "linux, fast, gpu",
                                value: "{pol_labels}",
                                oninput: move |e| pol_labels.set(e.value()),
                            }
                            label { "CI slots" }
                            input {
                                value: "{pol_slots}",
                                oninput: move |e| pol_slots.set(e.value()),
                            }
                            span {}
                            button { r#type: "submit", class: "small", "Save policy" }
                        }
                    }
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
                            label { "features (comma separated)" }
                            textarea { rows:2,aria_label:"Features, comma separated",value: "{features}", oninput: move |e| features.set(e.value()) }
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
    systems: bool,
    on_section: EventHandler<String>,
    mut store: Signal<CastStore>,
    transport: BrowserTransport,
    is_admin: bool,
    #[props(default = false)] auto_open_add: bool,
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
            tabs: halo_plugin::kit::BandTab::sections(if systems{"systems"} else {"machines"},&[("machines","Machines","cpu"),("systems","Systems","settings")]),
            on_tab: move |id: String| on_section.call(if id == "systems"{"builders:systems".into()} else {"builders".into()}),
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
        if systems {
            section { class: "set cast-systems",
                h3 {
                    "Systems"
                    span { class: "note", "Assigned systems are verified after a settings change." }
                }
                div {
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
                    table { class: "record-table",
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
        } else {
            section { class: "set",
                h3 { "Machines" }
                div {
                    p { class: "mute",
                        "Use SSH with a pinned host key. Set up a machine with "
                        code { "ci-builder setup" }
                        ", or "
                        code { "bresilla.nix.ciBuilder" }
                        " on NixOS."
                    }
                    details { class: "reveal", open: auto_open_add,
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
                                label { "features (comma separated)" }
                                textarea { rows:2,aria_label:"Features, comma separated",
                                    value: "{add_features}",
                                    oninput: move |e| add_features.set(e.value()),
                                }
                                span {}
                                button { r#type: "submit", "Add machine" }
                            }
                        }
                    }
                    if machine_names.is_empty() {
                        halo_plugin::kit::EmptyState { icon: "cpu", title: "No machines yet", hint: "Add a machine and assign a system to verify the builder." }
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
                                        let hostkey_candidate = current
                                            .hostkey_candidates
                                            .get(mname)
                                            .cloned();
                                        let inspect_result = current
                                            .builder_inspects
                                            .get(mname)
                                            .cloned();
                                        let policy_cached = current
                                            .builder_policies
                                            .get(mname)
                                            .cloned();
                                        rsx! {
                                            MachineTile {
                                                key: "{mname}",
                                                store,
                                                machine: (*m).clone(),
                                                assigned_systems,
                                                check_entry,
                                                hostkey_candidate,
                                                inspect_result,
                                                policy_cached,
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
            }
        }
    }
}
