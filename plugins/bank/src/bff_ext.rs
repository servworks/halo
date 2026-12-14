//! Extended SQLite readers, artifact/metrics parsers, and closure helpers for the `bank` BFF plugin.

use crate::protocol::{
    ArtifactEntry, BankMetricsSnapshot, CacheConfigInfo, CacheRetentionConfig, CacheSummary,
    GlobalPathHit, LfsCacheListing, LfsObjectEntry, OciCacheListing, OciManifestEntry,
    OciRepoDetail, OciRepoSummary, ReleaseAsset, ReleaseChannelRef, ReleaseRepoView,
    StorageAnalytics, StorePathDetail, TopPathEntry,
};
use halo_core::format::split_store_path;
use rusqlite::{Connection, OpenFlags, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

pub(crate) fn open_readonly(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_secs(15));
    Ok(conn)
}

fn store_path_base(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

fn parse_str_vec_json(raw: &str) -> Vec<String> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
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
    }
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

/// Populates per-cache OCI, artifact, release, and LFS counts directly from SQLite.
pub(crate) fn populate_cache_asset_counts(db_path: &Path, caches: &mut [CacheSummary]) {
    let Ok(conn) = open_readonly(db_path) else {
        return;
    };
    let mut oci_map: HashMap<String, u64> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, COUNT(m.id)
         FROM oci_manifest m
         JOIN cache c ON c.id = m.cache_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.name",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1).unwrap_or(0).max(0) as u64,
        ))
    }) {
        for (name, cnt) in rows.flatten() {
            oci_map.insert(name, cnt);
        }
    }

    let mut art_map: HashMap<String, u64> = HashMap::new();
    let mut rel_map: HashMap<String, u64> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name,
                COUNT(a.id),
                COUNT(DISTINCT CASE WHEN a.kind = 'release' AND a.repo IS NOT NULL THEN a.repo END)
         FROM artifact a
         JOIN cache c ON c.id = a.cache_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.name",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1).unwrap_or(0).max(0) as u64,
            r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
        ))
    }) {
        for (name, acnt, rcnt) in rows.flatten() {
            art_map.insert(name.clone(), acnt);
            rel_map.insert(name, rcnt);
        }
    }

    let mut lfs_map: HashMap<String, u64> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, COUNT(l.id)
         FROM lfs_object l
         JOIN cache c ON c.id = l.cache_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.name",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1).unwrap_or(0).max(0) as u64,
        ))
    }) {
        for (name, cnt) in rows.flatten() {
            lfs_map.insert(name, cnt);
        }
    }

    for c in caches.iter_mut() {
        c.oci_count = oci_map.get(&c.name).copied().unwrap_or(0);
        c.artifact_count = art_map.get(&c.name).copied().unwrap_or(0);
        c.release_count = rel_map.get(&c.name).copied().unwrap_or(0);
        c.lfs_count = lfs_map.get(&c.name).copied().unwrap_or(0);
    }
}

/// Discovers OCI repositories across all non-deleted caches directly from SQLite.
pub(crate) fn read_oci_repos_overview(db_path: &Path) -> Vec<OciRepoSummary> {
    let Ok(conn) = open_readonly(db_path) else {
        return Vec::new();
    };
    let mut tags_by_repo: HashMap<(String, String), BTreeSet<String>> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, t.repository, t.tag
         FROM oci_tag t
         JOIN cache c ON c.id = t.cache_id
         WHERE c.deleted_at IS NULL
         ORDER BY t.tag",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) {
        for (cache, repo, tag) in rows.flatten() {
            tags_by_repo.entry((cache, repo)).or_default().insert(tag);
        }
    }

    let mut layer_sizes: HashMap<(String, String), u64> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, d.repository, COALESCE(SUM(b.size), 0)
         FROM (
             SELECT DISTINCT m.cache_id, m.repository, mb.blob_id
             FROM oci_manifest m
             JOIN oci_manifest_blob mb ON mb.manifest_id = m.id
         ) d
         JOIN cache c ON c.id = d.cache_id
         JOIN blob b ON b.id = d.blob_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.name, d.repository",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
        ))
    }) {
        for (cache, repo, sz) in rows.flatten() {
            layer_sizes.insert((cache, repo), sz);
        }
    }

    let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, m.repository, COUNT(m.id), COALESCE(SUM(b.size), 0), MAX(m.created_at)
         FROM oci_manifest m
         JOIN cache c ON c.id = m.cache_id
         LEFT JOIN blob b ON b.id = m.blob_id
         WHERE c.deleted_at IS NULL
         GROUP BY c.name, m.repository
         ORDER BY c.name, m.repository",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
            r.get::<_, i64>(3).unwrap_or(0).max(0) as u64,
            r.get::<_, Option<String>>(4).ok().flatten(),
        ))
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (cache, repo, manifest_count, manifest_bytes, latest) in rows.flatten() {
        let key = (cache.clone(), repo.clone());
        let extra_bytes = layer_sizes.get(&key).copied().unwrap_or(0);
        let tags = tags_by_repo
            .remove(&key)
            .map(|s| s.into_iter().collect())
            .unwrap_or_default();
        out.push(OciRepoSummary {
            cache,
            name: repo,
            tags,
            manifest_count,
            total_bytes: manifest_bytes.saturating_add(extra_bytes),
            latest_created_at: latest,
        });
    }
    out
}

/// Reads detailed OCI repos, tags, manifests, layer counts, and sizes for a single cache.
pub(crate) fn read_oci_cache_listing(db_path: &Path, cache: &str) -> OciCacheListing {
    let Ok(conn) = open_readonly(db_path) else {
        return OciCacheListing::default();
    };
    let mut tags_by_manifest: HashMap<i64, Vec<String>> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT t.manifest_id, t.tag
         FROM oci_tag t
         JOIN cache c ON c.id = t.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
         ORDER BY t.tag",
    ) && let Ok(rows) = stmt.query_map(params![cache], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    }) {
        for (mid, tag) in rows.flatten() {
            tags_by_manifest.entry(mid).or_default().push(tag);
        }
    }

    let mut layers_by_manifest: HashMap<i64, (u64, u64)> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT mb.manifest_id, COUNT(mb.blob_id), COALESCE(SUM(b.size), 0)
         FROM oci_manifest_blob mb
         JOIN oci_manifest m ON m.id = mb.manifest_id
         JOIN cache c ON c.id = m.cache_id
         LEFT JOIN blob b ON b.id = mb.blob_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
         GROUP BY mb.manifest_id",
    ) && let Ok(rows) = stmt.query_map(params![cache], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1).unwrap_or(0).max(0) as u64,
            r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
        ))
    }) {
        for (mid, cnt, sz) in rows.flatten() {
            layers_by_manifest.insert(mid, (cnt, sz));
        }
    }

    let Ok(mut stmt) = conn.prepare(
        "SELECT m.id, m.repository, m.digest, m.media_type, COALESCE(b.size, 0),
                COALESCE(m.referenced_blob_ids_json, '[]'), m.subject_digest, m.created_by, COALESCE(m.created_at, '')
         FROM oci_manifest m
         JOIN cache c ON c.id = m.cache_id
         LEFT JOIN blob b ON b.id = m.blob_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
         ORDER BY m.repository ASC, m.created_at DESC",
    ) else {
        return OciCacheListing::default();
    };
    let Ok(rows) = stmt.query_map(params![cache], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3).unwrap_or_default(),
            r.get::<_, i64>(4).unwrap_or(0).max(0) as u64,
            r.get::<_, String>(5).unwrap_or_default(),
            r.get::<_, Option<String>>(6).ok().flatten(),
            r.get::<_, Option<String>>(7).ok().flatten(),
            r.get::<_, String>(8).unwrap_or_default(),
        ))
    }) else {
        return OciCacheListing::default();
    };

    let mut repos_map: BTreeMap<String, OciRepoDetail> = BTreeMap::new();
    for (
        mid,
        repo,
        digest,
        media_type,
        manifest_sz,
        ref_json,
        subject_digest,
        created_by,
        created_at,
    ) in rows.flatten()
    {
        let (layer_count, layer_bytes) =
            layers_by_manifest.get(&mid).copied().unwrap_or_else(|| {
                let ids = serde_json::from_str::<Vec<i64>>(&ref_json).unwrap_or_default();
                (ids.len() as u64, 0)
            });
        let total_sz = manifest_sz.saturating_add(layer_bytes);
        let mtags = tags_by_manifest.remove(&mid).unwrap_or_default();
        let entry = repos_map
            .entry(repo.clone())
            .or_insert_with(|| OciRepoDetail {
                name: repo,
                tags: Vec::new(),
                manifests: Vec::new(),
                total_bytes: 0,
            });
        for t in &mtags {
            if !entry.tags.contains(t) {
                entry.tags.push(t.clone());
            }
        }
        entry.total_bytes = entry.total_bytes.saturating_add(total_sz);
        entry.manifests.push(OciManifestEntry {
            digest,
            media_type,
            size_bytes: total_sz,
            layer_count,
            tags: mtags,
            subject_digest,
            created_by,
            created_at,
        });
    }
    OciCacheListing {
        repos: repos_map.into_values().collect(),
    }
}

/// Resolves an OCI tag or digest to a `sha256:...` digest from SQLite when needed.
pub(crate) fn resolve_oci_digest_sqlite(
    db_path: &Path,
    cache: &str,
    repo: &str,
    reference: &str,
) -> Option<String> {
    if reference.starts_with("sha256:") {
        return Some(reference.to_owned());
    }
    let conn = open_readonly(db_path).ok()?;
    conn.query_row(
        "SELECT m.digest
         FROM oci_tag t
         JOIN oci_manifest m ON m.id = t.manifest_id
         JOIN cache c ON c.id = t.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1 AND t.repository = ?2 AND t.tag = ?3
         LIMIT 1",
        params![cache, repo, reference],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

/// Reads a single store path's full metadata, chunk compression stats, references, and reverse referrers.
pub(crate) fn read_store_path_detail(
    db_path: &Path,
    cache: &str,
    store_path: &str,
    held_by_pins: Vec<String>,
) -> anyhow::Result<Option<StorePathDetail>> {
    let conn = open_readonly(db_path)?;
    let full_sql = "SELECT o.id, o.nar_id, o.store_path,
                COALESCE(o.\"references\", '[]'),
                COALESCE(o.system, ''),
                o.deriver,
                COALESCE(o.sigs, '[]'),
                o.ca,
                o.created_by,
                COALESCE(o.created_at, ''),
                o.last_accessed_at,
                COALESCE(n.nar_hash, ''),
                COALESCE(n.nar_size, 0),
                COALESCE(n.compression, ''),
                COALESCE(n.num_chunks, 0),
                c.is_public
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL AND c.name = ?1 AND o.store_path = ?2
         LIMIT 1";
    let fallback_sql = "SELECT o.id, o.nar_id, o.store_path,
                COALESCE(o.\"references\", '[]'),
                COALESCE(o.system, ''),
                NULL,
                '[]',
                NULL,
                NULL,
                COALESCE(o.created_at, ''),
                NULL,
                '',
                COALESCE(n.nar_size, 0),
                '',
                0,
                c.is_public
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL AND c.name = ?1 AND o.store_path = ?2
         LIMIT 1";

    let mut stmt = conn
        .prepare(full_sql)
        .or_else(|_| conn.prepare(fallback_sql))?;
    let mut rows = stmt.query(params![cache, store_path])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };

    let nar_id: Option<i64> = row.get(1).ok();
    let sp: String = row.get(2)?;
    let refs_raw: String = row.get(3).unwrap_or_default();
    let system: String = row.get(4).unwrap_or_default();
    let deriver: Option<String> = row.get(5).ok().flatten();
    let sigs_raw: String = row.get(6).unwrap_or_default();
    let ca: Option<String> = row.get(7).ok().flatten();
    let created_by: Option<String> = row.get(8).ok().flatten();
    let created_at: String = row.get(9).unwrap_or_default();
    let last_accessed_at: Option<String> = row.get(10).ok().flatten();
    let nar_hash: String = row.get(11).unwrap_or_default();
    let nar_size = row.get::<_, i64>(12).unwrap_or(0).max(0) as u64;
    let compression: String = row.get(13).unwrap_or_default();
    let mut num_chunks = row.get::<_, i64>(14).unwrap_or(0).max(0) as u64;
    let is_public = row.get::<_, i64>(15).unwrap_or(0) != 0;

    let mut compressed_size = 0u64;
    if let Some(nid) = nar_id
        && let Ok((cnt, sz)) = conn.query_row(
            "SELECT COUNT(cr.id), COALESCE(SUM(COALESCE(ch.file_size, ch.chunk_size, 0)), 0)
             FROM chunkref cr
             LEFT JOIN chunk ch ON ch.id = cr.chunk_id
             WHERE cr.nar_id = ?1",
            params![nid],
            |r| {
                Ok((
                    r.get::<_, i64>(0).unwrap_or(0).max(0) as u64,
                    r.get::<_, i64>(1).unwrap_or(0).max(0) as u64,
                ))
            },
        )
    {
        if num_chunks == 0 {
            num_chunks = cnt;
        }
        compressed_size = sz;
    }

    let target_base = store_path_base(&sp);
    let mut referrers = Vec::new();
    if let Ok(mut rstmt) = conn.prepare(
        "SELECT o.store_path, COALESCE(o.\"references\", '[]')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1",
    ) && let Ok(rrows) = rstmt.query_map(params![cache], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1).unwrap_or_default(),
        ))
    }) {
        for (other_sp, other_refs_raw) in rrows.flatten() {
            if other_sp == sp {
                continue;
            }
            if parse_str_vec_json(&other_refs_raw)
                .iter()
                .any(|r| store_path_base(r) == target_base)
            {
                referrers.push(other_sp);
            }
        }
    }
    referrers.sort();

    let (hash, name) = split_store_path(&sp);
    Ok(Some(StorePathDetail {
        cache: cache.to_owned(),
        store_path: sp,
        hash,
        name,
        nar_hash,
        system,
        deriver,
        sigs: parse_str_vec_json(&sigs_raw),
        ca,
        created_by,
        created_at,
        last_accessed_at,
        nar_size,
        compressed_size,
        compression,
        num_chunks,
        references: parse_str_vec_json(&refs_raw),
        referrers,
        held_by_pins,
        raw_narinfo: None,
        is_public,
    }))
}

/// Reads fallback cache configuration directly from SQLite `cache` table.
pub(crate) fn read_cache_config_sqlite(db_path: &Path, cache: &str) -> Option<CacheConfigInfo> {
    let conn = open_readonly(db_path).ok()?;
    let row = conn
        .query_row(
            "SELECT is_public, COALESCE(store_dir, '/nix/store'), COALESCE(priority, 41),
                    COALESCE(upstream_cache_key_names, '[]'), retention_period
             FROM cache
             WHERE deleted_at IS NULL AND name = ?1
             LIMIT 1",
            params![cache],
            |r| {
                Ok((
                    r.get::<_, i64>(0).unwrap_or(0) != 0,
                    r.get::<_, String>(1)
                        .unwrap_or_else(|_| "/nix/store".to_owned()),
                    r.get::<_, i32>(2).unwrap_or(41),
                    r.get::<_, String>(3).unwrap_or_default(),
                    r.get::<_, Option<i64>>(4).ok().flatten(),
                ))
            },
        )
        .ok()?;
    let retention_period = Some(match row.4 {
        Some(secs) => CacheRetentionConfig::Period(secs.max(0) as u32),
        None => CacheRetentionConfig::Global,
    });
    Some(CacheConfigInfo {
        substituter_endpoint: None,
        api_endpoint: None,
        public_key: String::new(),
        is_public: row.0,
        store_dir: row.1,
        priority: row.2,
        upstream_cache_key_names: parse_str_vec_json(&row.3),
        retention_period,
    })
}

/// Searches store paths across all permitted caches directly from SQLite.
pub(crate) fn search_paths_across_caches(
    db_path: &Path,
    query: &str,
    include_private: bool,
    limit: usize,
) -> Vec<GlobalPathHit> {
    let Ok(conn) = open_readonly(db_path) else {
        return Vec::new();
    };
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let pattern = format!("%{q}%");
    let sql = if include_private {
        "SELECT c.name, c.is_public, o.store_path, COALESCE(n.nar_size, 0), COALESCE(o.system, ''), COALESCE(o.created_at, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL AND LOWER(o.store_path) LIKE ?1
         ORDER BY o.created_at DESC
         LIMIT ?2"
    } else {
        "SELECT c.name, c.is_public, o.store_path, COALESCE(n.nar_size, 0), COALESCE(o.system, ''), COALESCE(o.created_at, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL AND c.is_public = 1 AND LOWER(o.store_path) LIKE ?1
         ORDER BY o.created_at DESC
         LIMIT ?2"
    };
    let Ok(mut stmt) = conn.prepare(sql) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![pattern, limit as i64], |r| {
        let store_path: String = r.get(2)?;
        let (hash, name) = split_store_path(&store_path);
        Ok(GlobalPathHit {
            cache: r.get(0)?,
            is_public: r.get::<_, i64>(1).unwrap_or(0) != 0,
            store_path,
            hash,
            name,
            nar_size_bytes: r.get::<_, i64>(3).unwrap_or(0).max(0) as u64,
            system: r.get(4).unwrap_or_default(),
            created_at: r.get(5).unwrap_or_default(),
        })
    }) else {
        return Vec::new();
    };
    rows.flatten().collect()
}

/// Reads storage analytics: uncompressed NAR bytes, compressed chunk bytes, blob/artifact/OCI/LFS totals, and Top 15 largest paths.
pub(crate) fn read_storage_analytics(db_path: &Path) -> StorageAnalytics {
    let Ok(conn) = open_readonly(db_path) else {
        return StorageAnalytics::default();
    };
    let mut analytics = StorageAnalytics::default();

    if let Ok(uncompressed) = conn.query_row(
        "SELECT COALESCE(SUM(n.nar_size), 0)
         FROM nar n
         WHERE n.id IN (
             SELECT DISTINCT o.nar_id
             FROM object o
             JOIN cache c ON c.id = o.cache_id
             WHERE c.deleted_at IS NULL AND o.nar_id IS NOT NULL
         )",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        analytics.uncompressed_nar_bytes = uncompressed.max(0) as u64;
    }

    if let Ok(compressed) = conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN state = 'V' THEN COALESCE(file_size, chunk_size) ELSE 0 END), 0)
         FROM chunk",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        analytics.compressed_chunk_bytes = compressed.max(0) as u64;
    }

    if let Ok(blob_bytes) = conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN state = 'V' THEN size ELSE 0 END), 0) FROM blob",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        analytics.blob_bytes = blob_bytes.max(0) as u64;
    }

    if let Ok(art_bytes) = conn.query_row(
        "SELECT COALESCE(SUM(b.size), 0)
         FROM artifact a
         JOIN cache c ON c.id = a.cache_id
         JOIN blob b ON b.id = a.blob_id
         WHERE c.deleted_at IS NULL",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        analytics.artifact_bytes = art_bytes.max(0) as u64;
    }

    if let Ok(lfs_bytes) = conn.query_row(
        "SELECT COALESCE(SUM(l.size), 0)
         FROM lfs_object l
         JOIN cache c ON c.id = l.cache_id
         WHERE c.deleted_at IS NULL",
        [],
        |r| r.get::<_, i64>(0),
    ) {
        analytics.lfs_bytes = lfs_bytes.max(0) as u64;
    }

    let oci_manifest_bytes: u64 = conn
        .query_row(
            "SELECT COALESCE(SUM(b.size), 0)
             FROM oci_manifest m
             JOIN cache c ON c.id = m.cache_id
             JOIN blob b ON b.id = m.blob_id
             WHERE c.deleted_at IS NULL",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;
    let oci_layer_bytes: u64 = conn
        .query_row(
            "SELECT COALESCE(SUM(b.size), 0)
             FROM (
                 SELECT DISTINCT mb.blob_id
                 FROM oci_manifest_blob mb
                 JOIN oci_manifest m ON m.id = mb.manifest_id
                 JOIN cache c ON c.id = m.cache_id
                 WHERE c.deleted_at IS NULL
             ) d
             JOIN blob b ON b.id = d.blob_id",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as u64;
    analytics.oci_bytes = oci_manifest_bytes.saturating_add(oci_layer_bytes);

    if let Ok(mut stmt) = conn.prepare(
        "SELECT c.name, o.store_path, COALESCE(n.nar_size, 0), COALESCE(o.system, ''), COALESCE(o.created_at, '')
         FROM object o
         JOIN cache c ON c.id = o.cache_id
         LEFT JOIN nar n ON n.id = o.nar_id
         WHERE c.deleted_at IS NULL
         ORDER BY COALESCE(n.nar_size, 0) DESC
         LIMIT 15",
    ) && let Ok(rows) = stmt.query_map([], |r| {
        let store_path: String = r.get(1)?;
        let (hash, name) = split_store_path(&store_path);
        Ok(TopPathEntry {
            cache: r.get(0)?,
            store_path,
            name,
            hash,
            nar_size_bytes: r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
            system: r.get(3).unwrap_or_default(),
            created_at: r.get(4).unwrap_or_default(),
        })
    }) {
        analytics.top_paths = rows.flatten().collect();
    }

    analytics
}

/// Discovers release repository slugs for a cache from SQLite `artifact` and `artifact_ref`.
pub(crate) fn discover_release_repos_sqlite(db_path: &Path, cache: &str) -> Vec<String> {
    let Ok(conn) = open_readonly(db_path) else {
        return Vec::new();
    };
    let mut repos = BTreeSet::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT DISTINCT a.repo
         FROM artifact a
         JOIN cache c ON c.id = a.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
           AND (a.kind = 'release' OR a.repo IS NOT NULL)
           AND a.repo IS NOT NULL AND a.repo != ''",
    ) && let Ok(rows) = stmt.query_map(params![cache], |r| r.get::<_, String>(0))
    {
        for repo in rows.flatten() {
            if repo.contains('/') {
                repos.insert(repo);
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare(
        "SELECT r.name
         FROM artifact_ref r
         JOIN cache c ON c.id = r.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1 AND r.name LIKE 'releases/%'",
    ) && let Ok(rows) = stmt.query_map(params![cache], |r| r.get::<_, String>(0))
    {
        for name in rows.flatten() {
            if let Some(rest) = name.strip_prefix("releases/")
                && let Some((repo, _channel)) = rest.rsplit_once('/')
                && repo.contains('/')
            {
                repos.insert(repo.to_owned());
            }
        }
    }
    repos.into_iter().collect()
}

/// Reads channel ref metadata (`updated_by`, `updated_at`) for a release repo from SQLite.
pub(crate) fn read_release_refs_sqlite(
    db_path: &Path,
    cache: &str,
    repo: &str,
) -> Vec<ReleaseChannelRef> {
    let Ok(conn) = open_readonly(db_path) else {
        return Vec::new();
    };
    let prefix = format!("releases/{repo}/");
    let like = format!("{prefix}%");
    let Ok(mut stmt) = conn.prepare(
        "SELECT r.name, r.target, r.updated_by, COALESCE(r.updated_at, '')
         FROM artifact_ref r
         JOIN cache c ON c.id = r.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1 AND r.name LIKE ?2
         ORDER BY r.name ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![cache, like], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2).ok().flatten(),
            r.get::<_, String>(3).unwrap_or_default(),
        ))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, target, updated_by, updated_at) in rows.flatten() {
        if let Some(ch) = name.strip_prefix(&prefix)
            && !ch.is_empty()
            && !ch.contains('/')
        {
            out.push(ReleaseChannelRef {
                channel: ch.to_owned(),
                target,
                updated_by,
                updated_at,
            });
        }
    }
    out
}

/// Reads release repo view directly from SQLite as fallback when upstream HTTP is unavailable.
pub(crate) fn read_release_repo_sqlite(db_path: &Path, cache: &str, repo: &str) -> ReleaseRepoView {
    let refs = read_release_refs_sqlite(db_path, cache, repo);
    let mut releases: BTreeMap<String, Vec<ReleaseAsset>> = BTreeMap::new();
    if let Ok(conn) = open_readonly(db_path)
        && let Ok(mut stmt) = conn.prepare(
            "SELECT a.path, a.git_ref, b.sha256, b.blake3, b.size, a.content_type,
                    a.platform, a.signature, a.immutable, COALESCE(a.created_at, '')
             FROM artifact a
             JOIN cache c ON c.id = a.cache_id
             JOIN blob b ON b.id = a.blob_id
             WHERE c.deleted_at IS NULL AND c.name = ?1 AND a.kind = 'release' AND a.repo = ?2
             ORDER BY a.created_at DESC",
        )
        && let Ok(rows) = stmt.query_map(params![cache, repo], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                r.get::<_, String>(2).unwrap_or_default(),
                r.get::<_, String>(3).unwrap_or_default(),
                r.get::<_, i64>(4).unwrap_or(0).max(0) as u64,
                r.get::<_, String>(5).unwrap_or_default(),
                r.get::<_, Option<String>>(6).ok().flatten(),
                r.get::<_, Option<String>>(7).ok().flatten(),
                r.get::<_, i64>(8).unwrap_or(0) != 0,
                r.get::<_, String>(9).unwrap_or_default(),
            ))
        })
    {
        for (
            path,
            tag,
            sha256,
            blake3,
            size_bytes,
            content_type,
            platform,
            signature,
            immutable,
            created_at,
        ) in rows.flatten()
        {
            if tag.is_empty() {
                continue;
            }
            let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
            releases.entry(tag.clone()).or_default().push(ReleaseAsset {
                tag,
                name,
                path,
                url: String::new(),
                sha256,
                blake3,
                size_bytes,
                content_type,
                platform,
                signature,
                immutable,
                created_at,
            });
        }
    }
    ReleaseRepoView {
        repo: repo.to_owned(),
        refs,
        releases,
    }
}

/// Reads Git LFS objects for a cache directly from SQLite `lfs_object`.
pub(crate) fn read_lfs_cache_listing(db_path: &Path, cache: &str) -> LfsCacheListing {
    let Ok(conn) = open_readonly(db_path) else {
        return LfsCacheListing::default();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT l.repo, l.oid, l.size, l.created_by, COALESCE(l.created_at, '')
         FROM lfs_object l
         JOIN cache c ON c.id = l.cache_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
         ORDER BY l.repo ASC, l.created_at DESC",
    ) else {
        return LfsCacheListing::default();
    };
    let Ok(rows) = stmt.query_map(params![cache], |r| {
        Ok(LfsObjectEntry {
            repo: r.get(0)?,
            oid: r.get(1)?,
            size_bytes: r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
            created_by: r.get::<_, Option<String>>(3).ok().flatten(),
            created_at: r.get(4).unwrap_or_default(),
        })
    }) else {
        return LfsCacheListing::default();
    };
    let mut repos_set = BTreeSet::new();
    let mut objects = Vec::new();
    let mut total_bytes = 0u64;
    for obj in rows.flatten() {
        repos_set.insert(obj.repo.clone());
        total_bytes = total_bytes.saturating_add(obj.size_bytes);
        objects.push(obj);
    }
    LfsCacheListing {
        repos: repos_set.into_iter().collect(),
        objects,
        total_bytes,
    }
}

/// Reads generic artifacts for a cache from SQLite as a fallback when upstream HTTP is unreachable.
#[allow(clippy::too_many_arguments)]
pub(crate) fn read_artifacts_sqlite(
    db_path: &Path,
    cache: &str,
    prefix: Option<&str>,
    kind: Option<&str>,
    repo: Option<&str>,
    platform: Option<&str>,
    limit: usize,
    offset: usize,
) -> Vec<ArtifactEntry> {
    let Ok(conn) = open_readonly(db_path) else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT a.path, a.kind, b.size, b.sha256, b.blake3, a.content_type,
                a.repo, a.git_ref, a.platform, COALESCE(a.metadata_json, '{}'),
                a.signature, a.immutable, a.expires_at, a.created_by, COALESCE(a.created_at, '')
         FROM artifact a
         JOIN cache c ON c.id = a.cache_id
         JOIN blob b ON b.id = a.blob_id
         WHERE c.deleted_at IS NULL AND c.name = ?1
         ORDER BY a.path ASC",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map(params![cache], |r| {
        let created_at: String = r.get(14).unwrap_or_default();
        let meta_raw: String = r.get(9).unwrap_or_default();
        Ok(ArtifactEntry {
            cache: cache.to_owned(),
            path: r.get(0)?,
            kind: r.get(1).unwrap_or_else(|_| "file".to_owned()),
            size_bytes: r.get::<_, i64>(2).unwrap_or(0).max(0) as u64,
            sha256: r.get(3).unwrap_or_default(),
            blake3: r.get(4).unwrap_or_default(),
            content_type: r.get(5).unwrap_or_default(),
            repo: r.get::<_, Option<String>>(6).ok().flatten(),
            git_ref: r.get::<_, Option<String>>(7).ok().flatten(),
            platform: r.get::<_, Option<String>>(8).ok().flatten(),
            metadata: serde_json::from_str(&meta_raw).unwrap_or_else(|_| serde_json::json!({})),
            signature: r.get::<_, Option<String>>(10).ok().flatten(),
            immutable: r.get::<_, i64>(11).unwrap_or(0) != 0,
            expires_at: r.get::<_, Option<String>>(12).ok().flatten(),
            created_by: r.get::<_, Option<String>>(13).ok().flatten(),
            updated_at: created_at.clone(),
            created_at,
            url: String::new(),
        })
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter(|a| {
            prefix.is_none_or(|p| p.is_empty() || a.path.starts_with(p))
                && kind.is_none_or(|k| k.is_empty() || a.kind == k)
                && repo.is_none_or(|rp| rp.is_empty() || a.repo.as_deref() == Some(rp))
                && platform.is_none_or(|pl| pl.is_empty() || a.platform.as_deref() == Some(pl))
        })
        .skip(offset)
        .take(limit)
        .collect()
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
