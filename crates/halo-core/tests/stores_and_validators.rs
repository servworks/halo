//! Pure Rust unit tests for `halo-core` formatters, validators, plugin palette, prefs, and transport mock.

use halo_core::{
    DensityMode, HaloTransportExt, MockHaloTransport, PaletteItem, PaletteKind, PaletteState,
    StylePreset, ThemeMode, UiPrefs,
    format::{
        bar_state, compute_language_shares, format_bytes, format_duration, format_relative_time,
        parse_quota_bytes, parse_repo_name_from_url, parse_ttl, strip_ansi, validate_bucket,
        validate_cidr_v4, validate_keep, validate_namespace_path, validate_repository,
        validate_s3_key, validate_ssh_pubkey, validate_store_path, validate_target_name,
    },
};
use halo_protocol::{
    ExternalPluginDiscovery, PluginCommand, PluginManifest, StatusTone, is_valid_plugin_id,
    normalize_plugin_id,
};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

fn block_on<F: Future>(mut fut: F) -> F::Output {
    fn dummy_waker() -> Waker {
        fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
    }
    let waker = dummy_waker();
    let mut cx = Context::from_waker(&waker);
    let mut fut = unsafe { Pin::new_unchecked(&mut fut) };
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

#[test]
fn formatters_and_validators_enforce_all_invariants() {
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1536), "1.50 KiB");
    assert_eq!(format_duration(95), "1m 35s");
    assert_eq!(format_relative_time(Some(1000), 1120), "2 min ago");
    assert_eq!(format_relative_time(None, 1120), "never");
    assert_eq!(bar_state(0.50), (50, StatusTone::Ok));
    assert_eq!(bar_state(0.80), (80, StatusTone::Warn));
    assert_eq!(bar_state(0.95), (95, StatusTone::Fail));

    assert_eq!(parse_ttl("30m").unwrap(), 1800);
    assert_eq!(parse_ttl("7d").unwrap(), 7 * 86400);
    assert!(parse_ttl("0d").is_err());
    assert_eq!(parse_quota_bytes("10GiB").unwrap(), 10 * 1024 * 1024 * 1024);
    assert!(parse_quota_bytes("0G").is_err());

    assert!(validate_target_name("offsite-1"));
    assert!(!validate_target_name("BadName"));
    assert!(validate_keep("14d 8w 12m"));
    assert!(!validate_keep("14x"));
    assert!(validate_repository("rclone:gdrive:dump/nest"));
    assert!(validate_repository("s3:https://silo.bresilla.com/backups"));
    assert!(!validate_repository("rclone:gdrive:../escape"));

    assert!(validate_bucket("artifacts-prod"));
    assert!(!validate_bucket("bad..bucket"));
    assert!(validate_s3_key("dir/file.tar.gz"));
    assert!(!validate_s3_key("../etc/passwd"));
    assert!(!validate_s3_key("/leading"));

    assert!(validate_store_path(
        "/nix/store/0123456789abcdefghijklmnopqrstuv-halo-0.1.0"
    ));
    assert!(!validate_store_path("/etc/passwd"));
    assert!(validate_namespace_path("servworks/team/halo"));
    assert!(!validate_namespace_path("servworks/../escape"));
    assert!(validate_cidr_v4("10.42.0.0/16"));
    assert!(!validate_cidr_v4("10.42.0.0/99"));
    assert!(validate_ssh_pubkey(
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestKeyMaterial1234567890 user@host"
    ));
    assert!(!validate_ssh_pubkey("not-a-key"));

    assert_eq!(
        parse_repo_name_from_url("https://github.com/servworks/halo.git").as_deref(),
        Some("servworks/halo")
    );
    assert_eq!(strip_ansi("\x1b[32mok\x1b[0m line"), "ok line");

    let mut langs = BTreeMap::new();
    langs.insert("Rust".to_owned(), 750);
    langs.insert("Nix".to_owned(), 250);
    let shares = compute_language_shares(&langs);
    assert_eq!(shares.len(), 2);
    assert_eq!(shares[0].name, "Rust");
    assert_eq!(shares[0].percent, 75.0);

    assert_eq!(normalize_plugin_id("status"), "info");
    assert_eq!(normalize_plugin_id("mytool"), "mytool");
    assert!(is_valid_plugin_id("my-tool_1"));
    assert!(!is_valid_plugin_id("../bad"));
}

#[test]
fn palette_highlights_preserve_case_unicode_and_fuzzy_runs() {
    use halo_core::palette::match_parts;

    assert_eq!(
        match_parts("İnfo / 構築", "INFO 構", false),
        [("İnfo / ", false), ("構", true), ("築", false)]
    );
    assert_eq!(
        match_parts("İnfo", "i fo", false),
        [("İ", true), ("n", false), ("fo", true)]
    );
    assert_eq!(
        match_parts("Cast", "csT", true),
        [("C", true), ("a", false), ("st", true)]
    );
    assert_eq!(match_parts("Cast", "cst", false), [("Cast", false)]);
    assert_eq!(match_parts("Cast", "csz", true), [("Cast", false)]);
    assert_eq!(match_parts("Gate", "   ", true), [("Gate", false)]);
    assert_eq!(match_parts("veco", "vec eco", true), [("veco", true)]);
}

#[test]
fn palette_groups_mixed_entries_and_ranks_multiword_queries() {
    let mut palette = PaletteState::for_plugins("veco", &[], vec![]);
    let entry = |label: &str, kind| PaletteItem {
        id: label.into(),
        label: label.into(),
        description: "Public repository".into(),
        icon: "repo".into(),
        kind,
        target: format!("tab:{label}"),
        is_current: false,
    };
    palette.set_dynamic_items(vec![
        entry("New repository", PaletteKind::Action),
        entry("Hélène/tools/cli", PaletteKind::Entity),
        entry("History", PaletteKind::Route),
        entry("New organization", PaletteKind::Action),
        entry("Tools CLI", PaletteKind::Entity),
    ]);
    palette.open_palette();
    let mut kinds: Vec<_> = palette.filtered().iter().map(|item| item.kind).collect();
    kinds.dedup();
    assert_eq!(
        kinds,
        [
            PaletteKind::Route,
            PaletteKind::Entity,
            PaletteKind::Action,
            PaletteKind::Service
        ]
    );
    palette.set_query("tools cli".into());
    assert_eq!(palette.active_item().unwrap().label, "Tools CLI");
    palette.move_down();
    assert_eq!(palette.active_item().unwrap().label, "Hélène/tools/cli");
    palette.set_query(" cli  HÉLÈNE public ".into());
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.filtered().len(), 1);
    palette.open_services();
    palette.set_query("tools cli".into());
    assert!(palette.filtered().is_empty());
    palette.move_up();
    assert!(palette.active_item().is_none());
}

#[test]
fn command_palette_prefs_and_mock_transport_work() {
    let custom = ExternalPluginDiscovery {
        id: "mytool".into(),
        title: Some("MyTool".into()),
        description: "External binary tool".into(),
        icon: "box".into(),
        accent_hue: Some(190),
        version: "1.2.3".into(),
        admin_role: None,
        admin_only: false,
        url: None,
        health_path: Some("/readyz".into()),
        api_prefix: Some("/api/v1".into()),
        nav: vec![],
        commands: vec![PluginCommand {
            id: "mytool:sync".into(),
            label: "Sync Now".into(),
            description: "Run sync".into(),
            icon: "box".into(),
            target: "tab:sync".into(),
        }],
        actions: vec![],
    }
    .into_manifest();
    assert_eq!(custom.api_prefix, "/bff/v1/ext/mytool");
    assert_eq!(custom.admin_role, "mytool_admin");

    let extra = vec![PaletteItem {
        id: "tab:extra".into(),
        label: "Extra".into(),
        description: "Extra tab".into(),
        icon: "box".into(),
        kind: PaletteKind::Route,
        target: "tab:extra".into(),
        is_current: false,
    }];
    let mut pal = PaletteState::for_plugins(
        "mytool",
        &[
            custom,
            PluginManifest::compiled("silo", "silo", "Storage", "box"),
        ],
        extra,
    );
    pal.open_palette();
    assert!(pal.open);
    pal.set_query("sync".into());
    assert_eq!(pal.filtered().len(), 1);
    assert_eq!(pal.active_item().unwrap().id, "mytool:sync");
    pal.set_query("mytool".into());
    assert!(pal.filtered().iter().any(|i| i.is_current));
    pal.open_services();
    assert!(pal.open);
    assert!(
        pal.filtered()
            .iter()
            .all(|i| i.kind == PaletteKind::Service)
    );
    assert!(!pal.filtered().is_empty());
    pal.set_query("sync".into());
    assert!(pal.filtered().is_empty());

    let mut prefs = UiPrefs::default();
    assert_eq!(prefs.theme, ThemeMode::System);
    assert_eq!(prefs.style, StylePreset::Pixel);
    assert_eq!(prefs.density, DensityMode::Normal);
    assert_eq!(DensityMode::parse("loose"), Some(DensityMode::Loose));
    assert_eq!(DensityMode::parse("normal"), Some(DensityMode::Normal));
    assert_eq!(DensityMode::parse("dense"), Some(DensityMode::Dense));
    assert_eq!(DensityMode::parse("invalid"), None);
    assert_eq!(prefs.density.cycle(), DensityMode::Dense);
    assert_eq!(prefs.density.cycle().cycle(), DensityMode::Loose);
    assert_eq!(prefs.density.cycle().cycle().cycle(), DensityMode::Normal);
    pal.open_palette();
    pal.set_query("density".into());
    assert_eq!(pal.filtered().len(), 3);
    assert_eq!(
        StylePreset::parse("tsugimori"),
        Some(StylePreset::Tsugumori)
    );
    assert_eq!(
        StylePreset::parse("tsugumori"),
        Some(StylePreset::Tsugumori)
    );
    assert_eq!(StylePreset::parse("material"), Some(StylePreset::Material));
    for key in ["pixel", "halo", "minimal"] {
        assert_eq!(StylePreset::parse(key), Some(StylePreset::Pixel));
        let preset: StylePreset = serde_json::from_value(serde_json::json!(key)).unwrap();
        assert_eq!(preset.label(), "Pixel");
        assert_eq!(preset.as_str(), "pixel");
        assert_eq!(serde_json::to_string(&preset).unwrap(), r#""pixel""#);
    }
    prefs.style = prefs.style.cycle();
    assert_eq!(prefs.style, StylePreset::Tsugumori);
    let legacy: UiPrefs =
        serde_json::from_str(r#"{"theme":"dark","accent_hue":120,"zoom_pct":100}"#).unwrap();
    assert_eq!(legacy.style, StylePreset::Pixel);
    assert_eq!(legacy.density, DensityMode::Normal);
    prefs.theme = prefs.theme.cycle();
    assert_eq!(prefs.theme, ThemeMode::Dark);
    prefs.set_hue(400);
    assert_eq!(prefs.accent_hue, 40);
    prefs.zoom_in();
    assert_eq!(prefs.zoom_pct, 105);
    prefs.set_zoom(75);
    prefs.zoom_out();
    prefs.zoom_out();
    assert_eq!(prefs.zoom_pct, 70);
    prefs.set_zoom(195);
    prefs.zoom_in();
    prefs.zoom_in();
    assert_eq!(prefs.zoom_pct, 200);
    prefs.reset_zoom();
    assert_eq!(prefs.zoom_pct, 100);

    let mock = MockHaloTransport::new();
    mock.push_json("GET", "/bff/v1/ping", &serde_json::json!({"ok": true}));
    let out: serde_json::Value = block_on(mock.get_json("/bff/v1/ping")).unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(
        mock.recorded_calls(),
        vec![("GET".to_owned(), "/bff/v1/ping".to_owned())]
    );
}
