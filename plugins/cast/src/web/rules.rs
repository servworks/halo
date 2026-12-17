//! Repository Rules & Allowed Caches editor (matching legacy repo_rules view).

use crate::protocol::{
    DISCOVERY_ROOTS, RepoRulesCache, RepoRulesConfig, RepoRulesTrigger, RepoSettingsPayload,
    RepoSummary, RunSummary,
};
use crate::state::{CastStore, LoadState};
use crate::web::{RepoRoute, RepoTab, repo_band_tabs, repo_runs_for, status_tone};
use dioxus::prelude::*;
use halo_plugin::{kit::PageBand, web::BrowserTransport};
use halo_protocol::{Flash, StatusTone};

const RULE_MODES: &[(&str, &str)] = &[
    ("push", "Branch updates"),
    ("tag", "Tags only"),
    ("push_or_tag", "Branch updates and tags"),
    ("manual", "Manual only"),
];

fn split_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_cache_rules(raw: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for line in split_lines(raw) {
        let Some((pat, cache)) = line.split_once('=') else {
            return Err("cache routing needs pattern=cache on each line".to_owned());
        };
        let p = pat.trim();
        let c = cache.trim();
        if p.is_empty() || c.is_empty() {
            return Err("cache routing needs pattern=cache on each line".to_owned());
        }
        out.push((p.to_owned(), c.to_owned()));
    }
    Ok(out)
}

#[component]
pub fn RepoRulesView(
    mut store: Signal<CastStore>,
    repo: RepoSummary,
    all_runs: Vec<RunSummary>,
    transport: BrowserTransport,
    is_admin: bool,
    mut route: Signal<RepoRoute>,
    on_flash: EventHandler<Flash>,
) -> Element {
    let forge = if repo.forge.is_empty() {
        "pull_based".to_owned()
    } else {
        repo.forge.clone()
    };
    let runs = repo_runs_for(&repo, &all_runs);
    let latest_failed = runs
        .first()
        .is_some_and(|l| status_tone(&l.status) == StatusTone::Fail);
    let tabs = repo_band_tabs(is_admin, RepoTab::Rules, Some(runs.len()), latest_failed);

    let f_crumb = forge.clone();
    let f_tab = forge.clone();
    let o_tab = repo.owner.clone();
    let n_tab = repo.name.clone();

    let client = transport.clone();
    let full = repo.full_name.clone();
    use_resource(use_reactive((&is_admin,), move |(admin,)| {
        let c = client.clone();
        let name = full.clone();
        async move {
            if !admin {
                return;
            }
            let mut st = CastStore::default();
            st.load_repo_rules(&c, &name).await;
            let mut current = store.write();
            current.repo_settings_for = name;
            current.repo_settings = st.repo_settings;
        }
    }));
    let current = store.read().clone();

    rsx! {
        PageBand {
            title: repo.name.clone(),
            icon: "repo".to_owned(),
            crumbs: super::folder_crumbs(&repo.owner),
            tabs,
            on_crumb: move |tgt: String| {
                if tgt == "home" {
                    route.set(RepoRoute::Home);
                } else if let Some(path) = tgt.strip_prefix("folder:") {
                    route.set(RepoRoute::Owner {
                        forge: f_crumb.clone(),
                        owner: path.to_owned(),
                    });
                }
            },
            on_tab: move |tid: String| {
                if tid == "builds" {
                    route.set(RepoRoute::Repo {
                        forge: f_tab.clone(),
                        owner: o_tab.clone(),
                        name: n_tab.clone(),
                        tab: RepoTab::Builds,
                    });
                } else if tid == "refs" {
                    route.set(RepoRoute::Repo {
                        forge: f_tab.clone(),
                        owner: o_tab.clone(),
                        name: n_tab.clone(),
                        tab: RepoTab::Refs,
                    });
                }
            },
        }
        if !is_admin {
            div { class: "card empty", "only cast admins on gate.bresilla.com may do that" }
        } else if current.repo_settings_for!=repo.full_name {div{class:"card mute","Loading repository rules…"}}else {
            match &current.repo_settings {
                LoadState::Ready(settings) => rsx! {
                    RepoRulesForm {
                        store,
                        repo: repo.clone(),
                        settings: settings.clone(),
                        transport,
                        on_flash,
                    }
                },
                LoadState::Error(err) => rsx! { div { class: "flash fail", "{err}" } },
                _ => rsx! { div { class: "card mute", "Loading repository rules…" } },
            }
        }
    }
}

#[component]
fn RepoRulesForm(
    mut store: Signal<CastStore>,
    repo: RepoSummary,
    settings: RepoSettingsPayload,
    transport: BrowserTransport,
    on_flash: EventHandler<Flash>,
) -> Element {
    let cfg = settings.config.clone();
    let tr = cfg.trigger.clone();
    let ca = cfg.cache.clone();

    let default_pin_name = if ca.pin_name.is_empty() || (!ca.pin && ca.pin_name == "{name}") {
        "{name}-{system}".to_owned()
    } else {
        ca.pin_name.clone()
    };

    let mut mode = use_signal(|| {
        if tr.mode.is_empty() {
            "push".to_owned()
        } else {
            tr.mode.clone()
        }
    });
    let mut manual = use_signal(|| tr.manual);
    let mut branches = use_signal(|| tr.branches.join("\n"));
    let mut tags = use_signal(|| tr.tags.join("\n"));
    let mut branches_ignore = use_signal(|| tr.branches_ignore.join("\n"));
    let mut tags_ignore = use_signal(|| tr.tags_ignore.join("\n"));
    let mut paths = use_signal(|| tr.paths.join("\n"));
    let mut paths_ignore = use_signal(|| tr.paths_ignore.join("\n"));

    let mut cache_default = use_signal(|| ca.default.clone().unwrap_or_default());
    let mut pin_name = use_signal(|| default_pin_name);
    let mut pin = use_signal(|| ca.pin);
    let mut no_pin = use_signal(|| ca.no_pin.join("\n"));
    let mut cache_rules = use_signal(|| {
        ca.rules
            .iter()
            .map(|(a, b)| format!("{a}={b}"))
            .collect::<Vec<_>>()
            .join("\n")
    });

    let mut flake_dir = use_signal(|| {
        if cfg.flake_dir.is_empty() {
            ".".to_owned()
        } else {
            cfg.flake_dir.clone()
        }
    });
    let mut attribute = use_signal(|| {
        if cfg.attribute.is_empty() {
            "checks".to_owned()
        } else {
            cfg.attribute.clone()
        }
    });
    let mut lock_file = use_signal(|| {
        if cfg.lock_file.is_empty() {
            "flake.lock".to_owned()
        } else {
            cfg.lock_file.clone()
        }
    });
    let mut discovery_roots = use_signal(|| cfg.discovery.clone());

    let mut allowed_caches_input = use_signal(|| settings.allowed_caches.join(" "));

    let filters_count = split_lines(&branches_ignore()).len()
        + split_lines(&tags_ignore()).len()
        + split_lines(&paths()).len()
        + split_lines(&paths_ignore()).len();

    let source = if !settings.effective_source.is_empty() {
        settings.effective_source.as_str()
    } else if settings.effective.is_some() {
        settings.source.as_str()
    } else {
        "pending refresh"
    };
    let has_lua_file = settings.lua_override || source == ".cast.lua" || source == ".muros.lua";
    let effective_json =
        serde_json::to_string_pretty(&settings.effective).unwrap_or_else(|_| "null".to_owned());

    let c_save = transport.clone();
    let full_save = repo.full_name.clone();
    let on_save_rules = move |e: Event<FormData>| {
        e.prevent_default();
        let routing = match parse_cache_rules(&cache_rules()) {
            Ok(r) => r,
            Err(msg) => {
                on_flash.call(Flash::error(msg));
                return;
            }
        };
        let next = RepoRulesConfig {
            trigger: RepoRulesTrigger {
                mode: mode(),
                manual: manual(),
                branches: split_lines(&branches()),
                branches_ignore: split_lines(&branches_ignore()),
                tags: split_lines(&tags()),
                tags_ignore: split_lines(&tags_ignore()),
                paths: split_lines(&paths()),
                paths_ignore: split_lines(&paths_ignore()),
            },
            flake_dir: {
                let v = flake_dir().trim().to_owned();
                if v.is_empty() { ".".to_owned() } else { v }
            },
            attribute: {
                let v = attribute().trim().to_owned();
                if v.is_empty() { "checks".to_owned() } else { v }
            },
            lock_file: {
                let v = lock_file().trim().to_owned();
                if v.is_empty() {
                    "flake.lock".to_owned()
                } else {
                    v
                }
            },
            discovery: discovery_roots(),
            cache: RepoRulesCache {
                default: {
                    let v = cache_default().trim().to_owned();
                    if v.is_empty() { None } else { Some(v) }
                },
                pin: pin(),
                pin_name: {
                    let v = pin_name().trim().to_owned();
                    if v.is_empty() {
                        "{name}-{system}".to_owned()
                    } else {
                        v
                    }
                },
                no_pin: split_lines(&no_pin()),
                rules: routing,
            },
        };
        let client = c_save.clone();
        let full = full_save.clone();
        spawn(async move {
            let mut st = store.read().clone();
            match st.save_repo_rules(&client, &full, next).await {
                Ok(res) => {
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let c_caches = transport.clone();
    let full_caches = repo.full_name.clone();
    let on_save_caches = move |e: Event<FormData>| {
        e.prevent_default();
        let list: Vec<String> = allowed_caches_input()
            .replace(',', " ")
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let client = c_caches.clone();
        let full = full_caches.clone();
        spawn(async move {
            let mut st = store.read().clone();
            match st.set_repo_caches(&client, &full, list).await {
                Ok(res) => {
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let c_clear = transport.clone();
    let full_clear = repo.full_name.clone();
    let on_clear_caches = move |_| {
        let client = c_clear.clone();
        let full = full_clear.clone();
        spawn(async move {
            let mut st = store.read().clone();
            match st.clear_repo_caches(&client, &full).await {
                Ok(res) => {
                    allowed_caches_input.set(String::new());
                    store.set(st);
                    on_flash.call(Flash::success(res.message));
                }
                Err(err) => on_flash.call(Flash::error(err.message)),
            }
        });
    };

    let def_branch = if settings.default_branch.is_empty() {
        repo.default_branch.as_str()
    } else {
        settings.default_branch.as_str()
    };

    rsx! {
        form { class: "repo-rules", onsubmit: on_save_rules,
            p { class: "rules-source",
                span { class: "pill", "{source}" }
                " "
                if has_lua_file {
                    code { ".cast.lua" }
                    " overrides these fallback settings. Edit the file to change the active rules."
                } else {
                    "No file required. A "
                    code { ".cast.lua" }
                    " file takes precedence when present."
                }
            }
            if let Some(err) = &settings.error {
                p { class: "bad", "{err}" }
            }
            section { class: "set",
                h3 { "Triggers" }
                div {
                    div { class: "rules-grid",
                        label {
                            "Build when"
                            select {
                                value: "{mode}",
                                onchange: move |e| mode.set(e.value()),
                                for (val, lbl) in RULE_MODES {
                                    option { value: "{val}", selected: mode() == *val, "{lbl}" }
                                }
                            }
                        }
                        label { class: "rules-check",
                            input {
                                r#type: "checkbox",
                                checked: manual(),
                                onchange: move |e| manual.set(e.checked()),
                            }
                            " Allow Build now"
                        }
                        label {
                            "Branches"
                            textarea {
                                rows: "2",
                                spellcheck: "false",
                                value: "{branches}",
                                oninput: move |e| branches.set(e.value()),
                            }
                            small { class: "mute", "Empty uses {def_branch}. One pattern per line." }
                        }
                        label {
                            "Tag patterns"
                            textarea {
                                rows: "2",
                                spellcheck: "false",
                                value: "{tags}",
                                oninput: move |e| tags.set(e.value()),
                            }
                            small { class: "mute", "For tag builds. The tagged commit must belong to a selected branch." }
                        }
                    }
                    details { class: "rules-extra",
                        summary {
                            "Filters "
                            span { class: "mute", "{filters_count} configured" }
                        }
                        div { class: "rules-grid",
                            label {
                                "Ignore branches"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{branches_ignore}",
                                    oninput: move |e| branches_ignore.set(e.value()),
                                }
                            }
                            label {
                                "Ignore tags"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{tags_ignore}",
                                    oninput: move |e| tags_ignore.set(e.value()),
                                }
                            }
                            label {
                                "Only when these files change"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{paths}",
                                    oninput: move |e| paths.set(e.value()),
                                }
                                small { class: "mute", "Empty matches any file." }
                            }
                            label {
                                "Ignore changed files"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{paths_ignore}",
                                    oninput: move |e| paths_ignore.set(e.value()),
                                }
                                small { class: "mute", "Examples: docs/** or *.md" }
                            }
                        }
                    }
                }
            }
            section { class: "set",
                h3 { "Publish" }
                div {
                    div { class: "rules-grid",
                        label {
                            "Cache"
                            input {
                                class: "wide",
                                value: "{cache_default}",
                                oninput: move |e| cache_default.set(e.value()),
                            }
                            small { class: "mute", "Empty uses the server default." }
                        }
                        label {
                            "Pin name"
                            input {
                                class: "wide",
                                value: "{pin_name}",
                                oninput: move |e| pin_name.set(e.value()),
                            }
                            small { class: "mute", "{{name}}-{{system}} keeps architectures separate." }
                        }
                    }
                    label { class: "rules-check",
                        input {
                            r#type: "checkbox",
                            checked: pin(),
                            onchange: move |e| pin.set(e.checked()),
                        }
                        " Update pins after successful builds on {def_branch}"
                    }
                    details { class: "rules-extra",
                        summary { "Cache routing and pin exclusions" }
                        div { class: "rules-grid",
                            label {
                                "Do not pin these outputs"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{no_pin}",
                                    oninput: move |e| no_pin.set(e.value()),
                                }
                            }
                            label {
                                "Route outputs to caches"
                                textarea {
                                    rows: "2",
                                    spellcheck: "false",
                                    value: "{cache_rules}",
                                    oninput: move |e| cache_rules.set(e.value()),
                                }
                                small { class: "mute", "One pattern=cache per line; first match wins." }
                            }
                        }
                    }
                }
            }
            details { class: "rules-extra",
                summary {
                    "Build settings "
                    span { class: "mute", "flake, output, lock file, discovery ({discovery_roots().len()} roots)" }
                }
                div { class: "rules-grid",
                    label {
                        "Flake directory"
                        input {
                            class: "wide",
                            value: "{flake_dir}",
                            oninput: move |e| flake_dir.set(e.value()),
                        }
                    }
                    label {
                        "Output attribute"
                        input {
                            class: "wide",
                            value: "{attribute}",
                            oninput: move |e| attribute.set(e.value()),
                        }
                    }
                    label {
                        "Lock file"
                        input {
                            class: "wide",
                            value: "{lock_file}",
                            oninput: move |e| lock_file.set(e.value()),
                        }
                    }
                }
                div { class: "discovery-roots",
                    span { class: "mute", "Discovery roots (leave empty for default)" }
                    div { class: "discovery-grid",
                        for root_name in DISCOVERY_ROOTS {
                            {
                                let rname = (*root_name).to_owned();
                                let is_checked = discovery_roots().iter().any(|r| r == *root_name);
                                rsx! {
                                    label { class: "rules-check",
                                        input {
                                            r#type: "checkbox",
                                            checked: is_checked,
                                            onchange: move |e| {
                                                let mut next = discovery_roots();
                                                if e.checked() {
                                                    if !next.iter().any(|x| x == &rname) {
                                                        next.push(rname.clone());
                                                    }
                                                } else {
                                                    next.retain(|x| x != &rname);
                                                }
                                                discovery_roots.set(next);
                                            },
                                        }
                                        code { "{root_name}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "rules-actions",
                button { r#type: "submit", "Save rules" }
                span { class: "mute", "Applies on the next poll or Build now." }
            }
            details { class: "rules-extra",
                summary { "Effective configuration" }
                p { "Source: {source}" }
                if !settings.decision.is_empty() {
                    p { "{settings.decision}" }
                }
                pre { "{effective_json}" }
            }
        }
        section { class: "set",
            h3 { "Allowed caches" }
            div { class: "repo-rules",
                form { class: "rules-grid", onsubmit: on_save_caches,
                    label {
                        "Caches this repository may publish to"
                        input {
                            class: "wide",
                            value: "{allowed_caches_input}",
                            oninput: move |e| allowed_caches_input.set(e.value()),
                        }
                        small { class: "mute", "Comma or space separated. Without a list, only the server default." }
                    }
                    div { class: "rules-actions",
                        button { r#type: "submit", "Set caches" }
                        button {
                            r#type: "button",
                            class: "ghost small",
                            onclick: on_clear_caches,
                            "Reset to the server default"
                        }
                    }
                }
            }
        }
    }
}
