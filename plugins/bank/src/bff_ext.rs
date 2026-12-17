//! JSON response parsers, validators, and HTTP mapping helpers for the `bank` BFF plugin.

use crate::protocol::{
    ArtifactEntry, BankMetricsSnapshot, CacheSummary, CacheUpstreamItem, GcRunEntry, IssuedToken,
    OciAttestationItem, PathRetentionState, StorageAnalytics, StorePathDetail, StorePathItem,
};
use halo_core::format::{parse_iso_to_epoch, split_store_path};
use halo_plugin::bff::unix_now;
use std::collections::HashSet;

pub(crate) fn is_pruned_cache(name: &str) -> bool {
    matches!(name, "bresilla" | "packages")
}

pub(crate) fn extract_nix_hash(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_valid_nix_hash(trimmed) {
        return Some(trimmed.to_owned());
    }
    let (hash, _) = split_store_path(trimmed);
    if is_valid_nix_hash(&hash) {
        Some(hash)
    } else {
        None
    }
}

pub(crate) fn parse_artifact_value(cache: &str, a: &serde_json::Value) -> ArtifactEntry {
    let created_at = a
        .get("created_at")
        .or_else(|| a.get("updated_at"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    let updated_at = a
        .get("updated_at")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| created_at.clone());
    ArtifactEntry {
        cache: cache.to_owned(),
        path: a
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        kind: a
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("file")
            .to_owned(),
        size_bytes: a
            .get("size")
            .or_else(|| a.get("size_bytes"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        sha256: a
            .get("sha256")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        blake3: a
            .get("blake3")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        content_type: a
            .get("content_type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        repo: a
            .get("repo")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        git_ref: a
            .get("ref")
            .or_else(|| a.get("git_ref"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        platform: a
            .get("platform")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        metadata: a
            .get("metadata")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({})),
        signature: a
            .get("signature")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        immutable: a
            .get("immutable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        expires_at: a
            .get("expires_at")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        created_by: a
            .get("created_by")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        created_at,
        updated_at,
        url: a
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        download_count: a
            .get("download_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        yanked: a.get("yanked").and_then(|v| v.as_bool()).unwrap_or(false),
        yank_reason: a
            .get("yank_reason")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

pub(crate) fn parse_cache_summary(v: &serde_json::Value) -> CacheSummary {
    let name = v
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned();
    let retention_period = v
        .get("retention_period")
        .and_then(|x| x.as_i64())
        .map(|n| n as i32);
    let pruned = is_pruned_cache(&name) || retention_period.is_some_and(|r| r > 0);
    CacheSummary {
        name,
        public_key: v
            .get("public_key")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        is_public: v
            .get("is_public")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        path_count: v.get("object_count").and_then(|x| x.as_u64()).unwrap_or(0),
        total_size_bytes: v.get("logical_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
        pin_count: v.get("pin_count").and_then(|x| x.as_u64()).unwrap_or(0),
        unpinned_count: 0,
        newest_push: v
            .get("newest_push")
            .or_else(|| v.get("created_at"))
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        pruned,
        oci_count: v
            .get("oci_repo_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        artifact_count: v
            .get("artifact_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        release_count: 0,
        lfs_count: v.get("lfs_count").and_then(|x| x.as_u64()).unwrap_or(0),
        quota_bytes: v.get("quota_bytes").and_then(|x| x.as_u64()),
        deduplicated_bytes: v
            .get("deduplicated_bytes")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        retention_period,
        deleted_at: v
            .get("deleted_at")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

pub(crate) fn parse_object_item(cache: &str, v: &serde_json::Value) -> StorePathItem {
    let store_path = v
        .get("store_path")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned();
    let (split_hash, name) = split_store_path(&store_path);
    let hash = v
        .get("store_path_hash")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(split_hash);
    let created_at = v
        .get("created_at")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned();
    let held_by_pins: Vec<String> = v
        .get("pins")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let pinned = v
        .get("pinned")
        .and_then(|x| x.as_bool())
        .unwrap_or(!held_by_pins.is_empty());
    let cutoff = unix_now() - 86_400;
    let state = if pinned {
        PathRetentionState::Pinned
    } else if !is_pruned_cache(cache) {
        PathRetentionState::Kept
    } else if parse_iso_to_epoch(&created_at).unwrap_or(0) >= cutoff {
        PathRetentionState::New
    } else {
        PathRetentionState::Unpinned
    };
    StorePathItem {
        store_path,
        hash,
        name,
        nar_size_bytes: v.get("nar_size").and_then(|x| x.as_u64()).unwrap_or(0),
        created_at,
        state: Some(state),
        held_by_pins,
        system: v
            .get("system")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        download_count: v
            .get("download_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
    }
}

pub(crate) fn parse_object_detail(
    cache: &str,
    is_public: bool,
    v: &serde_json::Value,
) -> StorePathDetail {
    let store_path = v
        .get("store_path")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_owned();
    let (split_hash, name) = split_store_path(&store_path);
    let hash = v
        .get("store_path_hash")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(split_hash);
    let str_vec = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut referrers: Vec<String> = v
        .get("referrers")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("store_path").and_then(|s| s.as_str()))
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    referrers.sort();

    StorePathDetail {
        cache: cache.to_owned(),
        store_path,
        hash,
        name,
        nar_hash: v
            .get("nar_hash")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        system: v
            .get("system")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        deriver: v
            .get("deriver")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        sigs: str_vec("sigs"),
        ca: v
            .get("ca")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        created_by: v
            .get("created_by")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        created_at: v
            .get("created_at")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        last_accessed_at: v
            .get("last_accessed_at")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        nar_size: v.get("nar_size").and_then(|x| x.as_u64()).unwrap_or(0),
        compressed_size: v.get("file_size").and_then(|x| x.as_u64()).unwrap_or(0),
        compression: v
            .get("compression")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        num_chunks: v.get("chunk_count").and_then(|x| x.as_u64()).unwrap_or(0),
        references: str_vec("references"),
        referrers,
        held_by_pins: str_vec("pins"),
        raw_narinfo: None,
        is_public,
        closure_count: v.get("closure_count").and_then(|x| x.as_u64()).unwrap_or(0),
        closure_size_bytes: v
            .get("closure_size_bytes")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        chunk_sharing_count: v
            .get("chunk_sharing_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        download_count: v
            .get("download_count")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
    }
}

pub(crate) fn parse_token_item(
    t: &serde_json::Value,
    parse_label: fn(&str) -> (String, String, String, String),
    derive_val: fn(&str, Option<&str>) -> String,
) -> IssuedToken {
    let raw_name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let created_at = t
        .get("created_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    let expires_at = t
        .get("expires_at")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let (lbl_cache, lbl_access, lbl_val, lbl_by) = parse_label(raw_name);

    let (cache, access) = if let Some(perms) = t.get("permissions").filter(|v| v.is_object()) {
        let is_admin = perms
            .get("admin")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let caches_obj = perms.get("caches").and_then(|v| v.as_object());
        let scope = caches_obj
            .and_then(|m| {
                let keys: Vec<&str> = m.keys().map(String::as_str).collect();
                match keys.as_slice() {
                    [] => None,
                    [single] => Some((*single).to_owned()),
                    many => Some(many.join(", ")),
                }
            })
            .unwrap_or_else(|| {
                if is_admin {
                    "*".to_owned()
                } else {
                    lbl_cache.clone()
                }
            });
        let access_str = if is_admin {
            "admin".to_owned()
        } else if let Some(m) = caches_obj {
            let any_del = m
                .values()
                .any(|p| p.get("delete").and_then(|b| b.as_bool()).unwrap_or(false));
            let any_write = m
                .values()
                .any(|p| p.get("write").and_then(|b| b.as_bool()).unwrap_or(false));
            if any_del {
                "pull, push, delete".to_owned()
            } else if any_write {
                "pull and push".to_owned()
            } else {
                "pull".to_owned()
            }
        } else {
            lbl_access.clone()
        };
        (scope, access_str)
    } else {
        (lbl_cache, lbl_access)
    };

    let created_by = t
        .get("created_by")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(lbl_by);
    let validity = if !lbl_val.is_empty() {
        lbl_val
    } else {
        derive_val(&created_at, expires_at.as_deref())
    };
    IssuedToken {
        id: t
            .get("jti")
            .or_else(|| t.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        cache,
        sub: t
            .get("subject")
            .or_else(|| t.get("sub"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned(),
        access,
        validity,
        created_at,
        created_by,
        expires_at,
        revoked: t.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false),
        alg: t
            .get("alg")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        last_used_at: t
            .get("last_used_at")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

pub(crate) fn parse_gc_run(v: &serde_json::Value) -> GcRunEntry {
    GcRunEntry {
        id: v.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
        started_at: v
            .get("started_at")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        finished_at: v
            .get("finished_at")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        dry_run: v.get("dry_run").and_then(|x| x.as_bool()).unwrap_or(false),
        cache_name: v
            .get("cache_name")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        objects_deleted: v
            .get("objects_deleted")
            .and_then(|x| x.as_i64())
            .unwrap_or(0),
        blobs_deleted: v.get("blobs_deleted").and_then(|x| x.as_i64()).unwrap_or(0),
        chunks_deleted: v
            .get("chunks_deleted")
            .and_then(|x| x.as_i64())
            .unwrap_or(0),
        bytes_reclaimed: v
            .get("bytes_reclaimed")
            .and_then(|x| x.as_i64())
            .unwrap_or(0),
        status: v
            .get("status")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        error: v
            .get("error")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
    }
}

pub(crate) fn parse_upstream_item(v: &serde_json::Value) -> CacheUpstreamItem {
    CacheUpstreamItem {
        id: v.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
        url: v
            .get("url")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        public_keys: v
            .get("public_keys")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        priority: v.get("priority").and_then(|x| x.as_i64()).unwrap_or(40) as i32,
        enabled: v.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true),
        pull_through: v
            .get("pull_through")
            .and_then(|x| x.as_bool())
            .unwrap_or(true),
        mirror_mode: v
            .get("mirror_mode")
            .and_then(|x| x.as_str())
            .unwrap_or("pull_through")
            .to_owned(),
        hits: v.get("hits").and_then(|x| x.as_i64()).unwrap_or(0),
        misses: v.get("misses").and_then(|x| x.as_i64()).unwrap_or(0),
        errors: v.get("errors").and_then(|x| x.as_i64()).unwrap_or(0),
        last_sync_at: v
            .get("last_sync_at")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        last_error: v
            .get("last_error")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        created_at: v
            .get("created_at")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
    }
}

pub(crate) fn parse_oci_attestations(v: &serde_json::Value) -> Vec<OciAttestationItem> {
    v.get("attestations")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .map(|a| OciAttestationItem {
                    referrer_digest: a
                        .get("referrer_digest")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    artifact_type: a
                        .get("artifact_type")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    payload_type: a
                        .get("payload_type")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    statement: a
                        .get("statement")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                    verified: a.get("verified").and_then(|x| x.as_bool()).unwrap_or(false),
                    verification_status: a
                        .get("verification_status")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned(),
                    verification_detail: a
                        .get("verification_detail")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_owned(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_prometheus_metrics(text: &str) -> BankMetricsSnapshot {
    let mut snap = BankMetricsSnapshot::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(metric) = parts.next() else {
            continue;
        };
        let Some(val_str) = parts.next() else {
            continue;
        };
        if metric == "bank_uptime_seconds" {
            if let Ok(v) = val_str.parse::<f64>() {
                snap.uptime_secs = v.max(0.0).round() as u64;
            }
            continue;
        }
        let val = val_str
            .parse::<u64>()
            .or_else(|_| val_str.parse::<f64>().map(|f| f.max(0.0).round() as u64))
            .unwrap_or(0);
        match metric {
            "bank_caches_total" => snap.caches_total = val,
            "bank_blobs_total" => snap.blobs_total = val,
            "bank_artifacts_total" => snap.artifacts_total = val,
            "bank_revoked_tokens_total" => snap.revoked_tokens_total = val,
            m if m.starts_with("bank_http_requests_total{") => {
                if m.contains("status_class=\"2xx\"") {
                    snap.http_2xx = val;
                } else if m.contains("status_class=\"3xx\"") {
                    snap.http_3xx = val;
                } else if m.contains("status_class=\"4xx\"") {
                    snap.http_4xx = val;
                } else if m.contains("status_class=\"5xx\"") {
                    snap.http_5xx = val;
                }
            }
            _ => {}
        }
    }
    snap
}

pub(crate) fn is_valid_nix_hash(raw: &str) -> bool {
    raw.len() == 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(crate) fn is_valid_hex64(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn validate_rel_path(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.len() > 512 || trimmed.starts_with('/') {
        return false;
    }
    if trimmed.chars().any(char::is_control) {
        return false;
    }
    !trimmed
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

pub(crate) fn encode_path_segments(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(halo_protocol::routes::encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn validate_oci_repo_slug(repo: &str) -> bool {
    let trimmed = repo.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return false;
    }
    trimmed.split('/').all(|seg| {
        !seg.is_empty()
            && seg.len() <= 128
            && seg != "."
            && seg != ".."
            && seg.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
            })
    })
}

pub(crate) fn validate_oci_ref(reference: &str) -> bool {
    let trimmed = reference.trim();
    if let Some(hex) = trimmed.strip_prefix("sha256:") {
        return is_valid_hex64(hex);
    }
    !trimmed.is_empty()
        && trimmed.len() <= 128
        && trimmed != "."
        && trimmed != ".."
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn filter_public_caches_in_analytics(
    analytics: &mut StorageAnalytics,
    public_names: &HashSet<String>,
) {
    analytics
        .top_paths
        .retain(|tp| public_names.contains(tp.cache.as_str()));
}

/// Legacy SQLite helpers retained strictly for external integration tests; unused by `BankBackend`.
#[doc(hidden)]
pub mod legacy_sqlite {
    use super::is_pruned_cache;
    use crate::protocol::{
        CacheStorageOverview, CacheSummary, IssuedToken, LfsOverview, PathRetentionState,
        StorePathItem,
    };
    use halo_core::format::{parse_iso_to_epoch, split_store_path};
    use halo_plugin::bff::unix_now;
    use rusqlite::{Connection, OpenFlags, params};
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::Duration;

    fn open_ro(db_path: &Path) -> rusqlite::Result<Connection> {
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let _ = conn.busy_timeout(Duration::from_secs(15));
        Ok(conn)
    }

    pub fn init_pins_db(db_path: &Path, legacy_json: Option<&Path>) -> anyhow::Result<Connection> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS pins (
                cache TEXT NOT NULL,
                name TEXT NOT NULL,
                store_path TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'api',
                updated_at TEXT NOT NULL,
                updated_by TEXT,
                PRIMARY KEY (cache, name)
            );
            CREATE TABLE IF NOT EXISTS migrations (
                name TEXT PRIMARY KEY,
                applied_at TEXT NOT NULL
            );",
        )?;
        if let Some(legacy_path) = legacy_json
            && legacy_path.is_file()
        {
            let already: i64 = conn.query_row(
                "SELECT COUNT(*) FROM migrations WHERE name = 'import_pins_json'",
                [],
                |r| r.get(0),
            )?;
            if already == 0
                && let Ok(text) = std::fs::read_to_string(legacy_path)
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, serde_json::Value>>(&text)
            {
                for (name, rec) in map {
                    let sp = rec
                        .get("storePath")
                        .or_else(|| rec.get("store_path"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if sp.is_empty() {
                        continue;
                    }
                    let src = rec.get("source").and_then(|v| v.as_str()).unwrap_or("api");
                    let updated = rec.get("updated").and_then(|v| v.as_str()).unwrap_or("");
                    let _ = conn.execute(
                        "INSERT OR IGNORE INTO pins(cache, name, store_path, source, updated_at)
                         VALUES ('packages', ?1, ?2, ?3, ?4)",
                        params![name, sp, src, updated],
                    );
                }
                let _ = conn.execute(
                    "INSERT INTO migrations(name, applied_at) VALUES ('import_pins_json', datetime('now'))",
                    [],
                );
            }
        }
        Ok(conn)
    }

    pub fn read_bank_caches_and_storage(
        db_path: &Path,
    ) -> anyhow::Result<(Vec<CacheSummary>, CacheStorageOverview, LfsOverview)> {
        let conn = open_ro(db_path)?;
        let mut caches = Vec::new();
        let sql = "SELECT c.name, c.is_public, COUNT(o.id), COALESCE(SUM(n.nar_size), 0), MAX(o.created_at)
             FROM cache c
             LEFT JOIN object o ON o.cache_id = c.id
             LEFT JOIN nar n ON n.id = o.nar_id
             WHERE c.deleted_at IS NULL
             GROUP BY c.id
             ORDER BY c.name";
        if let Ok(mut stmt) = conn.prepare(sql)
            && let Ok(rows) = stmt.query_map([], |row| {
                let name: String = row.get(0)?;
                Ok(CacheSummary {
                    pruned: is_pruned_cache(&name),
                    name,
                    is_public: row.get::<_, i64>(1).unwrap_or(0) != 0,
                    path_count: row.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
                    total_size_bytes: row.get::<_, i64>(3).unwrap_or(0).max(0) as u64,
                    newest_push: row.get::<_, Option<String>>(4).ok().flatten(),
                    ..CacheSummary::default()
                })
            })
        {
            caches.extend(rows.flatten());
        }
        let mut storage = CacheStorageOverview::default();
        if let Ok((valid, deleted, bytes)) = conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN state = 'V' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN state = 'D' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN state = 'V' THEN COALESCE(file_size, chunk_size) ELSE 0 END), 0)
             FROM chunk",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0).unwrap_or(0),
                    r.get::<_, i64>(1).unwrap_or(0),
                    r.get::<_, i64>(2).unwrap_or(0),
                ))
            },
        ) {
            storage.valid_chunks = valid.max(0) as u64;
            storage.deleted_chunks = deleted.max(0) as u64;
            storage.stored_bytes = bytes.max(0) as u64;
        }
        Ok((
            caches,
            storage,
            LfsOverview {
                enabled: true,
                ..LfsOverview::default()
            },
        ))
    }

    pub fn read_bank_paths(db_path: &Path, cache: &str) -> anyhow::Result<Vec<StorePathItem>> {
        let conn = open_ro(db_path)?;
        let mut stmt = conn.prepare(
            "SELECT o.store_path, COALESCE(o.system, ''), COALESCE(n.nar_size, 0), COALESCE(o.created_at, '')
             FROM object o
             JOIN cache c ON c.id = o.cache_id
             LEFT JOIN nar n ON n.id = o.nar_id
             WHERE c.name = ?1 AND c.deleted_at IS NULL
             ORDER BY o.created_at DESC",
        )?;
        let cutoff = unix_now() - 86_400;
        let pruned = is_pruned_cache(cache);
        let rows = stmt.query_map(params![cache], |r| {
            let store_path: String = r.get(0)?;
            let system: String = r.get(1).unwrap_or_default();
            let nar_size_bytes = r.get::<_, i64>(2).unwrap_or(0).max(0) as u64;
            let created_at: String = r.get(3).unwrap_or_default();
            let (hash, name) = split_store_path(&store_path);
            let state = if !pruned {
                PathRetentionState::Kept
            } else if parse_iso_to_epoch(&created_at).unwrap_or(0) >= cutoff {
                PathRetentionState::New
            } else {
                PathRetentionState::Unpinned
            };
            Ok(StorePathItem {
                store_path,
                hash,
                name,
                nar_size_bytes,
                created_at,
                state: Some(state),
                held_by_pins: Vec::new(),
                system,
                download_count: 0,
            })
        })?;
        Ok(rows.flatten().collect())
    }

    pub fn read_bank_tokens(db_path: &Path) -> anyhow::Result<Vec<IssuedToken>> {
        let conn = open_ro(db_path)?;
        let mut stmt = conn.prepare(
            "SELECT jti, name, subject, expires_at, revoked, created_at FROM token ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let raw_name: String = row.get(1).unwrap_or_default();
            let (cache, access, validity, created_by) = crate::bff::parse_token_label(&raw_name);
            Ok(IssuedToken {
                id: row.get(0)?,
                cache,
                sub: row.get(2).unwrap_or_default(),
                access,
                validity,
                created_at: row.get::<_, String>(5).unwrap_or_default(),
                created_by,
                expires_at: row.get::<_, Option<String>>(3).ok().flatten(),
                revoked: row.get::<_, i64>(4).unwrap_or(0) != 0,
                alg: None,
                last_used_at: None,
            })
        })?;
        Ok(rows.flatten().collect())
    }
}
