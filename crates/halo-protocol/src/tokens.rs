//! Canonical Servworks design tokens, service registry, icons, and CSS generator.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceScope {
    Public,
    Overlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ServiceEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub host: &'static str,
    pub url: &'static str,
    pub icon: &'static str,
    pub scope: ServiceScope,
    pub description: &'static str,
}

pub const TOKENS: &[(&str, &str)] = &[
    ("font", r#""Goku", ui-monospace, monospace"#),
    ("code-font", r#""Goku", ui-monospace, monospace"#),
    ("font-size", "14px"),
    ("font-small", "13px"),
    ("font-tiny", "12px"),
    ("line-height", "1.6"),
    ("accent-hue", "210"),
    ("accent-saturation", "65%"),
    ("accent-lightness", "50%"),
    ("light-bg", "#ffffff"),
    ("light-fg", "#1a1a1a"),
    ("light-mute", "#56616f"),
    ("light-tint", "5%"),
    ("dark-bg", "#1e1f20"),
    ("dark-fg", "#f2f2f2"),
    ("dark-mute", "#9ca3af"),
    ("dark-tint", "8%"),
    ("space", "8px"),
    ("radius", "8px"),
    ("radius-small", "6px"),
    ("radius-large", "12px"),
    ("page-width", "1280px"),
    ("header-height", "51px"),
    ("context-height", "42px"),
    ("tab-height", "40px"),
    ("header-gap", "4px"),
    ("header-padding", "20px"),
    ("header-border", "2px"),
    ("logo-size", "24px"),
    ("logo-pad-y", "0px"),
    ("logo-pad-x", "0px"),
    ("brand-gap", "12px"),
    ("nav-height", "32px"),
    ("nav-pad", "12px"),
    ("nav-radius", "8px"),
    ("account-gap", "12px"),
    ("hover-tint", "14%"),
    ("nav-hover", "9%"),
    ("nav-active", "18%"),
    ("sidebar-item-height", "36px"),
];

pub const SERVICES: &[ServiceEntry] = &[
    ServiceEntry {
        id: "warp",
        name: "warp",
        host: "warp.bresilla.com",
        url: "https://warp.bresilla.com/",
        icon: "globe",
        scope: ServiceScope::Overlay,
        description: "Warp mesh & tunnels",
    },
    ServiceEntry {
        id: "veco",
        name: "veco",
        host: "veco.bresilla.com",
        url: "https://veco.bresilla.com/",
        icon: "repo",
        scope: ServiceScope::Overlay,
        description: "Repositories & wikis",
    },
    ServiceEntry {
        id: "cast",
        name: "cast",
        host: "cast.bresilla.com",
        url: "https://cast.bresilla.com/",
        icon: "builds",
        scope: ServiceScope::Overlay,
        description: "CI builds & builders",
    },
    ServiceEntry {
        id: "bank",
        name: "bank",
        host: "bank.bresilla.com",
        url: "https://bank.bresilla.com/",
        icon: "database",
        scope: ServiceScope::Overlay,
        description: "Nix binary caches",
    },
    ServiceEntry {
        id: "silo",
        name: "silo",
        host: "silo.bresilla.com",
        url: "https://silo.bresilla.com/",
        icon: "box",
        scope: ServiceScope::Overlay,
        description: "S3 object storage",
    },
    ServiceEntry {
        id: "gate",
        name: "gate",
        host: "gate.bresilla.com",
        url: "https://gate.bresilla.com/ui/apps",
        icon: "user",
        scope: ServiceScope::Overlay,
        description: "Identity & passkeys",
    },
    ServiceEntry {
        id: "info",
        name: "info",
        host: "info.bresilla.com",
        url: "https://info.bresilla.com/",
        icon: "server",
        scope: ServiceScope::Overlay,
        description: "Hive, nest & backups",
    },
];

pub const ICONS: &[(&str, &str)] = &[
    (
        "public",
        r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7z"/><circle cx="12" cy="12" r="3"/>"#,
    ),
    (
        "private",
        r#"<rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#,
    ),
    (
        "copy",
        r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#,
    ),
    (
        "pull",
        r#"<path d="M7 17a5 5 0 1 1 1-9.9A6 6 0 0 1 19 9a4 4 0 0 1 0 8"/><path d="M12 11v9M9 17l3 3 3-3"/>"#,
    ),
    (
        "push",
        r#"<path d="M7 17a5 5 0 1 1 1-9.9A6 6 0 0 1 19 9a4 4 0 0 1 0 8"/><path d="M12 20v-9M9 14l3-3 3 3"/>"#,
    ),
    ("pins", r#"<path d="M9 3h6l-1 7 4 4H6l4-4zM12 14v7"/>"#),
    (
        "paths",
        r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-4-4"/>"#,
    ),
    (
        "settings",
        r#"<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>"#,
    ),
    (
        "repo",
        r#"<path d="M4 19V5a2 2 0 0 1 2-2h13v16H6a2 2 0 0 0-2 2"/><path d="M19 19H6"/>"#,
    ),
    (
        "builds",
        r#"<path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1"/>"#,
    ),
    (
        "attrs",
        r#"<path d="M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"/>"#,
    ),
    (
        "overview",
        r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>"#,
    ),
    (
        "server",
        r#"<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>"#,
    ),
    (
        "box",
        r#"<path d="M21 8l-9-5-9 5 9 5 9-5z"/><path d="M3 8v8l9 5 9-5V8"/><path d="M12 13v8"/>"#,
    ),
    (
        "clock",
        r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
    ),
    (
        "globe",
        r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a14 14 0 0 1 0 18M12 3a14 14 0 0 0 0 18"/>"#,
    ),
    (
        "folder",
        r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
    ),
    (
        "history",
        r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3 2"/>"#,
    ),
    (
        "drive",
        r#"<rect x="3" y="6" width="18" height="12" rx="2"/><path d="M7 14h.01M11 14h6"/>"#,
    ),
    (
        "database",
        r#"<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v6c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12v6c0 1.7 3.6 3 8 3s8-1.3 8-3v-6"/>"#,
    ),
    ("snow", r#"<path d="M12 2v20M4 7l16 10M20 7L4 17"/>"#),
    (
        "disk",
        r#"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2"/>"#,
    ),
    (
        "user",
        r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c0-4 4-6 8-6s8 2 8 6"/>"#,
    ),
    (
        "org",
        r#"<circle cx="8" cy="8" r="3"/><circle cx="16" cy="8" r="3"/><path d="M2 20c0-3 3-5 6-5s6 2 6 5M14 15c3 0 8 1 8 5"/>"#,
    ),
    ("plus", r#"<path d="M12 5v14M5 12h14"/>"#),
    (
        "trash",
        r#"<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>"#,
    ),
    (
        "cpu",
        r#"<rect x="6" y="6" width="12" height="12" rx="2"/><path d="M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4"/>"#,
    ),
    (
        "key",
        r#"<circle cx="8" cy="15" r="4"/><path d="M11 12l9-9M16 7l3 3"/>"#,
    ),
    ("pin", r#"<path d="M12 17v5M8 3h8l-1 6 3 4H6l3-4z"/>"#),
    ("check", r#"<path d="M5 12l5 5 9-10"/>"#),
    ("x", r#"<path d="M6 6l12 12M18 6L6 18"/>"#),
    (
        "search",
        r#"<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>"#,
    ),
    (
        "image",
        r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="M21 16l-5-5-9 9"/>"#,
    ),
    (
        "play",
        r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 9l5 3-5 3z"/>"#,
    ),
    (
        "news",
        r#"<path d="M5 4h11a2 2 0 0 1 2 2v14H6a2 2 0 0 1-2-2V5a1 1 0 0 1 1-1z"/><path d="M18 9h2v9a2 2 0 0 1-2 2M8 8h6M8 12h6M8 16h4"/>"#,
    ),
    (
        "code",
        r#"<path d="M8 7l-5 5 5 5M16 7l5 5-5 5M14 4l-4 16"/>"#,
    ),
    (
        "book",
        r#"<path d="M4 5a2 2 0 0 1 2-2h13v16H6a2 2 0 0 0-2 2z"/><path d="M4 21V5M8 7h7"/>"#,
    ),
    ("download", r#"<path d="M12 4v11M7 10l5 5 5-5M5 20h14"/>"#),
    (
        "music",
        r#"<path d="M9 18V5l11-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="17" cy="16" r="3"/>"#,
    ),
    (
        "refresh",
        r#"<path d="M21 12a9 9 0 1 1-2.6-6.4L21 8"/><path d="M21 3v5h-5"/>"#,
    ),
];

pub const PAGE_NAMES: &[&str] = &[
    "caches",
    "repositories",
    "builders",
    "settings",
    "new cache",
    "pins",
    "sign in",
    "peers",
    "groups",
    "access",
    "new peer",
];

pub fn icon_path(name: &str) -> &'static str {
    ICONS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| *v)
        .unwrap_or(r#"<circle cx="12" cy="12" r="6"/>"#)
}

pub fn token_value(name: &str) -> Option<&'static str> {
    TOKENS.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// Generates `:root` custom properties and surface variables from `TOKENS`.
pub fn generate_tokens_css() -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(":root {\n");
    for (k, v) in TOKENS {
        out.push_str("  --site-");
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str(";\n");
    }
    out.push_str(
        r#"  --s1: calc(var(--site-space) * 0.5);
  --s2: var(--site-space);
  --s3: calc(var(--site-space) * 1.5);
  --s4: calc(var(--site-space) * 2);
  --s5: calc(var(--site-space) * 3);
  --s6: calc(var(--site-space) * 4);
  --s7: calc(var(--site-space) * 5);
  --s8: calc(var(--site-space) * 6);
  --site-accent: hsl(var(--site-accent-hue) var(--site-accent-saturation) var(--site-accent-lightness));
  --accent: var(--site-accent);
  --accent-hover: color-mix(in srgb, var(--accent) 85%, #000);
  --on-accent: #ffffff;
  --ok: #22c55e;
  --warn: #eab308;
  --bad: #ef4444;
  --bg: var(--site-light-bg);
  --fg: var(--site-light-fg);
  --mute: var(--site-light-mute);
  --tint: var(--site-light-tint);
  --page: color-mix(in srgb, var(--accent) var(--tint), var(--bg));
  --raised: color-mix(in srgb, var(--accent) calc(var(--tint) * 1.4), var(--bg));
  --panel: color-mix(in srgb, var(--accent) calc(var(--tint) * 2.1), var(--bg));
  --field: var(--bg);
  --hover: color-mix(in srgb, var(--accent) var(--site-hover-tint), transparent);
  --line: color-mix(in srgb, var(--fg) 12%, transparent);
  --line-strong: color-mix(in srgb, var(--fg) 22%, transparent);
  --accent-ink: color-mix(in srgb, var(--accent) 85%, var(--fg));
  --site-band-bg: color-mix(in srgb, var(--accent) calc(var(--tint) * 1.6), var(--bg));
  --menu-surface: var(--raised);
  --popup-shadow: 0 12px 32px rgba(0, 0, 0, 0.16);
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: var(--site-dark-bg);
    --fg: var(--site-dark-fg);
    --mute: var(--site-dark-mute);
    --tint: var(--site-dark-tint);
    --accent-ink: color-mix(in srgb, var(--accent) 70%, #ffffff);
  }
}
:root[data-theme="dark"] {
  --bg: var(--site-dark-bg);
  --fg: var(--site-dark-fg);
  --mute: var(--site-dark-mute);
  --tint: var(--site-dark-tint);
  --accent-ink: color-mix(in srgb, var(--accent) 70%, #ffffff);
}
"#,
    );
    out
}

/// Generates the full stylesheet shared across all 7 halo apps.
pub fn generate_full_css() -> String {
    let mut css = generate_tokens_css();
    css.push_str(BASE_CSS);
    css
}

const BASE_CSS: &str = r#"
html { min-height: 100%; overscroll-behavior: none; background: var(--page);
  scrollbar-color: color-mix(in srgb, var(--accent) 50%, transparent) transparent; accent-color: var(--accent); }
body { margin: 0; min-height: 100vh; font: var(--site-font-size)/var(--site-line-height) var(--site-font); color: var(--fg);
  background: var(--page); -webkit-font-smoothing: antialiased; }
main { width: min(var(--site-page-width), calc(100% - 32px)); margin: 0 auto; padding: var(--s5) 0 var(--s8); box-sizing: border-box; }
a { color: var(--accent-ink); text-decoration-thickness: 1px; text-underline-offset: 3px; }
::selection { background: color-mix(in srgb, var(--accent) 40%, transparent); }

header.halo-header { display: flex; position: sticky; top: 0; z-index: 20; align-items: center; gap: var(--site-header-gap);
  box-sizing: border-box; padding: 0 var(--site-header-padding); min-height: var(--site-header-height);
  background: color-mix(in srgb, var(--site-accent) calc(var(--tint) * 2.5), var(--bg));
  border-bottom: var(--site-header-border) solid var(--site-accent); }
header.halo-header a { color: inherit; text-decoration: none; font-size: var(--site-font-size); }
header.halo-header .brand { font-weight: 600; letter-spacing: 0.02em; padding-right: calc(var(--site-brand-gap) + 6px);
  margin-right: calc(var(--site-brand-gap) - var(--site-header-gap));
  border-right: 1px solid color-mix(in srgb, var(--site-accent) 30%, transparent); display: inline-flex; align-items: center; gap: 8px; }
header.halo-header nav { display: flex; gap: var(--site-header-gap); overflow-x: auto; }
header.halo-header nav a, header.halo-header nav button.nav-link { display: inline-flex; align-items: center; gap: 6px;
  height: var(--site-nav-height); box-sizing: border-box; padding: 0 var(--site-nav-pad); border-radius: var(--site-nav-radius);
  color: var(--mute); white-space: nowrap; background: transparent; border: 0; cursor: pointer; font: inherit;
  transition: background-color 120ms ease, color 120ms ease; }
header.halo-header nav a:hover, header.halo-header nav button.nav-link:hover { color: var(--fg);
  background: color-mix(in srgb, var(--site-accent) var(--site-nav-hover), transparent); filter: none; }
header.halo-header nav a.on, header.halo-header nav button.nav-link.on { color: var(--fg);
  background: color-mix(in srgb, var(--site-accent) var(--site-nav-active), transparent); }
header.halo-header .who { margin-left: auto; display: flex; gap: var(--site-account-gap); align-items: center; flex: none; }
header.halo-header .who a.item, header.halo-header .who button.item { display: inline-flex; align-items: center; gap: 6px;
  height: var(--site-nav-height); padding: 0 var(--site-nav-pad); border-radius: var(--site-nav-radius);
  color: var(--fg); background: transparent; border: 1px solid color-mix(in srgb, var(--site-accent) 40%, transparent);
  font: inherit; cursor: pointer; white-space: nowrap; }
header.halo-header .who a.item:hover, header.halo-header .who button.item:hover { border-color: var(--site-accent); filter: none; }

h1 { font-size: 28px; line-height: 1.2; font-weight: normal; letter-spacing: -0.01em; margin: 0;
  display: flex; gap: var(--s3); align-items: center; flex-wrap: wrap; }
h2 { font-size: 16px; color: var(--fg); margin: var(--s5) 0 var(--s3); }
.top { display: flex; justify-content: space-between; align-items: center; gap: var(--s3); flex-wrap: wrap; }
.pagehead { display: flex; justify-content: space-between; align-items: flex-end; gap: var(--s4); flex-wrap: wrap;
  margin: 0 0 var(--s5); padding-bottom: var(--s3); border-bottom: 1px solid var(--line); }
.crumbs { margin: 0 0 var(--s2); font-size: var(--site-font-small); display: flex; gap: var(--s1); flex-wrap: wrap; color: var(--mute); }
.summary { color: var(--mute); font-size: var(--site-font-small); display: flex; gap: var(--s2); flex-wrap: wrap; align-items: center; }
.mute { color: var(--mute); }

.card { border: 1px solid var(--line); border-radius: var(--site-radius-large); padding: var(--s4) var(--s5); margin: 0 0 var(--s3);
  background: var(--raised); display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--s2); }
.stats { display: flex; gap: var(--s5); flex-wrap: wrap; }
.stats div b { display: block; font-size: 20px; color: var(--accent-ink); font-weight: normal; }
.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(280px, 100%), 1fr)); gap: var(--s4); margin-bottom: var(--s5); }
.tile { border: 1px solid var(--line); border-radius: var(--site-radius-large); padding: var(--s4) var(--s5); background: var(--raised);
  display: flex; flex-direction: column; gap: var(--s3); min-width: 0; }
.tile h3 { margin: 0; font-size: 16px; font-weight: normal; display: flex; flex-wrap: wrap; align-items: center; gap: var(--s1); color: var(--accent-ink); }
.tile dl { margin: 0; display: grid; grid-template-columns: auto 1fr; gap: 4px var(--s4); font-size: var(--site-font-small); }
.tile dt { color: var(--mute); }
.tile dd { margin: 0; overflow-wrap: anywhere; }

section.set { border: 1px solid var(--line); border-radius: var(--site-radius-large); margin: 0 0 var(--s5); background: var(--raised); overflow: hidden; }
section.set > h3 { margin: 0; padding: var(--s3) var(--s5); font-size: var(--site-font-size); border-bottom: 1px solid var(--line); background: var(--panel);
  display: flex; align-items: center; justify-content: space-between; gap: var(--s2); }
section.set > .body { padding: var(--s4) var(--s5); }
section.set.danger { border-color: color-mix(in srgb, var(--bad) 60%, transparent); }
section.set.danger > h3 { color: var(--bad); background: color-mix(in srgb, var(--bad) 8%, var(--raised)); }

table { width: 100%; border-collapse: collapse; }
th, td { text-align: left; padding: var(--s2) var(--s3); border-bottom: 1px solid var(--line); vertical-align: middle; }
th { color: var(--fg); background: var(--panel); font-weight: 500; font-size: var(--site-font-small); }
tbody tr:last-child td { border-bottom: 0; }
tbody tr:hover td { background: color-mix(in srgb, var(--accent) 5%, transparent); }
.num { text-align: right; white-space: nowrap; font-variant-numeric: tabular-nums; }
.empty { text-align: center; padding: var(--s6) var(--s4); color: var(--mute); }
.scroll { overflow-x: auto; }

code, pre { font-family: var(--site-code-font); font-size: 0.94em;
  background: color-mix(in srgb, var(--accent) 11%, transparent); padding: 2px 6px; border-radius: var(--site-radius-small); overflow-wrap: anywhere; }
pre { padding: var(--s4) var(--s5); white-space: pre-wrap; margin: 0; line-height: 1.65; border-radius: var(--site-radius); border: 1px solid var(--line); }
pre.logview { max-height: 560px; overflow: auto; font-size: var(--site-font-tiny); background: #0f1115; color: #e5e7eb; }

.tabs { display: flex; overflow-x: auto; margin: var(--s4) 0; border-bottom: 1px solid var(--line); gap: 4px; }
.tabs button, .tabs a { display: inline-flex; flex: none; align-items: center; gap: 6px; height: var(--site-tab-height);
  box-sizing: border-box; padding: 0 var(--site-nav-pad); white-space: nowrap; color: var(--mute); text-decoration: none;
  background: transparent; border: 0; border-bottom: 2px solid transparent; cursor: pointer; font: inherit; border-radius: 0; }
.tabs button:hover, .tabs a:hover { color: var(--fg); filter: none; }
.tabs button.on, .tabs a.on { color: var(--fg); border-bottom-color: var(--accent); }

.pill { display: inline-flex; align-items: center; height: 22px; box-sizing: border-box; font-size: var(--site-font-tiny); padding: 0 10px;
  border-radius: 999px; color: var(--accent-ink); background: color-mix(in srgb, var(--accent) 14%, transparent);
  border: 1px solid color-mix(in srgb, var(--accent) 30%, transparent); white-space: nowrap; }
.pill.ok { color: var(--ok); background: color-mix(in srgb, var(--ok) 13%, transparent); border-color: color-mix(in srgb, var(--ok) 35%, transparent); }
.pill.warn { color: color-mix(in srgb, var(--warn) 80%, var(--fg)); background: color-mix(in srgb, var(--warn) 14%, transparent); border-color: color-mix(in srgb, var(--warn) 40%, transparent); }
.pill.fail { color: var(--bad); background: color-mix(in srgb, var(--bad) 12%, transparent); border-color: color-mix(in srgb, var(--bad) 40%, transparent); }
.pill.none { color: var(--mute); background: transparent; border-color: var(--line); }

.st { display: inline-block; width: 9px; height: 9px; border-radius: 50%; margin-right: 6px; background: var(--mute); vertical-align: middle; }
.st.ok { background: var(--ok); }
.st.warn { background: var(--warn); }
.st.fail { background: var(--bad); }

.bar { width: 110px; height: 6px; border-radius: 3px; background: var(--line); display: inline-block; vertical-align: middle; margin-right: 8px; overflow: hidden; }
.bar i { display: block; height: 100%; background: var(--ok); }
.bar i.warn { background: var(--warn); }
.bar i.fail { background: var(--bad); }

.flash { border: 1px solid var(--line-strong); border-left: 3px solid var(--accent); border-radius: var(--site-radius);
  padding: var(--s3) var(--s4); margin: 0 0 var(--s4); background: color-mix(in srgb, var(--accent) 9%, var(--page));
  display: flex; justify-content: space-between; align-items: center; gap: var(--s3); }
.flash.ok { border-left-color: var(--ok); }
.flash.warn { border-left-color: var(--warn); }
.flash.fail { border-left-color: var(--bad); }

input, select, textarea { font: inherit; color: inherit; box-sizing: border-box; padding: 8px 12px; border-radius: var(--site-radius);
  border: 1px solid var(--line-strong); background: var(--field); outline: none; }
input:focus, select:focus, textarea:focus { border-color: var(--accent); box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 22%, transparent); }
button { font: inherit; cursor: pointer; padding: 8px 14px; border-radius: var(--site-radius); color: var(--on-accent); background: var(--accent);
  border: 1px solid var(--accent); transition: filter 120ms ease, background-color 120ms ease; }
button:hover { filter: brightness(1.08); }
button:disabled { background: var(--panel); border-color: var(--line); color: var(--mute); cursor: default; filter: none; }
button.ghost { background: transparent; color: var(--accent-ink); border-color: var(--line-strong); }
button.ghost:hover { background: var(--hover); border-color: var(--accent); filter: none; }
button.danger { background: transparent; color: var(--bad); border-color: color-mix(in srgb, var(--bad) 60%, transparent); }
button.danger:hover { background: color-mix(in srgb, var(--bad) 10%, transparent); filter: none; }
button.small { padding: 4px 10px; font-size: var(--site-font-small); }

.tb { display: flex; gap: var(--s2); align-items: center; margin: 0 0 var(--s3); flex-wrap: wrap; }
.tb .spacer { flex: 1; }
.fields { display: grid; grid-template-columns: max-content 1fr; gap: var(--s2) var(--s4); align-items: center; }
.fields label { color: var(--mute); font-size: var(--site-font-small); }
.row { display: flex; gap: var(--s2); flex-wrap: wrap; align-items: center; }
.cols { display: grid; grid-template-columns: minmax(0, 1fr) 300px; gap: var(--s4); align-items: start; }

.site-palette-backdrop { position: fixed; inset: 0; z-index: 9999; display: grid; grid-template-rows: 12% 74% 1fr;
  justify-items: center; align-items: start; padding: 0 16px; background: rgba(0, 0, 0, 0.45); }
.site-palette { grid-row: 2; width: 100%; max-width: 540px; max-height: 100%; display: flex; flex-direction: column; overflow: hidden;
  border-radius: var(--site-radius-large); border: 1px solid var(--line-strong); background: var(--page); color: var(--fg);
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.35); }
.site-palette-head { display: flex; align-items: center; gap: 10px; padding: 12px 16px; border-bottom: 1px solid var(--line); background: var(--panel); }
.site-palette-input { flex: 1; min-width: 0; border: 0; background: transparent; padding: 0; }
.site-palette-input:focus { box-shadow: none; }
.site-palette-list { overflow-y: auto; padding: 8px; display: flex; flex-direction: column; gap: 2px; }
.site-palette-item { display: flex; align-items: center; gap: 12px; padding: 8px 10px; border: 0; border-radius: var(--site-radius);
  background: transparent; color: var(--fg); text-decoration: none; text-align: left; width: 100%; cursor: pointer; }
.site-palette-item:hover, .site-palette-item.active { background: color-mix(in srgb, var(--site-accent) var(--site-nav-active), transparent); filter: none; }
.site-palette-meta { margin-left: auto; font-size: var(--site-font-tiny); color: var(--mute); }

.modal-backdrop { position: fixed; inset: 0; z-index: 9000; display: grid; place-items: center; padding: 16px; background: rgba(0, 0, 0, 0.5); }
.modal-card { width: min(560px, 100%); max-height: 85vh; overflow: auto; border: 1px solid var(--line-strong);
  border-radius: var(--site-radius-large); background: var(--page); padding: var(--s5); }

.langbar { display: flex; height: 8px; border-radius: 999px; overflow: hidden; gap: 2px; margin: var(--s2) 0; }
.markdown-body { line-height: 1.7; }
.markdown-body pre { margin: var(--s3) 0; }
.diff-add { color: #22c55e; }
.diff-del { color: #ef4444; }
.diff-hunk { color: #60a5fa; }

@media (max-width: 900px) { .cols { grid-template-columns: minmax(0, 1fr); } }
@media (max-width: 640px) { main { width: calc(100% - 16px); padding: var(--s3) 0 var(--s6); } .fields { grid-template-columns: minmax(0, 1fr); } }
"#;
