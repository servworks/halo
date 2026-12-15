//! Security page: ACL Policies, Policy Simulator, Posture & Compliance, Tags & Node Groups.

use super::{IssuedBanner, WarpRoute, split_csv};
use crate::protocol::{
    AddNodeGroupReq, AddPolicyRuleReq, AddPostureDefReq, AddTagDefReq, MintedWarpToken,
    PostureRecheckReq, SimulatePolicyReq, WarpSnapshot, fmt_when, short_id, simulate_policy,
};
use crate::state::WarpStore;
use dioxus::prelude::*;
use halo_plugin::{
    kit::{Badge, BandTab, ConfirmButton, Icon, PageBand},
    web::BrowserTransport,
};
use halo_protocol::{Flash, StatusTone};

#[component]
pub fn SecurityView(
    transport: BrowserTransport,
    mut store: Signal<WarpStore>,
    snap: WarpSnapshot,
    initial_tab: String,
    minted: Option<MintedWarpToken>,
    on_navigate: EventHandler<WarpRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let mut tab = use_signal(move || {
        if initial_tab.is_empty() {
            "policies".to_owned()
        } else {
            initial_tab.clone()
        }
    });

    let default_org = snap
        .organizations
        .first()
        .map(|o| o.slug.clone())
        .unwrap_or_default();

    // Policy form
    let mut pol_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut pol_net = use_signal(String::new);
    let mut pol_name = use_signal(String::new);
    let mut pol_action = use_signal(|| "allow".to_owned());
    let mut pol_src = use_signal(String::new);
    let mut pol_dst = use_signal(String::new);
    let mut pol_proto = use_signal(|| "any".to_owned());
    let mut pol_ports = use_signal(|| "*".to_owned());
    let mut pol_prio = use_signal(|| "200".to_owned());

    // Simulator form
    let default_src = snap
        .devices
        .first()
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();
    let default_dst = snap
        .devices
        .get(2)
        .or_else(|| snap.devices.get(1))
        .or_else(|| snap.devices.first())
        .map(|d| d.endpoint_id.clone())
        .unwrap_or_default();
    let mut sim_src = use_signal(move || default_src.clone());
    let mut sim_dst = use_signal(move || default_dst.clone());
    let mut sim_proto = use_signal(|| "tcp".to_owned());
    let mut sim_port = use_signal(|| "443".to_owned());
    let mut matrix_proto = use_signal(|| "tcp".to_owned());
    let mut matrix_port = use_signal(|| "443".to_owned());
    let mut selected_cell = use_signal(|| Option::<(String, String)>::None);

    // Posture forms
    let init_enf = if snap.ops.posture_enforcement.is_empty() {
        "warn".to_owned()
    } else {
        snap.ops.posture_enforcement.clone()
    };
    let mut global_enf = use_signal(move || init_enf.clone());
    let mut pos_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut pos_net = use_signal(String::new);
    let mut pos_name = use_signal(String::new);
    let mut pos_expr = use_signal(String::new);
    let mut pos_enf = use_signal(|| "warn".to_owned());
    let mut pos_rem = use_signal(String::new);

    // Tag & Group forms
    let mut tag_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut tag_name = use_signal(String::new);
    let mut tag_desc = use_signal(String::new);
    let mut tag_auto = use_signal(|| false);

    let mut grp_org = use_signal({
        let o = default_org.clone();
        move || o.clone()
    });
    let mut grp_name = use_signal(String::new);
    let mut grp_desc = use_signal(String::new);
    let mut grp_members = use_signal(String::new);

    let non_compliant = snap
        .posture_evaluations
        .iter()
        .filter(|p| !p.compliant)
        .count();
    let cur_tab = tab();
    let tabs = vec![
        BandTab {
            id: "policies".to_owned(),
            label: "Policies".to_owned(),
            icon: "private".to_owned(),
            count: Some(snap.policies.len().to_string()),
            tone: StatusTone::None,
            active: cur_tab == "policies",
        },
        BandTab {
            id: "simulator".to_owned(),
            label: "Simulator".to_owned(),
            icon: "play".to_owned(),
            count: None,
            tone: StatusTone::None,
            active: cur_tab == "simulator",
        },
        BandTab {
            id: "posture".to_owned(),
            label: "Posture".to_owned(),
            icon: "check".to_owned(),
            count: Some(snap.posture_definitions.len().to_string()),
            tone: if non_compliant > 0 {
                StatusTone::Warn
            } else {
                StatusTone::None
            },
            active: cur_tab == "posture",
        },
        BandTab {
            id: "tags".to_owned(),
            label: "Tags & Groups".to_owned(),
            icon: "attrs".to_owned(),
            count: Some((snap.tags.len() + snap.node_groups.len()).to_string()),
            tone: StatusTone::None,
            active: cur_tab == "tags",
        },
    ];

    let sim_res = store.read().policy_sim.clone();

    rsx! {
        PageBand {
            title: "Security".to_owned(),
            icon: "private".to_owned(),
            summary: Some(rsx! {
                super::RefreshControls {}
                span { "{snap.policies.len()} ACL rules · {snap.posture_definitions.len()} posture checks ({snap.ops.posture_enforcement}) · {snap.tags.len()} tags · {snap.node_groups.len()} groups" }
            }),
            tabs,
            on_tab: Some(EventHandler::new(move |next: String| tab.set(next))),
        }

        if let Some(m) = minted {
            IssuedBanner {
                minted: m,
                on_dismiss: move |_| store.write().last_minted = None,
            }
        }

        if cur_tab == "policies" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add policy rule"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = if pol_org().is_empty() { fb_org.clone() } else { pol_org() };
                                    let n = pol_net().trim().to_owned();
                                    let req = AddPolicyRuleReq {
                                        org: o,
                                        network_id: if n.is_empty() { None } else { Some(n) },
                                        name: pol_name(),
                                        action: pol_action(),
                                        src: pol_src(),
                                        dst: pol_dst(),
                                        protocol: pol_proto(),
                                        ports: pol_ports(),
                                        priority: pol_prio().parse().unwrap_or(200),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_policy(&client, req).await {
                                            Ok(r) => {
                                                pol_name.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{pol_org}", onchange: move |e| pol_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "scope" }
                                select { value: "{pol_net}", onchange: move |e| pol_net.set(e.value()),
                                    option { value: "", "Organization-wide" }
                                    for n in &snap.networks {
                                        option { value: "{n.id}", "{n.name}" }
                                    }
                                }
                                label { "name" }
                                input { required: true, placeholder: "allow-web-to-db", value: "{pol_name}", oninput: move |e| pol_name.set(e.value()) }
                                label { "action" }
                                select { value: "{pol_action}", onchange: move |e| pol_action.set(e.value()),
                                    option { value: "allow", "allow" }
                                    option { value: "deny", "deny" }
                                }
                                label { "source" }
                                input { required: true, placeholder: "tag:server or group:infra or *", value: "{pol_src}", oninput: move |e| pol_src.set(e.value()) }
                                label { "destination" }
                                input { required: true, placeholder: "tag:storage or *", value: "{pol_dst}", oninput: move |e| pol_dst.set(e.value()) }
                                label { "protocol" }
                                select { value: "{pol_proto}", onchange: move |e| pol_proto.set(e.value()),
                                    option { value: "any", "any" }
                                    option { value: "tcp", "tcp" }
                                    option { value: "udp", "udp" }
                                    option { value: "icmp", "icmp" }
                                }
                                label { "ports" }
                                input { value: "{pol_ports}", oninput: move |e| pol_ports.set(e.value()) }
                                label { "priority" }
                                input { r#type: "number", min: "1", max: "9999", value: "{pol_prio}", oninput: move |e| pol_prio.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Add policy rule" } }
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "ghost",
                    onclick: move |_| tab.set("simulator".to_owned()),
                    Icon { name: "play".to_owned(), size: 15 }
                    " Open Policy Simulator"
                }
            }

            section { class: "set",
                h3 { "ACL Policy Rules ({snap.policies.len()})" }
                div {
                    if snap.policies.is_empty() {
                        div { class: "empty", "No ACL policy rules configured." }
                    } else {
                        table {
                            thead { tr { th { class: "num", "prio" } th { "rule" } th { "action" } th { "match" } th { "traffic" } th { "" } } }
                            tbody {
                                for p in &snap.policies {
                                    {
                                        let scope = p
                                            .network_id
                                            .as_deref()
                                            .map(|nid| {
                                                snap.networks
                                                    .iter()
                                                    .find(|n| n.id == nid)
                                                    .map(|n| n.name.clone())
                                                    .unwrap_or_else(|| short_id(nid, 12))
                                            })
                                            .unwrap_or_else(|| "org-wide".to_owned());
                                        let pid = p.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { class: "num", "{p.priority}" }
                                                td {
                                                    b { "{p.name}" }
                                                    span { class: "sub", "{scope}" }
                                                    if let Some(pos) = &p.src_posture {
                                                        " "
                                                        Badge { label: format!("posture:{pos}"), tone: StatusTone::Warn }
                                                    }
                                                }
                                                td { Badge { label: p.action.clone(), tone: if p.action == "allow" { StatusTone::Ok } else { StatusTone::Fail } } }
                                                td { code { "{p.src}" } " → " code { "{p.dst}" } }
                                                td { code { "{p.protocol}" } " : " code { "{p.ports}" } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = pid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_policy(&client, &id).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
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

            if !snap.policy_revisions.is_empty() {
                section { class: "set",
                    h3 { "Policy Revisions ({snap.policy_revisions.len()})" }
                    div {
                        table {
                            thead { tr { th { class: "num", "rev" } th { "scope" } th { "source" } th { "content hash" } th { "when" } } }
                            tbody {
                                for rev in snap.policy_revisions.iter().take(20) {
                                    {
                                        let net_lbl = rev
                                            .network_id
                                            .as_deref()
                                            .map(|nid| {
                                                snap.networks
                                                    .iter()
                                                    .find(|n| n.id == nid)
                                                    .map(|n| n.name.clone())
                                                    .unwrap_or_else(|| short_id(nid, 10))
                                            })
                                            .unwrap_or_else(|| "org-wide".to_owned());
                                        rsx! {
                                            tr {
                                                td { class: "num", code { "v{rev.version}" } }
                                                td { code { "{net_lbl}" } }
                                                td { code { if rev.source.is_empty() { "control" } else { "{rev.source}" } } }
                                                td { code { "{short_id(&rev.content_hash, 16)}" } }
                                                td { class: "mute", "{fmt_when(Some(&rev.created_at))}" }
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

        if cur_tab == "simulator" {
            {
                let matrix_devs: Vec<_> = snap.devices.iter().take(16).cloned().collect();
                let mp_num: u16 = matrix_port().parse().unwrap_or(443);
                let mproto = matrix_proto();
                let active_detail = selected_cell().map(|(s_id, d_id)| {
                    let s_name = matrix_devs
                        .iter()
                        .find(|d| d.endpoint_id == s_id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| short_id(&s_id, 10));
                    let d_name = matrix_devs
                        .iter()
                        .find(|d| d.endpoint_id == d_id)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| short_id(&d_id, 10));
                    let res = simulate_policy(&snap, &s_id, &d_id, &mproto, mp_num);
                    (s_name, d_name, res)
                });
                rsx! {
                    section { class: "set",
                        h3 { "Interactive ACL Policy Matrix ({mproto}/{mp_num})" }
                        div {
                            div { class: "toolbar",
                                div { class: "filter-pills", style: "margin: 0;",
                                    for pr in ["tcp", "udp"] {
                                        {
                                            let p_owned = pr.to_owned();
                                            let on = mproto == pr;
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: if on { "fpill on" } else { "fpill" },
                                                    onclick: move |_| matrix_proto.set(p_owned.clone()),
                                                    "{pr}"
                                                }
                                            }
                                        }
                                    }
                                    for port_opt in [22u16, 80, 443, 5432] {
                                        {
                                            let ps = port_opt.to_string();
                                            let on = mp_num == port_opt;
                                            rsx! {
                                                button {
                                                    r#type: "button",
                                                    class: if on { "fpill on" } else { "fpill" },
                                                    onclick: move |_| matrix_port.set(ps.clone()),
                                                    ":{port_opt}"
                                                }
                                            }
                                        }
                                    }
                                    input {
                                        r#type: "number",
                                        min: "1",
                                        max: "65535",
                                        style: "width: 92px; height: 28px; padding: 0 8px;",
                                        value: "{matrix_port}",
                                        oninput: move |e| matrix_port.set(e.value()),
                                    }
                                }
                            }
                            if matrix_devs.is_empty() {
                                div { class: "empty", "Enroll devices to evaluate the ACL heatmap." }
                            } else {
                                div { class: "acl-matrix-wrap",
                                    table { class: "acl-matrix",
                                        thead {
                                            tr {
                                                th { "src \\ dst" }
                                                for dst in &matrix_devs {
                                                    th { "{dst.name}" }
                                                }
                                            }
                                        }
                                        tbody {
                                            for src in &matrix_devs {
                                                tr {
                                                    th { "{src.name}" }
                                                    for dst in &matrix_devs {
                                                        {
                                                            if src.endpoint_id == dst.endpoint_id {
                                                                rsx! { td { class: "acl-cell self", "—" } }
                                                            } else {
                                                                let eval = simulate_policy(
                                                                    &snap,
                                                                    &src.endpoint_id,
                                                                    &dst.endpoint_id,
                                                                    &mproto,
                                                                    mp_num,
                                                                );
                                                                let is_sel = selected_cell().as_ref()
                                                                    == Some(&(src.endpoint_id.clone(), dst.endpoint_id.clone()));
                                                                let base = if eval.matched_rule.is_none() {
                                                                    "acl-cell default"
                                                                } else if eval.allowed {
                                                                    "acl-cell allow"
                                                                } else {
                                                                    "acl-cell deny"
                                                                };
                                                                let cls = if is_sel { format!("{base} selected") } else { base.to_owned() };
                                                                let lbl = if eval.allowed {
                                                                    if eval.matched_rule.is_some() { "ALLOW" } else { "DEF✓" }
                                                                } else if eval.matched_rule.is_some() {
                                                                    "DENY"
                                                                } else {
                                                                    "DEF✕"
                                                                };
                                                                let sid = src.endpoint_id.clone();
                                                                let did = dst.endpoint_id.clone();
                                                                let tip = eval.reason.clone();
                                                                rsx! {
                                                                    td {
                                                                        class: "{cls}",
                                                                        title: "{tip}",
                                                                        onclick: move |_| selected_cell.set(Some((sid.clone(), did.clone()))),
                                                                        "{lbl}"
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
                                if let Some((sn, dn, res)) = active_detail {
                                    div { class: if res.allowed { "sim-result ok" } else { "sim-result fail" },
                                        Badge {
                                            label: if res.allowed { "ALLOW" } else { "DENY" },
                                            tone: if res.allowed { StatusTone::Ok } else { StatusTone::Fail }
                                        }
                                        code { "{sn} → {dn} ({mproto}/{mp_num})" }
                                        if let Some(rule) = &res.matched_rule {
                                            Badge { label: format!("rule: {rule}"), tone: StatusTone::None }
                                        } else {
                                            Badge { label: "default network policy", tone: StatusTone::Warn }
                                        }
                                        span { "{res.reason}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section { class: "set",
                h3 { "Policy Simulator" }
                div {
                    form {
                        class: "stack",
                        onsubmit: {
                            let c = transport.clone();
                            let fb_src = snap.devices.first().map(|d| d.endpoint_id.clone()).unwrap_or_default();
                            let fb_dst = snap.devices.get(1).or_else(|| snap.devices.first()).map(|d| d.endpoint_id.clone()).unwrap_or_default();
                            move |ev: FormEvent| {
                                ev.prevent_default();
                                let client = c.clone();
                                let src = if sim_src().is_empty() { fb_src.clone() } else { sim_src() };
                                let dst = if sim_dst().is_empty() { fb_dst.clone() } else { sim_dst() };
                                let req = SimulatePolicyReq {
                                    src,
                                    dst,
                                    protocol: sim_proto(),
                                    port: sim_port().parse().unwrap_or(443),
                                };
                                spawn(async move {
                                    let mut st = store.read().clone();
                                    match st.simulate_policy(&client, req).await {
                                        Ok(_) => store.set(st),
                                        Err(e) => on_flash.call(Flash::error(e.message)),
                                    }
                                });
                            }
                        },
                        div { class: "fields",
                            label { "source device" }
                            select { value: "{sim_src}", onchange: move |e| sim_src.set(e.value()),
                                for d in &snap.devices {
                                    {
                                        let tags_str = if d.tags.is_empty() { "no tags".to_owned() } else { d.tags.join(",") };
                                        rsx! { option { value: "{d.endpoint_id}", "{d.name} ({tags_str})" } }
                                    }
                                }
                            }
                            label { "destination device" }
                            select { value: "{sim_dst}", onchange: move |e| sim_dst.set(e.value()),
                                for d in &snap.devices {
                                    {
                                        let tags_str = if d.tags.is_empty() { "no tags".to_owned() } else { d.tags.join(",") };
                                        rsx! { option { value: "{d.endpoint_id}", "{d.name} ({tags_str})" } }
                                    }
                                }
                            }
                            label { "protocol" }
                            select { value: "{sim_proto}", onchange: move |e| sim_proto.set(e.value()),
                                option { value: "tcp", "tcp" }
                                option { value: "udp", "udp" }
                                option { value: "icmp", "icmp" }
                            }
                            label { "port" }
                            input { r#type: "number", min: "1", max: "65535", value: "{sim_port}", oninput: move |e| sim_port.set(e.value()) }
                        }
                        div { class: "actions", button { r#type: "submit", "Simulate traffic" } }
                    }
                    if let Some(res) = sim_res {
                        div { class: if res.allowed { "sim-result ok" } else { "sim-result fail" },
                            Badge {
                                label: if res.allowed { "ALLOW" } else { "DENY" },
                                tone: if res.allowed { StatusTone::Ok } else { StatusTone::Fail }
                            }
                            span { "{res.reason}" }
                        }
                    }
                }
            }
        }

        if cur_tab == "posture" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add posture check"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = if pos_org().is_empty() { fb_org.clone() } else { pos_org() };
                                    let n = pos_net().trim().to_owned();
                                    let req = AddPostureDefReq {
                                        org: o,
                                        network_id: if n.is_empty() { None } else { Some(n) },
                                        name: pos_name(),
                                        expression: pos_expr(),
                                        enforcement: pos_enf(),
                                        remediation: pos_rem(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_posture(&client, req).await {
                                            Ok(r) => {
                                                pos_name.set(String::new());
                                                pos_expr.set(String::new());
                                                pos_rem.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{pos_org}", onchange: move |e| pos_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "scope" }
                                select { value: "{pos_net}", onchange: move |e| pos_net.set(e.value()),
                                    option { value: "", "Organization-wide" }
                                    for n in &snap.networks {
                                        option { value: "{n.id}", "{n.name}" }
                                    }
                                }
                                label { "check name" }
                                input { required: true, placeholder: "kernel-up-to-date", value: "{pos_name}", oninput: move |e| pos_name.set(e.value()) }
                                label { "expression" }
                                input { required: true, placeholder: "os_version >= 6.6", value: "{pos_expr}", oninput: move |e| pos_expr.set(e.value()) }
                                label { "enforcement" }
                                select { value: "{pos_enf}", onchange: move |e| pos_enf.set(e.value()),
                                    option { value: "monitor", "monitor" }
                                    option { value: "warn", "warn" }
                                    option { value: "enforce", "enforce" }
                                }
                                label { "remediation" }
                                input { placeholder: "Upgrade host kernel", value: "{pos_rem}", oninput: move |e| pos_rem.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Add posture check" } }
                        }
                    }
                }

                form {
                    class: "inline",
                    onsubmit: {
                        let c = transport.clone();
                        move |ev: FormEvent| {
                            ev.prevent_default();
                            let client = c.clone();
                            let m = global_enf();
                            spawn(async move {
                                let mut st = store.read().clone();
                                match st.set_posture_enforcement(&client, m).await {
                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                }
                                store.set(st);
                            });
                        }
                    },
                    label { class: "mute", "Global enforcement:" }
                    select { value: "{global_enf}", onchange: move |e| global_enf.set(e.value()),
                        option { value: "monitor", "monitor" }
                        option { value: "warn", "warn" }
                        option { value: "enforce", "enforce" }
                    }
                    button { r#type: "submit", class: "small", "Update" }
                }
            }

            section { class: "set",
                h3 { "Fleet Compliance ({snap.posture_evaluations.len()})" }
                div {
                    if snap.posture_evaluations.is_empty() {
                        div { class: "empty", "No posture evaluations recorded yet." }
                    } else {
                        table {
                            thead { tr { th { "device" } th { class: "num", "score" } th { "status" } th { "passed" } th { "failed" } th { "evaluated" } th { "" } } }
                            tbody {
                                for ev in &snap.posture_evaluations {
                                    {
                                        let dev = snap.devices.iter().find(|d| d.endpoint_id == ev.endpoint_id);
                                        let dev_link = dev.map(|d| (d.endpoint_id.clone(), d.name.clone()));
                                        let ep_rec = ev.endpoint_id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td {
                                                    if let Some((ep, dname)) = dev_link {
                                                        a {
                                                            class: "peer-link",
                                                            href: "#",
                                                            onclick: move |e| {
                                                                e.prevent_default();
                                                                on_navigate.call(WarpRoute::DeviceDetail { id: ep.clone() });
                                                            },
                                                            "{dname}"
                                                        }
                                                    } else {
                                                        code { "{short_id(&ev.endpoint_id, 12)}" }
                                                    }
                                                }
                                                td { class: "num", "{ev.score}%" }
                                                td { Badge { label: if ev.compliant { "compliant" } else { "non-compliant" }, tone: if ev.compliant { StatusTone::Ok } else { StatusTone::Warn } } }
                                                td {
                                                    span { class: "tag-list",
                                                        if ev.passed.is_empty() {
                                                            span { class: "mute", "—" }
                                                        } else {
                                                            for chk in &ev.passed {
                                                                Badge { label: chk.clone(), tone: StatusTone::Ok }
                                                            }
                                                        }
                                                    }
                                                }
                                                td {
                                                    span { class: "tag-list",
                                                        if ev.failed.is_empty() {
                                                            span { class: "mute", "none" }
                                                        } else {
                                                            for chk in &ev.failed {
                                                                Badge { label: chk.clone(), tone: StatusTone::Fail }
                                                            }
                                                        }
                                                    }
                                                }
                                                td { class: "mute", "{fmt_when(Some(&ev.evaluated_at))}" }
                                                td { class: "num",
                                                    button {
                                                        r#type: "button",
                                                        class: "ghost small",
                                                        onclick: move |_| {
                                                            let client = c.clone();
                                                            let req = PostureRecheckReq { endpoint_id: ep_rec.clone() };
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.recheck_posture(&client, req).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
                                                                    Err(e) => on_flash.call(Flash::error(e.message)),
                                                                }
                                                                store.set(st);
                                                            });
                                                        },
                                                        "Recheck"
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

            section { class: "set",
                h3 { "Posture Definitions ({snap.posture_definitions.len()})" }
                div {
                    if snap.posture_definitions.is_empty() {
                        div { class: "empty", "No posture checks defined." }
                    } else {
                        table {
                            thead { tr { th { "check" } th { "expression" } th { "enforcement" } th { "remediation" } th { "" } } }
                            tbody {
                                for d in &snap.posture_definitions {
                                    {
                                        let scope = d
                                            .network_id
                                            .as_deref()
                                            .map(|nid| {
                                                snap.networks
                                                    .iter()
                                                    .find(|n| n.id == nid)
                                                    .map(|n| n.name.clone())
                                                    .unwrap_or_else(|| short_id(nid, 12))
                                            })
                                            .unwrap_or_else(|| "org-wide".to_owned());
                                        let tone = match d.enforcement.as_str() {
                                            "enforce" => StatusTone::Fail,
                                            "warn" => StatusTone::Warn,
                                            _ => StatusTone::None,
                                        };
                                        let did = d.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td {
                                                    b { "{d.name}" }
                                                    span { class: "sub", "{scope}" }
                                                }
                                                td { code { "{d.expression}" } }
                                                td { Badge { label: d.enforcement.clone(), tone } }
                                                td { if d.remediation.is_empty() { "—" } else { "{d.remediation}" } }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = did.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_posture(&client, &id).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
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
        }

        if cur_tab == "tags" {
            div { class: "toolbar",
                details { class: "reveal",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add tag definition"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = if tag_org().is_empty() { fb_org.clone() } else { tag_org() };
                                    let req = AddTagDefReq {
                                        org: o,
                                        name: tag_name(),
                                        description: tag_desc(),
                                        auto_approve: tag_auto(),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_tag(&client, req).await {
                                            Ok(r) => {
                                                tag_name.set(String::new());
                                                tag_desc.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{tag_org}", onchange: move |e| tag_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "tag name" }
                                input { required: true, placeholder: "database", value: "{tag_name}", oninput: move |e| tag_name.set(e.value()) }
                                label { "description" }
                                input { placeholder: "PostgreSQL and Redis nodes", value: "{tag_desc}", oninput: move |e| tag_desc.set(e.value()) }
                            }
                            div { class: "options",
                                label { class: "choice",
                                    input { r#type: "checkbox", checked: tag_auto(), onchange: move |e| tag_auto.set(e.checked()) }
                                    b { "Auto-approve enrollment" }
                                    span { "automatically approve devices enrolling with this tag" }
                                }
                            }
                            div { class: "actions", button { r#type: "submit", "Create tag" } }
                        }
                    }
                }

                details { class: "reveal ghost",
                    summary {
                        Icon { name: "plus".to_owned(), size: 15 }
                        "Add node group"
                    }
                    div { class: "panel",
                        form {
                            class: "stack",
                            onsubmit: {
                                let c = transport.clone();
                                let fb_org = snap.organizations.first().map(|o| o.slug.clone()).unwrap_or_default();
                                move |ev: FormEvent| {
                                    ev.prevent_default();
                                    let client = c.clone();
                                    let o = if grp_org().is_empty() { fb_org.clone() } else { grp_org() };
                                    let req = AddNodeGroupReq {
                                        org: o,
                                        name: grp_name(),
                                        description: grp_desc(),
                                        endpoint_ids: split_csv(&grp_members()),
                                    };
                                    spawn(async move {
                                        let mut st = store.read().clone();
                                        match st.add_node_group(&client, req).await {
                                            Ok(r) => {
                                                grp_name.set(String::new());
                                                grp_desc.set(String::new());
                                                grp_members.set(String::new());
                                                on_flash.call(Flash::success(r.message));
                                            }
                                            Err(e) => on_flash.call(Flash::error(e.message)),
                                        }
                                        store.set(st);
                                    });
                                }
                            },
                            div { class: "fields",
                                label { "organization" }
                                select { value: "{grp_org}", onchange: move |e| grp_org.set(e.value()),
                                    for o in &snap.organizations {
                                        option { value: "{o.slug}", "{o.name} ({o.slug})" }
                                    }
                                }
                                label { "group name" }
                                input { required: true, placeholder: "edge-nodes", value: "{grp_name}", oninput: move |e| grp_name.set(e.value()) }
                                label { "description" }
                                input { placeholder: "Public ingress fleet", value: "{grp_desc}", oninput: move |e| grp_desc.set(e.value()) }
                                label { "member devices" }
                                input { placeholder: "hive,nas (comma-separated hostnames or IDs)", value: "{grp_members}", oninput: move |e| grp_members.set(e.value()) }
                            }
                            div { class: "actions", button { r#type: "submit", "Create node group" } }
                        }
                    }
                }
            }

            section { class: "set",
                h3 { "Tag Definitions ({snap.tags.len()})" }
                div {
                    if snap.tags.is_empty() {
                        div { class: "empty", "No tag definitions configured." }
                    } else {
                        table {
                            thead { tr { th { "tag" } th { "description" } th { "enrollment" } th { class: "num", "devices" } th { "" } } }
                            tbody {
                                for t in &snap.tags {
                                    {
                                        let count = snap.devices.iter().filter(|d| d.tags.contains(&t.name)).count();
                                        let tid = t.id.clone();
                                        let c = transport.clone();
                                        rsx! {
                                            tr {
                                                td { code { "tag:{t.name}" } }
                                                td { if t.description.is_empty() { "—" } else { "{t.description}" } }
                                                td { Badge { label: if t.auto_approve { "auto-approve" } else { "manual" }, tone: if t.auto_approve { StatusTone::Ok } else { StatusTone::None } } }
                                                td { class: "num", "{count}" }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = tid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_tag(&client, &id).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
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

            section { class: "set",
                h3 { "Node Groups ({snap.node_groups.len()})" }
                div {
                    if snap.node_groups.is_empty() {
                        div { class: "empty", "No node groups configured." }
                    } else {
                        table {
                            thead { tr { th { "group" } th { "HA failover" } th { "description" } th { "members" } th { "" } } }
                            tbody {
                                for g in &snap.node_groups {
                                    {
                                        let gid = g.id.clone();
                                        let c = transport.clone();
                                        let leader_name = g.active_endpoint_id.as_deref().map(|ep| {
                                            snap.devices
                                                .iter()
                                                .find(|d| d.endpoint_id == ep)
                                                .map(|d| d.name.clone())
                                                .unwrap_or_else(|| short_id(ep, 8))
                                        });
                                        rsx! {
                                            tr {
                                                td { code { "group:{g.name}" } }
                                                td {
                                                    if g.ha_enabled {
                                                        Badge { label: "HA enabled", tone: StatusTone::Ok }
                                                        if let Some(leader) = leader_name {
                                                            " "
                                                            Badge { label: format!("leader: {leader}"), tone: StatusTone::Ok }
                                                        }
                                                    } else {
                                                        span { class: "mute", "standard" }
                                                    }
                                                }
                                                td { if g.description.is_empty() { "—" } else { "{g.description}" } }
                                                td {
                                                    span { class: "tag-list",
                                                        if !g.members.is_empty() {
                                                            for m in &g.members {
                                                                {
                                                                    let lbl = snap
                                                                        .devices
                                                                        .iter()
                                                                        .find(|d| d.endpoint_id == m.endpoint_id)
                                                                        .map(|d| d.name.clone())
                                                                        .unwrap_or_else(|| short_id(&m.endpoint_id, 8));
                                                                    let is_leader = g.active_endpoint_id.as_deref() == Some(m.endpoint_id.as_str());
                                                                    rsx! {
                                                                        Badge {
                                                                            label: format!("{lbl} (p{})", m.priority),
                                                                            tone: if is_leader { StatusTone::Ok } else { StatusTone::None }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        } else if g.endpoint_ids.is_empty() {
                                                            span { class: "mute", "empty" }
                                                        } else {
                                                            for ep in &g.endpoint_ids {
                                                                {
                                                                    let lbl = snap
                                                                        .devices
                                                                        .iter()
                                                                        .find(|d| d.endpoint_id == *ep)
                                                                        .map(|d| d.name.clone())
                                                                        .unwrap_or_else(|| short_id(ep, 8));
                                                                    rsx! { Badge { label: lbl, tone: StatusTone::None } }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                td { class: "num",
                                                    ConfirmButton {
                                                        label: "Delete".to_owned(),
                                                        on_confirm: move |_| {
                                                            let client = c.clone();
                                                            let id = gid.clone();
                                                            spawn(async move {
                                                                let mut st = store.read().clone();
                                                                match st.delete_node_group(&client, &id).await {
                                                                    Ok(r) => on_flash.call(Flash::success(r.message)),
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
        }
    }
}
