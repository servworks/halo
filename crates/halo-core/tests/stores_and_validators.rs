//! Pure Rust unit tests for `halo-core` formatters, validators, palette, prefs, and all 7 stores.

use halo_core::{
    MockHaloApi, PaletteItem, PaletteKind, PaletteState, ThemeMode, UiPrefs,
    format::{
        bar_state, compute_language_shares, format_bytes, format_duration, format_relative_time,
        parse_quota_bytes, parse_repo_name_from_url, parse_ttl, strip_ansi, validate_bucket,
        validate_cidr_v4, validate_keep, validate_namespace_path, validate_repository,
        validate_s3_key, validate_ssh_pubkey, validate_store_path, validate_target_name,
    },
    state::{BankStore, CastStore, GateStore, InfoStore, SiloStore, VecoStore, WarpStore},
};
use halo_protocol::{
    AppKind, StatusTone,
    bank::PutPinReq,
    cast::LogStreamEvent,
    gate::{AddRedirectUrlReq, UpdatePersonReq},
    info::{DumpAction, DumpChangeRequest, StatusProblem, ViewLayout},
    silo::{CreateAccessKeyReq, CreateBucketReq, PresignReq},
    veco::{CreatePatReq, RepoTab},
    warp::WarpDevice,
};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

/// Minimal zero-dependency executor for testing `halo-core` without pulling in `tokio`.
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
        parse_repo_name_from_url("https://veco.bresilla.com/servworks/team/halo.git").as_deref(),
        Some("servworks/team/halo")
    );

    let mut langs = BTreeMap::new();
    langs.insert("Rust".to_owned(), 750);
    langs.insert("Nix".to_owned(), 250);
    let shares = compute_language_shares(&langs);
    assert_eq!(shares[0].name, "Rust");
    assert_eq!(shares[0].percent, 75.0);
    assert_eq!(shares[1].percent, 25.0);

    assert_eq!(strip_ansi("\x1b[32mok\x1b[0m build"), "ok build");
}

#[test]
fn command_palette_and_prefs_reducers_work() {
    let mut pal = PaletteState::for_app(
        AppKind::Silo,
        vec![PaletteItem {
            id: "tab:keys".into(),
            label: "Access Keys".into(),
            description: "silo section".into(),
            icon: "key".into(),
            kind: PaletteKind::Route,
            target: "tab:keys".into(),
            is_current: false,
        }],
    );
    assert!(!pal.open);
    pal.toggle();
    assert!(pal.open);
    pal.set_query("silo".into());
    assert!(pal.filtered().len() >= 2);
    pal.move_down();
    assert_eq!(pal.selected, 1);
    pal.move_up();
    assert_eq!(pal.selected, 0);
    pal.close();
    assert!(!pal.open);

    let mut prefs = UiPrefs::default();
    assert_eq!(prefs.theme, ThemeMode::System);
    prefs.theme = prefs.theme.cycle();
    assert_eq!(prefs.theme, ThemeMode::Dark);
    prefs.set_hue(400);
    assert_eq!(prefs.accent_hue, 40);
    prefs.set_zoom(200);
    assert_eq!(prefs.zoom_pct, 140);
}

#[test]
fn info_and_silo_stores_validate_and_transition() {
    let api = MockHaloApi::new(AppKind::Info);
    api.state.lock().unwrap().info.problems.push(StatusProblem {
        state: StatusTone::Fail,
        topic: "disks".into(),
        host: "nest".into(),
        text: "nest: /mnt/data is 95% full".into(),
    });
    let mut info = InfoStore::new();
    block_on(info.refresh(&api));
    assert_eq!(info.filtered_problems().len(), 1);
    info.problem_host_filter = Some("hive".into());
    assert_eq!(info.filtered_problems().len(), 0);
    info.toggle_layout();
    assert_eq!(info.layout, ViewLayout::Function);

    let bad = block_on(info.submit_dump(
        &api,
        DumpAction::Add,
        DumpChangeRequest {
            name: "BAD NAME".into(),
            ..Default::default()
        },
    ));
    assert!(bad.is_err());

    let ok = block_on(info.submit_dump(
        &api,
        DumpAction::Add,
        DumpChangeRequest {
            name: "offsite".into(),
            kind: Some("restic".into()),
            repository: Some("s3:https://silo.bresilla.com/backups".into()),
            keep: Some("14d 8w".into()),
            ..Default::default()
        },
    ));
    assert!(ok.is_ok());

    let silo_api = MockHaloApi::new(AppKind::Silo);
    let mut silo = SiloStore::default();
    block_on(silo.create_bucket(
        &silo_api,
        CreateBucketReq {
            name: "artifacts".into(),
            public_read: false,
            quota_bytes: None,
        },
    ))
    .unwrap();
    assert_eq!(silo.filtered_buckets().len(), 1);
    let created_key = block_on(silo.create_key(
        &silo_api,
        CreateAccessKeyReq {
            name: "ci".into(),
            scopes: vec!["s3:read:artifacts/*".into()],
            ttl_seconds: Some(3600),
        },
    ))
    .unwrap();
    assert_eq!(silo.visible_keys().len(), 1);
    silo_api.state.lock().unwrap().silo_keys[0].revoked = true;
    block_on(silo.load_keys(&silo_api));
    assert_eq!(silo.visible_keys().len(), 0);
    silo.show_revoked_keys = true;
    assert_eq!(silo.visible_keys().len(), 1);
    assert!(created_key.access_key_id.starts_with("SILOKEY"));

    assert!(
        block_on(silo.presign(
            &silo_api,
            PresignReq {
                bucket: "artifacts".into(),
                key: "../bad".into(),
                method: "GET".into(),
                ttl_seconds: 60,
            },
        ))
        .is_err()
    );
}

#[test]
fn bank_cast_warp_gate_and_lazy_veco_stores_work() {
    // Bank pin validation
    let bank_api = MockHaloApi::new(AppKind::Bank);
    let mut bank = BankStore::default();
    assert!(
        block_on(bank.put_pin(
            &bank_api,
            PutPinReq {
                cache: "packages".into(),
                name: "hive".into(),
                store_path: "/bad/path".into(),
            },
        ))
        .is_err()
    );
    block_on(bank.put_pin(
        &bank_api,
        PutPinReq {
            cache: "packages".into(),
            name: "hive".into(),
            store_path: "/nix/store/0123456789abcdefghijklmnopqrstuv-system".into(),
        },
    ))
    .unwrap();

    // Cast SSE log reducer strips ANSI and tracks streaming state
    let mut cast = CastStore::default();
    cast.apply_log_event(LogStreamEvent::Reset {
        offset: 0,
        truncated: false,
    });
    assert!(cast.log_streaming);
    cast.apply_log_event(LogStreamEvent::Data {
        chunk: "\x1b[32mbuilt\x1b[0m\n".into(),
    });
    cast.apply_log_event(LogStreamEvent::Done);
    assert!(!cast.log_streaming);
    assert_eq!(cast.log_buffer, "built\n");

    // Warp device filter
    let warp_api = MockHaloApi::new(AppKind::Warp);
    warp_api
        .state
        .lock()
        .unwrap()
        .warp
        .devices
        .push(WarpDevice {
            endpoint_id: "ep1".into(),
            organization_id: "org1".into(),
            name: "hive".into(),
            agent_connected: true,
            ..Default::default()
        });
    let mut warp = WarpStore::default();
    block_on(warp.refresh(&warp_api));
    warp.device_filter = "online".into();
    assert_eq!(warp.filtered_devices().len(), 1);
    warp.device_filter = "offline".into();
    assert_eq!(warp.filtered_devices().len(), 0);

    // Gate blank legal_name normalization & redirect URL validation
    let gate_api = MockHaloApi::new(AppKind::Gate);
    let mut gate = GateStore::default();
    assert_eq!(GateStore::group_category("idm_admins"), "system");
    assert_eq!(GateStore::group_category("silo_admins"), "site");
    assert_eq!(GateStore::group_category("devs"), "custom");
    block_on(gate.update_person(
        &gate_api,
        "alice".into(),
        UpdatePersonReq {
            display_name: Some("Alice".into()),
            legal_name: Some("   ".into()),
            mail: vec![],
        },
    ))
    .unwrap();
    assert!(
        block_on(gate.add_redirect_url(
            &gate_api,
            "silo".into(),
            AddRedirectUrlReq {
                url: "http://evil.example/cb".into(),
            },
        ))
        .is_err()
    );

    // Veco strictly lazy per-tab hydration (NEVER 50-call hydrateRepo) + safe default PAT scope
    let veco_api = MockHaloApi::new(AppKind::Veco);
    let mut veco = VecoStore::default();
    block_on(veco.open_repo(&veco_api, "servworks/halo".into(), RepoTab::Code));
    let calls = veco_api.state.lock().unwrap().calls.clone();
    assert_eq!(calls, vec!["veco_repo_summary", "veco_tree"]);

    let pat = block_on(veco.create_pat(
        &veco_api,
        CreatePatReq {
            name: "read-only".into(),
            scopes: vec![],
        },
    ))
    .unwrap();
    assert_eq!(pat.scopes, vec!["repo:read"]);
}
