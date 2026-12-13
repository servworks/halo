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
    ("font", r#""Goku", monospace"#),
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
    (
        "shield",
        r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>"#,
    ),
    (
        "lock",
        r#"<rect x="4" y="11" width="16" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#,
    ),
    (
        "unlock",
        r#"<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 9.9-1"/>"#,
    ),
    ("list", r#"<path d="M4 6h16M4 12h16M4 18h16"/>"#),
    (
        "star",
        r#"<path d="M12 2.5l2.9 5.88 6.5.94-4.7 4.58 1.11 6.47L12 17.3l-5.81 3.07 1.11-6.47-4.7-4.58 6.5-.94z"/>"#,
    ),
    (
        "pr",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5v7M18 15.5V9a3 3 0 0 0-3-3h-3"/><path d="M14 4l-2 2 2 2"/>"#,
    ),
    (
        "fork",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="12" cy="18" r="2.5"/><path d="M6 8.5v1.5a3 3 0 0 0 3 3h6a3 3 0 0 0 3-3V8.5M12 13v2.5"/>"#,
    ),
    ("activity", r#"<path d="M2 12h4l3-7 5 14 3-7h5"/>"#),
    (
        "external",
        r#"<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>"#,
    ),
    (
        "calendar",
        r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M16 3v4M8 3v4M3 10h18"/>"#,
    ),
    (
        "link",
        r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#,
    ),
    ("chevron-right", r#"<path d="M9 6l6 6-6 6"/>"#),
    (
        "broadcast",
        r#"<circle cx="12" cy="12" r="2" fill="currentColor" stroke="none"/><path d="M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.5 5.5a9.2 9.2 0 0 0 0 13M18.5 5.5a9.2 9.2 0 0 1 0 13"/>"#,
    ),
    (
        "bot",
        r#"<rect x="3" y="11" width="18" height="10" rx="2"/><circle cx="12" cy="5" r="2"/><path d="M12 7v4"/><line x1="8" y1="16" x2="8" y2="16"/><line x1="16" y1="16" x2="16" y2="16"/>"#,
    ),
    (
        "users",
        r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#,
    ),
    (
        "issue",
        r#"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2" fill="currentColor" stroke="none"/>"#,
    ),
    (
        "issue-closed",
        r#"<circle cx="12" cy="12" r="9"/><path d="M8.5 12.5l2.5 2.5 4.5-5"/>"#,
    ),
    (
        "rss",
        r#"<path d="M4 11a9 9 0 0 1 9 9M4 4a16 16 0 0 1 16 16"/><circle cx="5" cy="19" r="1.3" fill="currentColor" stroke="none"/>"#,
    ),
    (
        "branch",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="8" r="2.5"/><path d="M6 8.5v7M18 10.5c0 4.5-6 4.5-12 5"/>"#,
    ),
    (
        "tag",
        r#"<path d="M20.59 13.41l-7.17 7.17a2 2 0 0 1-2.83 0L2 12V2h10l8.59 8.59a2 2 0 0 1 0 2.82z"/><circle cx="7" cy="7" r="1.2" fill="currentColor" stroke="none"/>"#,
    ),
    (
        "commit",
        r#"<circle cx="12" cy="12" r="3.5"/><path d="M3 12h5.5M15.5 12H21"/>"#,
    ),
    (
        "mirror",
        r#"<path d="M4 9h16M16 5l4 4-4 4M20 15H4M8 11l-4 4 4 4"/>"#,
    ),
    (
        "radicle",
        r#"<circle cx="12" cy="4.5" r="2.5" fill="currentColor" stroke="none"/><circle cx="5" cy="18" r="2.5" fill="currentColor" stroke="none"/><circle cx="19" cy="18" r="2.5" fill="currentColor" stroke="none"/><path d="M12 6.8L5.9 16.1M12 6.8l6.1 9.3M7.5 18h9"/>"#,
    ),
    (
        "file",
        r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/>"#,
    ),
    (
        "file-diff",
        r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M9 13h6M12 10v6M9 18h6"/>"#,
    ),
    (
        "file-text",
        r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6M8 13h8M8 17h6"/>"#,
    ),
    (
        "folder-open",
        r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v1H5l-2 7z"/><path d="M5 10h16l-2 9H3z"/>"#,
    ),
    (
        "pr-merged",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5v7M8.5 7.5C11 10 13 15 15.5 17"/>"#,
    ),
    (
        "pr-closed",
        r#"<circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="18" r="2.5"/><path d="M6 8.5v7M18 15.5v-4M15.5 5.5l5 5M20.5 5.5l-5 5"/>"#,
    ),
    (
        "star-fill",
        r#"<path fill="currentColor" d="M12 2.5l2.9 5.88 6.5.94-4.7 4.58 1.11 6.47L12 17.3l-5.81 3.07 1.11-6.47-4.7-4.58 6.5-.94z"/>"#,
    ),
    (
        "eye",
        r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7z"/><circle cx="12" cy="12" r="3"/>"#,
    ),
    (
        "compare",
        r#"<path d="M7 16V4M4 7l3-3 3 3M17 8v12M14 17l3 3 3-3"/>"#,
    ),
    (
        "comment",
        r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#,
    ),
    (
        "milestone",
        r#"<path d="M12 3v3M5 6h12l2.5 3L17 12H5zM12 12v9"/>"#,
    ),
    (
        "edit",
        r#"<path d="M17 3a2.83 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5z"/>"#,
    ),
    ("webhook", r#"<path d="M13 2L4 14h7l-1 8 9-12h-7z"/>"#),
    ("upload", r#"<path d="M12 16V4M7 9l5-5 5 5M5 20h14"/>"#),
    (
        "sidebar",
        r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#,
    ),
    (
        "split",
        r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>"#,
    ),
    ("chevron-down", r#"<path d="M6 9l6 6 6-6"/>"#),
    (
        "caret-down",
        r#"<path d="M7 10l5 5 5-5z" fill="currentColor" stroke="none"/>"#,
    ),
    (
        "info",
        r#"<circle cx="12" cy="12" r="9"/><path d="M12 16v-4M12 8h.01"/>"#,
    ),
    (
        "release",
        r#"<path d="M21 8l-9-5-9 5 9 5 9-5z"/><path d="M3 8v8l9 5 9-5V8"/><path d="M12 13v8"/>"#,
    ),
    (
        "copy",
        r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#,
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

pub const BRESILLA_LOGO_SVG: &str = r#"<svg viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg"><g transform="matrix(.94035 0 0 1 2.8835 0)" fill="currentColor"><path d="m42.521 95.53v-1.0603h-1.9406v-2.2453h-1.9406v-2.1205h-3.8811v-2.2453h-1.9406v-2.1205h-1.9406v-2.2453h-1.9406v-8.7316h1.9406v2.2453h1.9406v4.3658h1.9406v2.1205h1.9406v-4.3658h-1.9406v-4.3658h-1.9406v-2.1205h-9.7028v-2.2453h-1.9406v-4.3658h-1.9406v-4.3658h-1.9406v-4.3658h-1.9406v-6.4864h-1.9406v-10.977h3.8811v-2.1205h1.9406v-2.2453h1.9406v-6.4864h1.9406v-8.7316h-1.9406v2.1205h-1.9406v6.6111h-1.9406v4.3658h-1.9406v2.1205h-1.9406v-6.4864h1.9406v-4.3658h1.9406v-4.3658h1.9406v-2.2453h1.9406v-2.1205h1.9406v-2.2453h1.9406v-2.1205h1.9406v-2.2453h3.8811v-2.1205h3.8811v-2.2453h5.8217v-2.1205h15.524v2.1205h5.8217v2.2453h3.8811v2.1205h3.8811v2.2453h1.9406v2.1205h1.9406v2.2453h1.9406v2.1205h1.9406v2.2453h1.9406v4.3658h1.9406v4.3658h1.9406v6.4864h-1.9406v-2.1205h-1.9406v-4.3658h-1.9406v-6.6111h-1.9406v-2.1205h-1.9406v8.7316h1.9406v6.4864h1.9406v2.2453h1.9406v2.1205h3.8811v10.977h-1.9406v6.4864h-1.9406v4.3658h-1.9406v4.3658h-1.9406v4.3658h-1.9406v2.2453h-9.7028v2.1205h-1.9406v4.3658h-1.9406v4.3658h1.9406v-2.1205h1.9406v-4.3658h1.9406v-2.2453h1.9406v8.7316h-1.9406v2.2453h-1.9406v2.1205h-1.9406v2.2453h-3.8811v2.1205h-1.9406v2.2453h-1.9406v2.1205h-11.643zm1.9406-8.7316v-1.0603h7.7622v2.1205h1.9406v-2.1205h-1.9406v-2.2453h-7.7622v2.2453h-1.9406v2.1205h1.9406zm1.9406-10.915v-1.1226h-1.9406v2.2453h1.9406zm5.8217 0v-1.1226h-1.9406v2.2453h1.9406zm-9.7028-6.5487v-3.3055h1.9406v4.3658h1.9406v-4.3658h-1.9406v-4.3658h-1.9406v-4.3658h-1.9406v-2.1205h-1.9406v2.1205h1.9406v4.3658h-1.9406v-2.1205h-1.9406v-2.2453h-1.9406v-2.1205h-1.9406v-2.2453h-3.8811v-2.1205h-3.8811v-2.2453h-3.8811v2.2453h-1.9406v6.4864h1.9406v4.3658h1.9406v2.2453h1.9406v2.1205h1.9406v2.2453h7.7622v2.1205h5.8217v2.2453h1.9406zm-1.9406-5.4884v-2.1829h1.9406v4.3658h-1.9406zm15.524 7.6713v-1.1226h5.8217v-2.1205h7.7622v-2.2453h1.9406v-2.1205h1.9406v-2.2453h1.9406v-4.3658h1.9406v-6.4864h-1.9406v-2.2453h-3.8811v2.2453h-3.8811v2.1205h-3.8811v2.2453h-1.9406v2.1205h-1.9406v2.2453h-1.9406v2.1205h-1.9406v-4.3658h1.9406v-2.1205h-1.9406v2.1205h-1.9406v4.3658h-1.9406v4.3658h-1.9406v4.3658h1.9406v-4.3658h1.9406v6.6111h1.9406zm-1.9406-7.6713v-2.1829h1.9406v4.3658h-1.9406zm-29.108-44.718v-1.1226h-1.9406v2.2453h1.9406zm48.514 0v-1.1226h-1.9406v2.2453h1.9406z" fill="currentColor" stroke-width=".12703"/></g></svg>"#;

const BASE_CSS: &str = include_str!("../styles/base.css");
const HEADER_CSS: &str = include_str!("../styles/header.css");
const PALETTE_CSS: &str = include_str!("../styles/palette.css");
const INFO_CSS: &str = include_str!("../styles/info.css");
const SILO_CSS: &str = include_str!("../styles/silo.css");
const BANK_CSS: &str = include_str!("../styles/bank.css");
const CAST_CSS: &str = include_str!("../styles/cast.css");
const WARP_CSS: &str = include_str!("../styles/warp.css");
const GATE_CSS: &str = include_str!("../styles/gate.css");
const VECO_CSS: &str = include_str!("../styles/veco.css");

/// Generates `:root` custom properties and exact `light-dark()` / `oklch()` surface tokens.
pub fn generate_tokens_css() -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(":root {\n");
    for (k, v) in TOKENS {
        out.push_str("  --site-");
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str(";\n");
    }
    out.push_str("}\n");
    out.push_str(
        r#":root {
  --accent: hsl(var(--site-accent-hue) var(--site-accent-saturation) var(--site-accent-lightness));
  --site-accent: var(--accent);
  --on-accent: color(from var(--accent) xyz-d65 calc(0.95047 * round(up, 0.17913 - y, 1)) round(up, 0.17913 - y, 1) calc(1.08883 * round(up, 0.17913 - y, 1)));
  --accent-hover: color-mix(in srgb, var(--accent) 88%, rgb(from var(--on-accent) calc(255 - r) calc(255 - g) calc(255 - b)));
  --accent-ink: light-dark(oklch(from var(--accent) min(l, 0.46) c h), oklch(from var(--accent) max(l, 0.79) c h));
  --bg: var(--site-light-bg);
  --fg: var(--site-light-fg);
  --mute: var(--site-light-mute);
  --tint: var(--site-light-tint);
  color-scheme: light dark;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: var(--site-dark-bg);
    --fg: var(--site-dark-fg);
    --mute: var(--site-dark-mute);
    --tint: var(--site-dark-tint);
  }
}
[data-theme="light"], [data-bs-theme="light"], .theme_light, .light {
  --bg: var(--site-light-bg);
  --fg: var(--site-light-fg);
  --mute: var(--site-light-mute);
  --tint: var(--site-light-tint);
  color-scheme: light;
}
[data-theme="dark"], [data-bs-theme="dark"], .theme_dark, .dark {
  --bg: var(--site-dark-bg);
  --fg: var(--site-dark-fg);
  --mute: var(--site-dark-mute);
  --tint: var(--site-dark-tint);
  color-scheme: dark;
}
:root, [data-theme="light"], [data-theme="dark"], [data-bs-theme="light"], [data-bs-theme="dark"], .theme_light, .theme_dark, .light, .dark {
  --page: color-mix(in srgb, var(--accent) var(--tint), var(--bg));
  --raised: color-mix(in srgb, var(--accent) var(--tint), light-dark(#fff, #161718));
  --field: color-mix(in srgb, var(--accent) var(--tint), light-dark(#fff, #191a1c));
  --menu-surface: color-mix(in srgb, var(--accent) var(--tint), light-dark(#f8f9fb, #191a1c));
  --menu-selected: color-mix(in srgb, var(--accent) 14%, var(--menu-surface));
  --popup-shadow: 0 8px 24px light-dark(rgb(20 30 40 / 16%), rgb(0 0 0 / 40%));
  --panel: color-mix(in srgb, var(--accent) calc(var(--tint) * 2), light-dark(#f1f3f5, #1b1c1e));
  --line: color-mix(in srgb, var(--accent) 25%, light-dark(#d0d7de, #3f4248));
  --line-strong: color-mix(in srgb, var(--accent) 38%, light-dark(#a6b0bd, #555a61));
  --site-header-bg: color-mix(in srgb, var(--accent) calc(var(--tint) * 2.5), light-dark(#f6f7fa, #18191b));
  --site-band-bg: color-mix(in srgb, var(--accent) calc(var(--tint) * 1.5), light-dark(#f9fafb, #1a1b1e));
  --hover: color-mix(in srgb, var(--accent) var(--site-hover-tint), transparent);
  --s1: calc(var(--site-space) * 0.5);
  --s2: var(--site-space);
  --s3: calc(var(--site-space) * 1.5);
  --s4: calc(var(--site-space) * 2);
  --s5: calc(var(--site-space) * 3);
  --s6: calc(var(--site-space) * 4);
  --s7: calc(var(--site-space) * 6);
  --s8: calc(var(--site-space) * 8);
  --ok: light-dark(#176530, #83d89a);
  --warn: light-dark(#815300, #f1c268);
  --bad: light-dark(#ac2933, #ff9298);
}
"#,
    );
    out
}

/// Generates the complete stylesheet for a specific Servworks app.
pub fn generate_css_for_app(app_id: &str) -> String {
    let mut css = generate_tokens_css();
    css.push('\n');
    css.push_str(BASE_CSS);
    css.push('\n');
    css.push_str(HEADER_CSS);
    css.push('\n');
    css.push_str(PALETTE_CSS);
    css.push('\n');
    match app_id {
        "info" => css.push_str(INFO_CSS),
        "silo" => css.push_str(SILO_CSS),
        "bank" => css.push_str(BANK_CSS),
        "cast" => css.push_str(CAST_CSS),
        "warp" => css.push_str(WARP_CSS),
        "gate" => css.push_str(GATE_CSS),
        "veco" => css.push_str(VECO_CSS),
        _ => {}
    }
    css.push_str(
        r#"
header .site-account > div { min-width: 180px; }
header .site-account > div a.item, header .site-account > div button.item { display: flex; align-items: center; gap: 8px; white-space: nowrap; }
header .site-account > div a.item svg, header .site-account > div button.item svg { width: 14px; height: 14px; flex: none; opacity: 0.8; }
header .site-account > div hr.acct-sep { border: 0; border-top: 1px solid var(--line); margin: 4px 0; }
.row { display: flex; gap: var(--s2); flex-wrap: wrap; align-items: center; }
button.fpill { font: inherit; cursor: pointer; background: var(--raised); color: var(--mute); border: 1px solid var(--line); }
button.fpill:hover { border-color: var(--line-strong); color: var(--fg); filter: none; }
button.fpill.on { border-color: var(--accent); color: var(--accent-ink); background: color-mix(in srgb, var(--accent) 12%, transparent); }
pre.logview { max-height: 560px; overflow: auto; font-size: var(--site-font-small); line-height: 1.5; background: var(--raised); color: var(--fg); border: 1px solid var(--line); }
.modal-backdrop { position: fixed; inset: 0; z-index: 9000; display: grid; place-items: center; padding: 16px; background: rgba(0, 0, 0, 0.45); }
.modal-card { width: min(560px, 100%); max-height: 85vh; overflow: auto; border: 1px solid var(--line-strong); border-radius: var(--site-radius-large); background: var(--page); padding: var(--s5); }
.langbar { display: flex; height: 8px; border-radius: 999px; overflow: hidden; gap: 2px; margin: var(--s2) 0; }
.diff-add { color: var(--ok); }
.diff-del { color: var(--bad); }
.diff-hunk { color: var(--accent-ink); }
"#,
    );
    css
}

/// Generates the shared base stylesheet (for backwards compatibility).
pub fn generate_full_css() -> String {
    generate_css_for_app("")
}
