//! Read-only SQLite snapshot reader aligned with Warp's live schema (`0001_init.sql`, `0002_unified_auth.sql`, `0003_s3_offload.sql`) with fallback compatibility for minimal schemas.

use crate::protocol::{
    AuditLogEntry, EdgeHeartbeat, FileTransfer, HostnameRoute, InternalCa, InternalCertificate,
    NodeGroup, NodeGroupMember, OrgUsageMonthly, PeerMetric, PolicyRevision, PostureDefinition,
    PostureEvaluation, PresenceEvent, RelayHeartbeat, ServeSession, SshPolicy, SshRecordingMeta,
    SshSession, SubnetRoute, TagDefinition, TunnelRequestLog, TunnelRoutingRule, WarpApiKey,
    WarpAuthToken, WarpDevice, WarpDomain, WarpEdge, WarpEnrollmentToken, WarpNetwork, WarpOrg,
    WarpPolicyRule, WarpRelay, WarpRole, WarpServe, WarpSnapshot, WarpStats, WarpTunnel, WarpUser,
};
use rusqlite::{Connection, OpenFlags, Row, types::ValueRef};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({})", quote_ident(table));
    if let Ok(mut stmt) = conn.prepare(&sql)
        && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1))
    {
        for col in rows.flatten() {
            cols.insert(col);
        }
    }
    cols
}

fn pick_table<'a>(conn: &Connection, candidates: &[&'a str]) -> Option<(&'a str, HashSet<String>)> {
    for &name in candidates {
        let cols = table_columns(conn, name);
        if !cols.is_empty() {
            return Some((name, cols));
        }
    }
    None
}

fn pick_expr(cols: &HashSet<String>, candidates: &[&str]) -> String {
    for &c in candidates {
        if cols.contains(c) {
            return quote_ident(c);
        }
    }
    "NULL".to_owned()
}

fn select_exprs(table: &str, exprs: &[String], suffix: &str) -> String {
    let tbl = quote_ident(table);
    if suffix.is_empty() {
        format!("SELECT {} FROM {tbl}", exprs.join(", "))
    } else {
        format!("SELECT {} FROM {tbl} {suffix}", exprs.join(", "))
    }
}

fn select_sql(table: &str, cols: &HashSet<String>, desired: &[&str], suffix: &str) -> String {
    let exprs: Vec<String> = desired
        .iter()
        .map(|c| {
            if cols.contains(*c) {
                quote_ident(c)
            } else {
                "NULL".to_owned()
            }
        })
        .collect();
    select_exprs(table, &exprs, suffix)
}

fn col_str(r: &Row<'_>, idx: usize) -> String {
    match r.get_ref(idx) {
        Ok(ValueRef::Text(b)) => String::from_utf8_lossy(b).into_owned(),
        Ok(ValueRef::Integer(i)) => i.to_string(),
        Ok(ValueRef::Real(f)) => f.to_string(),
        _ => String::new(),
    }
}

fn col_opt_str(r: &Row<'_>, idx: usize) -> Option<String> {
    let s = col_str(r, idx);
    if s.is_empty() { None } else { Some(s) }
}

fn col_bool(r: &Row<'_>, idx: usize, default: bool) -> bool {
    match r.get_ref(idx) {
        Ok(ValueRef::Integer(v)) => v != 0,
        Ok(ValueRef::Text(b)) => {
            let s = String::from_utf8_lossy(b);
            matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        }
        _ => default,
    }
}

fn col_opt_bool(r: &Row<'_>, idx: usize) -> Option<bool> {
    match r.get_ref(idx) {
        Ok(ValueRef::Integer(v)) => Some(v != 0),
        Ok(ValueRef::Text(b)) => {
            let s = String::from_utf8_lossy(b);
            match s.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" => Some(true),
                "0" | "false" | "no" => Some(false),
                _ => None,
            }
        }
        _ => None,
    }
}

fn col_i64(r: &Row<'_>, idx: usize, default: i64) -> i64 {
    match r.get_ref(idx) {
        Ok(ValueRef::Integer(v)) => v,
        Ok(ValueRef::Real(f)) => f as i64,
        Ok(ValueRef::Text(b)) => String::from_utf8_lossy(b).trim().parse().unwrap_or(default),
        _ => default,
    }
}

fn col_opt_i64(r: &Row<'_>, idx: usize) -> Option<i64> {
    match r.get_ref(idx) {
        Ok(ValueRef::Integer(v)) => Some(v),
        Ok(ValueRef::Real(f)) => Some(f as i64),
        Ok(ValueRef::Text(b)) => String::from_utf8_lossy(b).trim().parse().ok(),
        _ => None,
    }
}

fn col_opt_f64(r: &Row<'_>, idx: usize) -> Option<f64> {
    match r.get_ref(idx) {
        Ok(ValueRef::Real(f)) => Some(f),
        Ok(ValueRef::Integer(v)) => Some(v as f64),
        Ok(ValueRef::Text(b)) => String::from_utf8_lossy(b).trim().parse().ok(),
        _ => None,
    }
}

fn parse_str_list(raw: Option<String>) -> Vec<String> {
    let Some(s) = raw else {
        return Vec::new();
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[')
        && let Ok(vec) = serde_json::from_str::<Vec<String>>(trimmed)
    {
        return vec;
    }
    trimmed
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_str_map(raw: Option<String>) -> BTreeMap<String, String> {
    let Some(s) = raw else {
        return BTreeMap::new();
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return BTreeMap::new();
    }
    serde_json::from_str::<BTreeMap<String, String>>(trimmed).unwrap_or_default()
}

fn normalize_selector_raw(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ("*".to_owned(), None);
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(s) = val.as_str() {
            return (s.to_owned(), None);
        }
        if let Some(obj) = val.as_object() {
            let name = obj.get("name").and_then(|v| v.as_str()).map(str::to_owned);
            if let Some(s) = obj.get("selector").and_then(|v| v.as_str()) {
                return (s.to_owned(), name);
            }
            if let Some(t) = obj.get("tag").and_then(|v| v.as_str()) {
                return (format!("tag:{t}"), name);
            }
            if let Some(g) = obj.get("group").and_then(|v| v.as_str()) {
                return (format!("group:{g}"), name);
            }
            if obj.get("any").and_then(|v| v.as_bool()) == Some(true) {
                return ("*".to_owned(), name);
            }
            return ("*".to_owned(), name);
        }
    }
    (trimmed.to_owned(), None)
}

fn ports_from_raw(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "*" || trimmed == "[]" {
        return "*".to_owned();
    }
    if trimmed.starts_with('[')
        && let Ok(serde_json::Value::Array(arr)) =
            serde_json::from_str::<serde_json::Value>(trimmed)
    {
        if arr.is_empty() {
            return "*".to_owned();
        }
        let joined: Vec<String> = arr
            .into_iter()
            .filter_map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .or_else(|| v.as_i64().map(|n| n.to_string()))
            })
            .collect();
        return if joined.is_empty() {
            "*".to_owned()
        } else {
            joined.join(",")
        };
    }
    trimmed.to_owned()
}

fn extract_cn_from_pem(pem: &str, fallback: &str) -> String {
    for line in pem.lines() {
        if let Some(rest) = line.strip_prefix("# CN=") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    fallback.to_owned()
}

fn format_epoch_or_iso(raw: Option<String>) -> Option<String> {
    let s = raw?;
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(ts) = trimmed.parse::<i64>() {
        if ts <= 0 {
            return None;
        }
        return Some(epoch_to_iso_utc(ts));
    }
    Some(trimmed.to_owned())
}

fn epoch_to_iso_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Reads a consistent read-only snapshot from Warp's SQLite database when co-located.
pub fn read_warp_sqlite_snapshot(path: &Path) -> anyhow::Result<WarpSnapshot> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut snap = WarpSnapshot::default();

    // 1. Organizations (`organization`, fallback `organizations`)
    if let Some((tbl, cols)) = pick_table(&conn, &["organization", "organizations"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "name",
                "slug",
                "quick_enroll_enabled",
                "snapshot_version",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpOrg {
                    id: col_str(r, 0),
                    name: col_str(r, 1),
                    slug: col_str(r, 2),
                    quick_enroll_enabled: col_bool(r, 3, false),
                    snapshot_version: col_i64(r, 4, 0),
                    created_at: col_str(r, 5),
                })
            })
        {
            snap.organizations = rows.flatten().collect();
        }
    }

    // 2. Networks
    let mut net_to_org: HashMap<String, String> = HashMap::new();
    if let Some((tbl, cols)) = pick_table(&conn, &["networks"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "cidr",
                "mtu",
                "default_action",
                "icmp_policy",
                "version",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let def = col_str(r, 5);
                Ok(WarpNetwork {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    cidr: col_str(r, 3),
                    mtu: col_i64(r, 4, 1280) as u32,
                    default_action: if def.is_empty() {
                        "allow".to_owned()
                    } else {
                        def
                    },
                    icmp_policy: col_opt_str(r, 6),
                    version: col_i64(r, 7, 0),
                    created_at: col_str(r, 8),
                })
            })
        {
            snap.networks = rows.flatten().collect();
            for n in &snap.networks {
                net_to_org.insert(n.id.clone(), n.organization_id.clone());
            }
        }
    }

    // 3. Devices + metadata enrichment
    if let Some((tbl, cols)) = pick_table(&conn, &["devices"]) {
        let ttl_expr = if cols.contains("inactivity_ttl") {
            "CAST(\"inactivity_ttl\" AS TEXT)".to_owned()
        } else {
            "NULL".to_owned()
        };
        let exprs = vec![
            pick_expr(&cols, &["endpoint_id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["name"]),
            pick_expr(&cols, &["type", "device_type"]),
            pick_expr(&cols, &["tenant_ipv6"]),
            pick_expr(&cols, &["public_ip"]),
            pick_expr(&cols, &["agent_connected"]),
            pick_expr(&cols, &["last_seen"]),
            pick_expr(&cols, &["network_id"]),
            pick_expr(&cols, &["assigned_ip"]),
            pick_expr(&cols, &["membership_status"]),
            pick_expr(&cols, &["tags"]),
            pick_expr(&cols, &["labels"]),
            pick_expr(&cols, &["os"]),
            pick_expr(&cols, &["latency_ms"]),
            pick_expr(&cols, &["path"]),
            pick_expr(&cols, &["exit_node"]),
            ttl_expr,
            pick_expr(&cols, &["expired_at"]),
            pick_expr(&cols, &["send_consent"]),
            pick_expr(&cols, &["metadata"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let mut os = col_opt_str(r, 13);
                let mut effective_config = None;
                if let Some(meta_raw) = col_opt_str(r, 20)
                    && let Ok(meta_val) = serde_json::from_str::<serde_json::Value>(&meta_raw)
                {
                    if os.is_none() {
                        os = meta_val
                            .get("os")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned);
                    }
                    effective_config = meta_val
                        .get("effectiveConfig")
                        .or_else(|| meta_val.get("effective_config"))
                        .cloned();
                }
                Ok(WarpDevice {
                    endpoint_id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    device_type: col_str(r, 3),
                    tenant_ipv6: col_str(r, 4),
                    public_ip: col_opt_str(r, 5),
                    agent_connected: col_bool(r, 6, false),
                    last_seen: col_str(r, 7),
                    network_id: col_opt_str(r, 8),
                    assigned_ip: col_opt_str(r, 9),
                    membership_status: col_opt_str(r, 10),
                    tags: parse_str_list(col_opt_str(r, 11)),
                    labels: parse_str_map(col_opt_str(r, 12)),
                    os,
                    latency_ms: col_opt_f64(r, 14),
                    path: col_opt_str(r, 15),
                    exit_node: col_bool(r, 16, false),
                    exit_allowed_cidrs: Vec::new(),
                    inactivity_ttl: col_opt_str(r, 17),
                    expired_at: col_opt_str(r, 18),
                    send_consent: col_opt_str(r, 19),
                    send_inbox_path: None,
                    send_pin_blobs: false,
                    effective_config,
                })
            })
        {
            snap.devices = rows.flatten().collect();
        }
    }

    // Enrich devices from network_memberships
    if let Some((tbl, cols)) = pick_table(
        &conn,
        &["network_memberships", "device_memberships", "memberships"],
    ) {
        let exprs = vec![
            pick_expr(&cols, &["endpoint_id"]),
            pick_expr(&cols, &["network_id"]),
            pick_expr(&cols, &["assigned_ip"]),
            pick_expr(&cols, &["status", "membership_status"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    col_str(r, 0),
                    col_opt_str(r, 1),
                    col_opt_str(r, 2),
                    col_opt_str(r, 3),
                ))
            })
        {
            for (ep, nid, ip, st) in rows.flatten() {
                if let Some(dev) = snap.devices.iter_mut().find(|d| d.endpoint_id == ep) {
                    if dev.network_id.is_none() {
                        dev.network_id = nid;
                    }
                    if dev.assigned_ip.is_none() {
                        dev.assigned_ip = ip;
                    }
                    if dev.membership_status.is_none() {
                        dev.membership_status = st;
                    }
                }
            }
        }
    }

    // Enrich devices from device_tags
    if let Some((tbl, cols)) = pick_table(&conn, &["device_tags"]) {
        let sql = select_sql(tbl, &cols, &["endpoint_id", "tag"], "ORDER BY tag ASC");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| Ok((col_str(r, 0), col_str(r, 1))))
        {
            for (ep, tag) in rows.flatten() {
                if !tag.is_empty()
                    && let Some(dev) = snap.devices.iter_mut().find(|d| d.endpoint_id == ep)
                    && !dev.tags.contains(&tag)
                {
                    dev.tags.push(tag);
                }
            }
        }
    }

    // Enrich devices from exit_node_config
    if let Some((tbl, cols)) = pick_table(&conn, &["exit_node_config"]) {
        let sql = select_sql(tbl, &cols, &["endpoint_id", "enabled", "allowed_cidrs"], "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    col_str(r, 0),
                    col_bool(r, 1, false),
                    parse_str_list(col_opt_str(r, 2)),
                ))
            })
        {
            for (ep, enabled, cidrs) in rows.flatten() {
                if let Some(dev) = snap.devices.iter_mut().find(|d| d.endpoint_id == ep) {
                    dev.exit_node = enabled;
                    dev.exit_allowed_cidrs = cidrs;
                }
            }
        }
    }

    // Enrich devices from endpoint_send_settings
    if let Some((tbl, cols)) = pick_table(&conn, &["endpoint_send_settings"]) {
        let exprs = vec![
            pick_expr(&cols, &["endpoint_id"]),
            pick_expr(&cols, &["consent_mode", "consent"]),
            pick_expr(&cols, &["inbox_path"]),
            pick_expr(&cols, &["pin_blobs"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    col_str(r, 0),
                    col_opt_str(r, 1),
                    col_opt_str(r, 2),
                    col_bool(r, 3, false),
                ))
            })
        {
            for (ep, mode, inbox, pin) in rows.flatten() {
                if let Some(dev) = snap.devices.iter_mut().find(|d| d.endpoint_id == ep) {
                    if mode.is_some() {
                        dev.send_consent = mode;
                    }
                    dev.send_inbox_path = inbox;
                    dev.send_pin_blobs = pin;
                }
            }
        }
    }

    // Read peer_metrics and enrich device latency_ms / path
    if let Some((tbl, cols)) = pick_table(&conn, &["peer_metrics"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "network_id",
                "from_endpoint_id",
                "to_endpoint_id",
                "latency_ms",
                "bytes_tx",
                "bytes_rx",
                "packet_loss_bps",
                "direct",
                "updated_at",
            ],
            "ORDER BY updated_at DESC LIMIT 500",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(PeerMetric {
                    network_id: col_str(r, 0),
                    from_endpoint_id: col_str(r, 1),
                    to_endpoint_id: col_str(r, 2),
                    latency_ms: col_opt_f64(r, 3),
                    bytes_tx: col_i64(r, 4, 0).max(0) as u64,
                    bytes_rx: col_i64(r, 5, 0).max(0) as u64,
                    packet_loss_bps: col_opt_i64(r, 6).map(|v| v.max(0) as u32),
                    direct: col_opt_bool(r, 7),
                    updated_at: col_str(r, 8),
                })
            })
        {
            snap.peer_metrics = rows.flatten().collect();
            for dev in &mut snap.devices {
                let peers: Vec<&PeerMetric> = snap
                    .peer_metrics
                    .iter()
                    .filter(|m| {
                        m.from_endpoint_id == dev.endpoint_id || m.to_endpoint_id == dev.endpoint_id
                    })
                    .collect();
                if !peers.is_empty() {
                    if dev.latency_ms.is_none() {
                        let lats: Vec<f64> = peers.iter().filter_map(|m| m.latency_ms).collect();
                        if !lats.is_empty() {
                            dev.latency_ms = Some(lats.iter().sum::<f64>() / (lats.len() as f64));
                        }
                    }
                    if dev.path.is_none() {
                        if peers.iter().any(|m| m.direct == Some(true)) {
                            dev.path = Some("direct".to_owned());
                        } else if peers.iter().any(|m| m.direct == Some(false)) {
                            dev.path = Some("relay".to_owned());
                        }
                    }
                }
            }
        }
    }

    // Read device_presence_events
    if let Some((tbl, cols)) = pick_table(&conn, &["device_presence_events"]) {
        let suffix = if cols.contains("id") {
            "ORDER BY id DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "endpoint_id",
                "organization_id",
                "network_id",
                "event",
                "public_ip",
                "at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(PresenceEvent {
                    id: col_i64(r, 0, 0),
                    endpoint_id: col_str(r, 1),
                    organization_id: col_str(r, 2),
                    network_id: col_str(r, 3),
                    event: col_str(r, 4),
                    public_ip: col_opt_str(r, 5),
                    at: col_str(r, 6),
                })
            })
        {
            snap.presence_events = rows.flatten().collect();
        }
    }

    // 4. Edges (+ certValidUntil from metadata JSON)
    if let Some((tbl, cols)) = pick_table(&conn, &["edges"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "kind",
                "region",
                "domain",
                "public_ip",
                "capacity_limit",
                "active_tunnels",
                "status",
                "last_heartbeat_at",
                "metadata",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let cert_valid_until = col_opt_str(r, 11).and_then(|meta| {
                    serde_json::from_str::<serde_json::Value>(&meta)
                        .ok()
                        .and_then(|v| {
                            v.get("certValidUntil")
                                .or_else(|| v.get("cert_valid_until"))
                                .and_then(|x| x.as_str())
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                        })
                });
                Ok(WarpEdge {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    kind: col_str(r, 3),
                    region: col_str(r, 4),
                    domain: col_str(r, 5),
                    public_ip: col_opt_str(r, 6),
                    capacity_limit: col_i64(r, 7, 0).max(0) as u32,
                    active_tunnels: col_i64(r, 8, 0).max(0) as u32,
                    status: col_str(r, 9),
                    last_heartbeat_at: col_opt_str(r, 10),
                    cert_valid_until,
                    created_at: col_str(r, 12),
                })
            })
        {
            snap.edges = rows.flatten().collect();
        }
    }

    // Edge heartbeats
    if let Some((tbl, cols)) = pick_table(&conn, &["edge_heartbeats"]) {
        let suffix = if cols.contains("recorded_at") {
            "ORDER BY recorded_at DESC LIMIT 300"
        } else {
            "LIMIT 300"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &["id", "edge_id", "active_tunnels", "recorded_at"],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(EdgeHeartbeat {
                    id: col_str(r, 0),
                    edge_id: col_str(r, 1),
                    active_tunnels: col_i64(r, 2, 0).max(0) as u32,
                    recorded_at: col_str(r, 3),
                })
            })
        {
            let mut list: Vec<EdgeHeartbeat> = rows.flatten().collect();
            list.reverse();
            snap.edge_heartbeats = list;
        }
    }

    // 5. Relays
    if let Some((tbl, cols)) = pick_table(&conn, &["relays"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "url",
                "region",
                "status",
                "qad_enabled",
                "access_mode",
                "last_heartbeat_at",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpRelay {
                    id: col_str(r, 0),
                    organization_id: col_opt_str(r, 1),
                    name: col_str(r, 2),
                    url: col_str(r, 3),
                    region: col_str(r, 4),
                    status: col_str(r, 5),
                    qad_enabled: col_bool(r, 6, false),
                    access_mode: col_str(r, 7),
                    last_heartbeat_at: col_opt_str(r, 8),
                    created_at: col_str(r, 9),
                })
            })
        {
            snap.relays = rows.flatten().collect();
        }
    }

    // Relay heartbeats
    if let Some((tbl, cols)) = pick_table(&conn, &["relay_heartbeats"]) {
        let suffix = if cols.contains("recorded_at") {
            "ORDER BY recorded_at DESC LIMIT 300"
        } else {
            "LIMIT 300"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &["id", "relay_id", "recorded_at", "metrics"],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let metrics_val = col_opt_str(r, 3)
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
                let active_connections = metrics_val
                    .as_ref()
                    .and_then(|v| {
                        v.get("active_connections")
                            .or_else(|| v.get("activeConnections"))
                            .or_else(|| v.get("connections"))
                            .or_else(|| v.get("clients"))
                            .and_then(|x| x.as_u64())
                    })
                    .unwrap_or(0);
                let bytes_forwarded = metrics_val
                    .as_ref()
                    .and_then(|v| {
                        v.get("bytes_forwarded")
                            .or_else(|| v.get("bytesForwarded"))
                            .or_else(|| v.get("relay_bytes"))
                            .and_then(|x| x.as_u64())
                    })
                    .unwrap_or(0);
                Ok(RelayHeartbeat {
                    id: col_str(r, 0),
                    relay_id: col_str(r, 1),
                    recorded_at: col_str(r, 2),
                    active_connections,
                    bytes_forwarded,
                    metrics: metrics_val,
                })
            })
        {
            let mut list: Vec<RelayHeartbeat> = rows.flatten().collect();
            list.reverse();
            snap.relay_heartbeats = list;
        }
    }

    // Org usage monthly
    if let Some((tbl, cols)) = pick_table(&conn, &["org_usage_monthly"]) {
        let suffix = if cols.contains("month") {
            "ORDER BY month DESC LIMIT 60"
        } else {
            "LIMIT 60"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "organization_id",
                "month",
                "relay_bytes",
                "public_tunnel_bytes",
                "updated_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(OrgUsageMonthly {
                    organization_id: col_str(r, 0),
                    month: col_i64(r, 1, 0),
                    relay_bytes: col_i64(r, 2, 0).max(0) as u64,
                    public_tunnel_bytes: col_i64(r, 3, 0).max(0) as u64,
                    updated_at: col_str(r, 4),
                })
            })
        {
            snap.org_usage = rows.flatten().collect();
        }
    }

    // 6. Tunnels
    if let Some((tbl, cols)) = pick_table(&conn, &["tunnels"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "endpoint_id",
                "edge_id",
                "local_port",
                "protocol",
                "subdomain",
                "public_hostname",
                "status",
                "basic_auth_user",
                "error_message",
                "expires_at",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpTunnel {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_str(r, 2),
                    endpoint_id: col_str(r, 3),
                    edge_id: col_opt_str(r, 4),
                    local_port: col_i64(r, 5, 0).max(0) as u16,
                    protocol: col_str(r, 6),
                    subdomain: col_str(r, 7),
                    public_hostname: col_str(r, 8),
                    status: col_str(r, 9),
                    basic_auth_user: col_opt_str(r, 10),
                    error_message: col_opt_str(r, 11),
                    expires_at: col_opt_str(r, 12),
                    created_at: col_str(r, 13),
                })
            })
        {
            snap.tunnels = rows.flatten().collect();
        }
    }

    // Tunnel routing rules (`path_pattern` / `external_port` / `target_endpoint_id`, fallback `match_pattern`)
    if let Some((tbl, cols)) = pick_table(&conn, &["tunnel_routing_rules", "tunnel_rules"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["tunnel_id"]),
            pick_expr(&cols, &["kind"]),
            pick_expr(&cols, &["match_pattern", "path_pattern"]),
            pick_expr(&cols, &["external_port"]),
            pick_expr(&cols, &["target_endpoint_id"]),
            pick_expr(&cols, &["target_port"]),
            pick_expr(&cols, &["strip_prefix"]),
            pick_expr(&cols, &["priority"]),
            pick_expr(&cols, &["enabled"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let pat = col_opt_str(r, 3)
                    .or_else(|| col_opt_i64(r, 4).map(|p| format!(":{p}")))
                    .unwrap_or_default();
                Ok(TunnelRoutingRule {
                    id: col_str(r, 0),
                    tunnel_id: col_str(r, 1),
                    kind: col_str(r, 2),
                    match_pattern: pat,
                    target_endpoint_id: col_opt_str(r, 5),
                    target_port: col_i64(r, 6, 0).max(0) as u16,
                    strip_prefix: col_bool(r, 7, false),
                    priority: col_i64(r, 8, 100) as i32,
                    enabled: col_bool(r, 9, true),
                })
            })
        {
            snap.tunnel_rules = rows.flatten().collect();
        }
    }

    // Tunnel request logs
    if let Some((tbl, cols)) = pick_table(&conn, &["tunnel_request_logs"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "tunnel_id",
                "organization_id",
                "method",
                "path",
                "status_code",
                "latency_ms",
                "source_ip",
                "created_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(TunnelRequestLog {
                    id: col_str(r, 0),
                    tunnel_id: col_str(r, 1),
                    organization_id: col_str(r, 2),
                    method: col_str(r, 3),
                    path: col_str(r, 4),
                    status_code: col_i64(r, 5, 0).max(0) as u16,
                    latency_ms: col_i64(r, 6, 0).max(0) as u64,
                    source_ip: col_opt_str(r, 7),
                    created_at: col_str(r, 8),
                })
            })
        {
            snap.tunnel_request_logs = rows.flatten().collect();
        }
    }

    // 7. Serves + serve_sessions
    if let Some((tbl, cols)) = pick_table(&conn, &["serves"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "endpoint_id",
                "local_port",
                "protocol",
                "internal_hostname",
                "access_mode",
                "allowed_tags",
                "status",
                "active_sessions",
                "error_message",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpServe {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_str(r, 2),
                    endpoint_id: col_str(r, 3),
                    local_port: col_i64(r, 4, 0).max(0) as u16,
                    protocol: col_str(r, 5),
                    internal_hostname: col_str(r, 6),
                    access_mode: col_str(r, 7),
                    allowed_tags: parse_str_list(col_opt_str(r, 8)),
                    status: col_str(r, 9),
                    active_sessions: col_i64(r, 10, 0).max(0) as u32,
                    error_message: col_opt_str(r, 11),
                    created_at: col_str(r, 12),
                })
            })
        {
            snap.serves = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["serve_sessions"]) {
        let suffix = if cols.contains("last_seen_at") {
            "ORDER BY last_seen_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "serve_id",
                "peer_endpoint_id",
                "peer_hostname",
                "connected_at",
                "bytes_in",
                "bytes_out",
                "last_seen_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(ServeSession {
                    id: col_str(r, 0),
                    serve_id: col_str(r, 1),
                    peer_endpoint_id: col_str(r, 2),
                    peer_hostname: col_opt_str(r, 3),
                    connected_at: col_str(r, 4),
                    bytes_in: col_i64(r, 5, 0).max(0) as u64,
                    bytes_out: col_i64(r, 6, 0).max(0) as u64,
                    last_seen_at: col_str(r, 7),
                })
            })
        {
            snap.serve_sessions = rows.flatten().collect();
            let mut counts: HashMap<String, u32> = HashMap::new();
            for ss in &snap.serve_sessions {
                *counts.entry(ss.serve_id.clone()).or_insert(0) += 1;
            }
            for s in &mut snap.serves {
                if let Some(&cnt) = counts.get(&s.id)
                    && s.active_sessions == 0
                {
                    s.active_sessions = cnt;
                }
            }
        }
    }

    // 8. Subnet & Hostname routes
    if let Some((tbl, cols)) = pick_table(&conn, &["subnet_routes"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "network_id",
                "endpoint_id",
                "cidr",
                "description",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(SubnetRoute {
                    id: col_str(r, 0),
                    network_id: col_str(r, 1),
                    endpoint_id: col_str(r, 2),
                    cidr: col_str(r, 3),
                    description: col_str(r, 4),
                    enabled: col_bool(r, 5, true),
                })
            })
        {
            snap.subnet_routes = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["hostname_routes"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "network_id",
                "endpoint_id",
                "hostname",
                "is_wildcard",
                "target_ip",
                "description",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(HostnameRoute {
                    id: col_str(r, 0),
                    network_id: col_str(r, 1),
                    endpoint_id: col_str(r, 2),
                    hostname: col_str(r, 3),
                    is_wildcard: col_bool(r, 4, false),
                    target_ip: col_str(r, 5),
                    description: col_str(r, 6),
                    enabled: col_bool(r, 7, true),
                })
            })
        {
            snap.hostname_routes = rows.flatten().collect();
        }
    }

    // 9. Domains (`organization_domains`, fallback `domains`)
    if let Some((tbl, cols)) = pick_table(&conn, &["organization_domains", "domains"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "domain",
                "edge_id",
                "tls_mode",
                "verified",
                "cert_valid_until",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpDomain {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    domain: col_str(r, 2),
                    edge_id: col_opt_str(r, 3),
                    tls_mode: col_str(r, 4),
                    verified: col_bool(r, 5, false),
                    cert_valid_until: col_opt_str(r, 6),
                    created_at: col_str(r, 7),
                })
            })
        {
            snap.domains = rows.flatten().collect();
        }
    }

    // 10. Internal Leaf Certificates + CAs (`organization_cas`, fallback `internal_cas`)
    let mut issued_certs_by_org: HashMap<String, u64> = HashMap::new();
    if let Some((tbl, cols)) = pick_table(&conn, &["internal_certificates"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "endpoint_id",
                "hostname",
                "fingerprint_sha256",
                "not_before",
                "not_after",
                "revoked_at",
                "created_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(InternalCertificate {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    endpoint_id: col_str(r, 2),
                    hostname: col_str(r, 3),
                    fingerprint_sha256: col_str(r, 4),
                    not_before: col_str(r, 5),
                    not_after: col_str(r, 6),
                    revoked_at: col_opt_str(r, 7),
                    created_at: col_str(r, 8),
                })
            })
        {
            snap.internal_certificates = rows.flatten().collect();
            for cert in &snap.internal_certificates {
                *issued_certs_by_org
                    .entry(cert.organization_id.clone())
                    .or_insert(0) += 1;
            }
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["organization_cas", "internal_cas"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["common_name"]),
            pick_expr(&cols, &["certificate_pem"]),
            pick_expr(&cols, &["fingerprint_sha256", "fingerprint"]),
            pick_expr(&cols, &["status"]),
            pick_expr(&cols, &["not_after"]),
            pick_expr(&cols, &["issued_certs"]),
            pick_expr(&cols, &["created_at"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let org_id = col_str(r, 1);
                let cn_col = col_str(r, 2);
                let pem = col_str(r, 3);
                let common_name = if !cn_col.is_empty() {
                    cn_col
                } else {
                    extract_cn_from_pem(&pem, &format!("{org_id} Internal CA"))
                };
                let raw_issued = col_opt_i64(r, 7);
                let issued_certs = raw_issued
                    .map(|v| v.max(0) as u64)
                    .unwrap_or_else(|| issued_certs_by_org.get(&org_id).copied().unwrap_or(0));
                Ok(InternalCa {
                    id: col_str(r, 0),
                    organization_id: org_id,
                    common_name,
                    fingerprint: col_str(r, 4),
                    status: col_str(r, 5),
                    not_after: col_str(r, 6),
                    issued_certs,
                    created_at: col_str(r, 8),
                })
            })
        {
            snap.internal_cas = rows.flatten().collect();
        }
    }

    // 11. SSH Sessions (`src_endpoint_id`/`dst_endpoint_id`, fallback `source_endpoint_id`/`target_endpoint_id`)
    if let Some((tbl, cols)) = pick_table(&conn, &["ssh_sessions"]) {
        let suffix = if cols.contains("started_at") {
            "ORDER BY started_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["src_endpoint_id", "source_endpoint_id"]),
            pick_expr(&cols, &["dst_endpoint_id", "target_endpoint_id"]),
            pick_expr(&cols, &["target_user"]),
            pick_expr(&cols, &["status"]),
            pick_expr(&cols, &["recorded"]),
            pick_expr(&cols, &["started_at"]),
            pick_expr(&cols, &["ended_at"]),
        ];
        let sql = select_exprs(tbl, &exprs, suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let raw_st = col_str(r, 5);
                let status = match raw_st.as_str() {
                    "ended" => "closed".to_owned(),
                    "killed" => "terminated".to_owned(),
                    _ => raw_st,
                };
                Ok(SshSession {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    source_endpoint_id: col_str(r, 2),
                    target_endpoint_id: col_str(r, 3),
                    target_user: col_str(r, 4),
                    status,
                    recorded: col_bool(r, 6, false),
                    started_at: col_str(r, 7),
                    ended_at: col_opt_str(r, 8),
                })
            })
        {
            snap.ssh_sessions = rows.flatten().collect();
        }
    }

    // SSH Recordings metadata (`0001_init.sql` + `0003_s3_offload.sql`)
    if let Some((tbl, cols)) = pick_table(&conn, &["ssh_recordings"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "session_id",
                "organization_id",
                "network_id",
                "recorder_endpoint_id",
                "content_sha256",
                "byte_size",
                "duration_ms",
                "s3_key",
                "created_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(SshRecordingMeta {
                    id: col_str(r, 0),
                    session_id: col_str(r, 1),
                    organization_id: col_str(r, 2),
                    network_id: col_str(r, 3),
                    recorder_endpoint_id: col_str(r, 4),
                    content_sha256: col_str(r, 5),
                    byte_size: col_i64(r, 6, 0).max(0) as u64,
                    duration_ms: col_opt_i64(r, 7).map(|v| v.max(0) as u64),
                    s3_key: col_opt_str(r, 8),
                    created_at: col_str(r, 9),
                })
            })
        {
            snap.ssh_recordings = rows.flatten().collect();
        }
    }

    // 12. SSH Policies (`src_selector`/`dst_selector`/`users`/`record`/`check_period_secs`/`recorder`/`enforce_recorder`)
    if let Some((tbl, cols)) = pick_table(&conn, &["ssh_policies"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["network_id"]),
            pick_expr(&cols, &["name"]),
            pick_expr(&cols, &["src_selector", "src"]),
            pick_expr(&cols, &["dst_selector", "dst"]),
            pick_expr(&cols, &["users", "allowed_users"]),
            pick_expr(&cols, &["record", "record_session"]),
            pick_expr(&cols, &["recorder"]),
            pick_expr(&cols, &["enforce_recorder"]),
            pick_expr(&cols, &["check_period_secs"]),
            pick_expr(&cols, &["action"]),
            pick_expr(&cols, &["priority"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let id = col_str(r, 0);
                let net_id = col_opt_str(r, 2);
                let org_id = {
                    let o = col_str(r, 1);
                    if !o.is_empty() {
                        o
                    } else {
                        net_id
                            .as_deref()
                            .and_then(|nid| net_to_org.get(nid))
                            .cloned()
                            .unwrap_or_default()
                    }
                };
                let (src, src_name) = normalize_selector_raw(&col_str(r, 4));
                let (dst, _) = normalize_selector_raw(&col_str(r, 5));
                let name = {
                    let n = col_str(r, 3);
                    if !n.is_empty() {
                        n
                    } else if let Some(sn) = src_name {
                        sn
                    } else {
                        format!("ssh-{}", id.chars().take(8).collect::<String>())
                    }
                };
                let raw_action = col_str(r, 11);
                let action = if raw_action.eq_ignore_ascii_case("deny") {
                    "deny".to_owned()
                } else {
                    "allow".to_owned()
                };
                Ok(SshPolicy {
                    id,
                    organization_id: org_id,
                    network_id: net_id,
                    name,
                    src,
                    dst,
                    allowed_users: parse_str_list(col_opt_str(r, 6)),
                    record_session: col_bool(r, 7, false),
                    recorder: col_opt_str(r, 8),
                    enforce_recorder: col_bool(r, 9, false),
                    check_period_secs: col_opt_i64(r, 10).map(|v| v.max(0) as u64),
                    action,
                    priority: col_i64(r, 12, 100) as i32,
                })
            })
        {
            snap.ssh_policies = rows.flatten().collect();
        }
    }

    // 13. File Transfers (`file_name`, `blake3_hash`, `progress_pct`, `bytes_transferred`, `error`)
    if let Some((tbl, cols)) = pick_table(&conn, &["file_transfers", "transfers"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC LIMIT 200"
        } else {
            "LIMIT 200"
        };
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["sender_endpoint_id"]),
            pick_expr(&cols, &["receiver_endpoint_id"]),
            pick_expr(&cols, &["file_name", "filename"]),
            pick_expr(&cols, &["size_bytes"]),
            pick_expr(&cols, &["blake3_hash"]),
            pick_expr(&cols, &["status"]),
            pick_expr(&cols, &["progress_pct"]),
            pick_expr(&cols, &["bytes_transferred"]),
            pick_expr(&cols, &["error"]),
            pick_expr(&cols, &["created_at"]),
        ];
        let sql = select_exprs(tbl, &exprs, suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let raw_st = col_str(r, 7);
                let status = if raw_st == "offered" {
                    "pending".to_owned()
                } else {
                    raw_st
                };
                Ok(FileTransfer {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    sender_endpoint_id: col_str(r, 2),
                    receiver_endpoint_id: col_str(r, 3),
                    filename: col_str(r, 4),
                    size_bytes: col_i64(r, 5, 0).max(0) as u64,
                    blake3_hash: col_str(r, 6),
                    status,
                    progress_pct: col_i64(r, 8, 0).clamp(0, 100) as u8,
                    bytes_transferred: col_i64(r, 9, 0).max(0) as u64,
                    error: col_opt_str(r, 10),
                    created_at: col_str(r, 11),
                })
            })
        {
            snap.transfers = rows.flatten().collect();
        }
    }

    // 14. Tag definitions (`owners` JSON or dedicated columns)
    if let Some((tbl, cols)) = pick_table(&conn, &["tag_definitions", "tags"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "description",
                "auto_approve",
                "owners",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let mut description = col_str(r, 3);
                let mut auto_approve = col_bool(r, 4, false);
                if let Some(owners_raw) = col_opt_str(r, 5)
                    && let Ok(val) = serde_json::from_str::<serde_json::Value>(&owners_raw)
                {
                    if description.is_empty()
                        && let Some(d) = val.get("description").and_then(|v| v.as_str())
                    {
                        description = d.to_owned();
                    }
                    if !auto_approve
                        && let Some(a) = val.get("auto_approve").and_then(|v| v.as_bool())
                    {
                        auto_approve = a;
                    }
                }
                Ok(TagDefinition {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    description,
                    auto_approve,
                    created_at: col_str(r, 6),
                })
            })
        {
            snap.tags = rows.flatten().collect();
        }
    }

    // 15. Node groups (`ha_enabled`, `active_endpoint_id`, `network_id`) + `node_group_members`
    if let Some((tbl, cols)) = pick_table(&conn, &["node_groups"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "name",
                "description",
                "ha_enabled",
                "active_endpoint_id",
                "endpoint_ids",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let net_id = col_opt_str(r, 2);
                let org_id = {
                    let o = col_str(r, 1);
                    if !o.is_empty() {
                        o
                    } else {
                        net_id
                            .as_deref()
                            .and_then(|nid| net_to_org.get(nid))
                            .cloned()
                            .unwrap_or_default()
                    }
                };
                let eps = parse_str_list(col_opt_str(r, 7));
                let members = eps
                    .iter()
                    .map(|ep| NodeGroupMember {
                        endpoint_id: ep.clone(),
                        priority: 100,
                    })
                    .collect();
                Ok(NodeGroup {
                    id: col_str(r, 0),
                    organization_id: org_id,
                    network_id: net_id,
                    name: col_str(r, 3),
                    description: col_str(r, 4),
                    ha_enabled: col_bool(r, 5, false),
                    active_endpoint_id: col_opt_str(r, 6),
                    endpoint_ids: eps,
                    members,
                })
            })
        {
            snap.node_groups = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["node_group_members"]) {
        let suffix = if cols.contains("priority") {
            "ORDER BY priority ASC"
        } else {
            ""
        };
        let sql = select_sql(tbl, &cols, &["group_id", "endpoint_id", "priority"], suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((col_str(r, 0), col_str(r, 1), col_i64(r, 2, 100) as i32))
            })
        {
            let mut by_group: HashMap<String, Vec<NodeGroupMember>> = HashMap::new();
            for (gid, ep, prio) in rows.flatten() {
                by_group.entry(gid).or_default().push(NodeGroupMember {
                    endpoint_id: ep,
                    priority: prio,
                });
            }
            for grp in &mut snap.node_groups {
                if let Some(mems) = by_group.remove(&grp.id) {
                    grp.endpoint_ids = mems.iter().map(|m| m.endpoint_id.clone()).collect();
                    grp.members = mems;
                }
            }
        }
    }

    // 16. Posture definitions (`assertions`, `description`, fallback `expression`/`enforcement`/`remediation`)
    let mut posture_names: HashMap<String, String> = HashMap::new();
    if let Some((tbl, cols)) = pick_table(&conn, &["posture_definitions"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "name",
                "expression",
                "assertions",
                "enforcement",
                "remediation",
                "description",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let mut expression = col_str(r, 4);
                let assertions_raw = col_opt_str(r, 5);
                let mut enforcement = col_str(r, 6);
                let mut remediation = col_str(r, 7);
                let description = col_str(r, 8);
                let mut enabled = col_bool(r, 9, true);
                if let Some(raw) = assertions_raw {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if expression.is_empty() {
                            expression = val
                                .get("expression")
                                .and_then(|v| v.as_str())
                                .map(str::to_owned)
                                .unwrap_or_else(|| val.to_string());
                        }
                        if enforcement.is_empty()
                            && let Some(e) = val.get("enforcement").and_then(|v| v.as_str())
                        {
                            enforcement = e.to_owned();
                        }
                        if remediation.is_empty()
                            && let Some(rem) = val.get("remediation").and_then(|v| v.as_str())
                        {
                            remediation = rem.to_owned();
                        }
                        if let Some(en) = val.get("enabled").and_then(|v| v.as_bool()) {
                            enabled = en;
                        }
                    } else if expression.is_empty() {
                        expression = raw;
                    }
                }
                if enforcement.is_empty() {
                    enforcement = "warn".to_owned();
                }
                if remediation.is_empty() {
                    remediation = description;
                }
                let id = col_str(r, 0);
                let name = col_str(r, 3);
                Ok(PostureDefinition {
                    id,
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    name,
                    expression,
                    enforcement,
                    remediation,
                    enabled,
                })
            })
        {
            snap.posture_definitions = rows.flatten().collect();
            for pd in &snap.posture_definitions {
                posture_names.insert(pd.id.clone(), pd.name.clone());
            }
        }
    }

    // 17. Posture evaluations (real per-definition rows OR legacy pre-aggregated rows)
    if let Some((tbl, cols)) = pick_table(&conn, &["posture_evaluations"]) {
        if cols.contains("posture_definition_id") {
            let suffix = if cols.contains("evaluated_at") {
                "ORDER BY evaluated_at DESC"
            } else {
                ""
            };
            let sql = select_sql(
                tbl,
                &cols,
                &[
                    "endpoint_id",
                    "posture_definition_id",
                    "passed",
                    "failing_assertions",
                    "score",
                    "evaluated_at",
                ],
                suffix,
            );
            if let Ok(mut stmt) = conn.prepare(&sql)
                && let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        col_str(r, 0),
                        col_str(r, 1),
                        col_bool(r, 2, false),
                        col_opt_str(r, 3),
                        col_opt_i64(r, 4),
                        col_str(r, 5),
                    ))
                })
            {
                let mut by_ep: BTreeMap<String, PostureEvaluation> = BTreeMap::new();
                for (ep, def_id, passed, failing_raw, score_opt, eval_at) in rows.flatten() {
                    let def_name = posture_names
                        .get(&def_id)
                        .cloned()
                        .unwrap_or_else(|| def_id.chars().take(12).collect());
                    let entry = by_ep
                        .entry(ep.clone())
                        .or_insert_with(|| PostureEvaluation {
                            endpoint_id: ep,
                            score: score_opt.unwrap_or(100).clamp(0, 100) as u32,
                            compliant: true,
                            passed: Vec::new(),
                            failed: Vec::new(),
                            evaluated_at: eval_at,
                        });
                    if passed {
                        if !entry.passed.contains(&def_name) {
                            entry.passed.push(def_name);
                        }
                    } else {
                        entry.compliant = false;
                        if !entry.failed.contains(&def_name) {
                            entry.failed.push(def_name);
                        }
                        for f in parse_str_list(failing_raw) {
                            if !entry.failed.contains(&f) {
                                entry.failed.push(f);
                            }
                        }
                    }
                }
                snap.posture_evaluations = by_ep.into_values().collect();
            }
        } else {
            let sql = select_sql(
                tbl,
                &cols,
                &[
                    "endpoint_id",
                    "score",
                    "compliant",
                    "passed",
                    "failed",
                    "evaluated_at",
                ],
                "",
            );
            if let Ok(mut stmt) = conn.prepare(&sql)
                && let Ok(rows) = stmt.query_map([], |r| {
                    Ok(PostureEvaluation {
                        endpoint_id: col_str(r, 0),
                        score: col_i64(r, 1, 0).max(0) as u32,
                        compliant: col_bool(r, 2, false),
                        passed: parse_str_list(col_opt_str(r, 3)),
                        failed: parse_str_list(col_opt_str(r, 4)),
                        evaluated_at: col_str(r, 5),
                    })
                })
            {
                snap.posture_evaluations = rows.flatten().collect();
            }
        }
    }

    // Posture org settings
    if let Some((tbl, cols)) = pick_table(&conn, &["posture_org_settings"]) {
        let suffix = if cols.contains("updated_at") {
            "ORDER BY updated_at DESC LIMIT 1"
        } else {
            "LIMIT 1"
        };
        let sql = select_sql(tbl, &cols, &["mode"], suffix);
        if let Ok(mode) = conn.query_row(&sql, [], |r| Ok(col_str(r, 0)))
            && !mode.is_empty()
        {
            snap.ops.posture_enforcement = mode;
        }
    }

    // 18. Users (`"user"`, fallback `users`)
    if let Some((tbl, cols)) = pick_table(&conn, &["user", "users"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["name"]),
            pick_expr(&cols, &["email"]),
            pick_expr(&cols, &["role"]),
            pick_expr(&cols, &["status"]),
            pick_expr(&cols, &["banned"]),
            pick_expr(&cols, &["email_verified"]),
            pick_expr(&cols, &["last_active_at", "updated_at"]),
            pick_expr(&cols, &["created_at"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let role = {
                    let rl = col_str(r, 3);
                    if rl.is_empty() {
                        "member".to_owned()
                    } else {
                        rl
                    }
                };
                let status = {
                    let st = col_str(r, 4);
                    if !st.is_empty() {
                        st
                    } else if col_bool(r, 5, false) {
                        "banned".to_owned()
                    } else if col_bool(r, 6, false) {
                        "active".to_owned()
                    } else {
                        "invited".to_owned()
                    }
                };
                Ok(WarpUser {
                    id: col_str(r, 0),
                    name: col_str(r, 1),
                    email: col_str(r, 2),
                    role,
                    status,
                    last_active_at: col_opt_str(r, 7),
                    created_at: col_str(r, 8),
                })
            })
        {
            snap.users = rows.flatten().collect();
        }
    }

    // 19. Roles (`organization_role`, fallback `roles`)
    if let Some((tbl, cols)) = pick_table(&conn, &["organization_role", "roles"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["role", "name"]),
            pick_expr(&cols, &["position"]),
            pick_expr(&cols, &["permission", "permissions"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpRole {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    position: col_i64(r, 3, 100) as i32,
                    permissions: parse_str_list(col_opt_str(r, 4)),
                })
            })
        {
            snap.roles = rows.flatten().collect();
        }
    }

    // 20. API Keys (`secret_prefix`, fallback `prefix`)
    if let Some((tbl, cols)) = pick_table(&conn, &["api_keys"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["name"]),
            pick_expr(&cols, &["secret_prefix", "prefix"]),
            pick_expr(&cols, &["scopes"]),
            pick_expr(&cols, &["expires_at"]),
            pick_expr(&cols, &["revoked_at"]),
            pick_expr(&cols, &["created_at"]),
        ];
        let sql = select_exprs(tbl, &exprs, "");
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpApiKey {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    prefix: col_str(r, 3),
                    scopes: parse_str_list(col_opt_str(r, 4)),
                    expires_at: col_opt_str(r, 5),
                    revoked_at: col_opt_str(r, 6),
                    created_at: col_str(r, 7),
                })
            })
        {
            snap.api_keys = rows.flatten().collect();
        }
    }

    // 21. Enrollment tokens
    if let Some((tbl, cols)) = pick_table(&conn, &["enrollment_tokens"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "token_hash",
                "organization_id",
                "network_id",
                "tags",
                "expires_at",
                "used_at",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpEnrollmentToken {
                    token_hash: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_str(r, 2),
                    tags: parse_str_list(col_opt_str(r, 3)),
                    expires_at: col_str(r, 4),
                    used_at: col_opt_str(r, 5),
                    created_at: col_str(r, 6),
                })
            })
        {
            snap.enrollment_tokens = rows.flatten().collect();
        }
    }

    // 22. PQ Auth Tokens (`jti` PK from `0002_unified_auth.sql`, fallback `id`)
    if let Some((tbl, cols)) = pick_table(&conn, &["auth_tokens"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC"
        } else {
            ""
        };
        let exprs = vec![
            pick_expr(&cols, &["jti", "id"]),
            pick_expr(&cols, &["subject"]),
            pick_expr(&cols, &["name"]),
            pick_expr(&cols, &["alg"]),
            pick_expr(&cols, &["scopes"]),
            pick_expr(&cols, &["created_at"]),
            pick_expr(&cols, &["expires_at"]),
            pick_expr(&cols, &["revoked"]),
        ];
        let sql = select_exprs(tbl, &exprs, suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpAuthToken {
                    id: col_str(r, 0),
                    subject: col_str(r, 1),
                    name: col_str(r, 2),
                    alg: col_str(r, 3),
                    scopes: parse_str_list(col_opt_str(r, 4)),
                    created_at: format_epoch_or_iso(col_opt_str(r, 5)).unwrap_or_default(),
                    expires_at: format_epoch_or_iso(col_opt_str(r, 6)),
                    revoked: col_bool(r, 7, false),
                })
            })
        {
            snap.auth_tokens = rows.flatten().collect();
        }
    }

    // 23. Policies (`slug`/`src_selector`/`dst_selector`/`src_posture`/`order_index`/`enabled`)
    if let Some((tbl, cols)) = pick_table(&conn, &["policies", "policy_rules"]) {
        let exprs = vec![
            pick_expr(&cols, &["id"]),
            pick_expr(&cols, &["organization_id"]),
            pick_expr(&cols, &["network_id"]),
            pick_expr(&cols, &["slug", "name"]),
            pick_expr(&cols, &["action"]),
            pick_expr(&cols, &["src_selector", "src"]),
            pick_expr(&cols, &["dst_selector", "dst"]),
            pick_expr(&cols, &["src_posture"]),
            pick_expr(&cols, &["protocol"]),
            pick_expr(&cols, &["ports"]),
            pick_expr(&cols, &["priority"]),
            pick_expr(&cols, &["order_index"]),
            pick_expr(&cols, &["enabled"]),
        ];
        let suffix = if cols.contains("priority") {
            "ORDER BY priority ASC"
        } else {
            ""
        };
        let sql = select_exprs(tbl, &exprs, suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let id = col_str(r, 0);
                let (src, src_name) = normalize_selector_raw(&col_str(r, 5));
                let (dst, _) = normalize_selector_raw(&col_str(r, 6));
                let name = {
                    let n = col_str(r, 3);
                    if !n.is_empty() {
                        n
                    } else if let Some(sn) = src_name {
                        sn
                    } else {
                        format!("rule-{}", id.chars().take(8).collect::<String>())
                    }
                };
                let protocol = {
                    let p = col_str(r, 8);
                    if p.is_empty() { "any".to_owned() } else { p }
                };
                Ok(WarpPolicyRule {
                    id,
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    name,
                    action: col_str(r, 4),
                    src,
                    dst,
                    src_posture: col_opt_str(r, 7),
                    protocol,
                    ports: ports_from_raw(&col_str(r, 9)),
                    priority: col_i64(r, 10, 0) as i32,
                    order_index: col_i64(r, 11, 0) as i32,
                    enabled: col_bool(r, 12, true),
                })
            })
        {
            snap.policies = rows.flatten().collect();
        }
    }

    // Policy revisions
    if let Some((tbl, cols)) = pick_table(&conn, &["policy_revisions"]) {
        let suffix = if cols.contains("created_at") {
            "ORDER BY created_at DESC LIMIT 50"
        } else {
            "LIMIT 50"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "version",
                "content_hash",
                "source",
                "created_at",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(PolicyRevision {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    version: col_i64(r, 3, 0),
                    content_hash: col_str(r, 4),
                    source: col_str(r, 5),
                    created_at: col_str(r, 6),
                })
            })
        {
            snap.policy_revisions = rows.flatten().collect();
        }
    }

    // 24. Audit events (`audit_events`, fallback `audit_logs`)
    if let Some((tbl, cols)) = pick_table(&conn, &["audit_events", "audit_logs"]) {
        let seq_col = if cols.contains("sequence_number") {
            "sequence_number"
        } else {
            "sequence"
        };
        let suffix = if cols.contains(seq_col) {
            format!("ORDER BY {} DESC LIMIT 200", quote_ident(seq_col))
        } else {
            "LIMIT 200".to_owned()
        };
        let exprs = vec![
            pick_expr(&cols, &["sequence_number", "sequence"]),
            pick_expr(&cols, &["time"]),
            pick_expr(&cols, &["actor_name"]),
            pick_expr(&cols, &["actor_email"]),
            pick_expr(&cols, &["actor_id", "actor"]),
            pick_expr(&cols, &["actor_ip"]),
            pick_expr(&cols, &["action"]),
            pick_expr(&cols, &["target_type"]),
            pick_expr(&cols, &["target_id"]),
            pick_expr(&cols, &["target_name"]),
            pick_expr(&cols, &["activity_id"]),
            pick_expr(&cols, &["resource"]),
            pick_expr(&cols, &["outcome"]),
            pick_expr(&cols, &["severity_id"]),
            pick_expr(&cols, &["status_id"]),
            pick_expr(&cols, &["message", "detail"]),
            pick_expr(&cols, &["diff_before"]),
            pick_expr(&cols, &["diff_after"]),
            pick_expr(&cols, &["prev_entry_hash"]),
            pick_expr(&cols, &["entry_hash"]),
        ];
        let sql = select_exprs(tbl, &exprs, &suffix);
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                let actor_id = col_str(r, 4);
                let actor = col_opt_str(r, 2)
                    .or_else(|| col_opt_str(r, 3))
                    .unwrap_or_else(|| actor_id.clone());
                let target_type = col_str(r, 7);
                let target_id = col_str(r, 8);
                let target_name = col_opt_str(r, 9);
                let activity_id = col_opt_i64(r, 10);
                let action = col_opt_str(r, 6).unwrap_or_else(|| {
                    if !target_type.is_empty() {
                        match activity_id {
                            Some(aid) => format!("{target_type}.{aid}"),
                            None => target_type.clone(),
                        }
                    } else {
                        "audit".to_owned()
                    }
                });
                let resource = col_opt_str(r, 11)
                    .or(target_name)
                    .unwrap_or_else(|| target_id.clone());
                let severity_id = col_i64(r, 13, 1) as i32;
                let status_id = col_i64(r, 14, 1) as i32;
                let outcome = col_opt_str(r, 12).unwrap_or_else(|| match status_id {
                    1 => "ok".to_owned(),
                    2 => "denied".to_owned(),
                    _ => "error".to_owned(),
                });
                Ok(AuditLogEntry {
                    sequence: col_i64(r, 0, 0).max(0) as u64,
                    time: col_str(r, 1),
                    actor,
                    actor_id,
                    actor_ip: col_opt_str(r, 5),
                    action,
                    resource,
                    target_type,
                    target_id,
                    outcome,
                    severity_id,
                    status_id,
                    detail: col_str(r, 15),
                    diff_before: col_opt_str(r, 16),
                    diff_after: col_opt_str(r, 17),
                    prev_entry_hash: col_str(r, 18),
                    entry_hash: col_str(r, 19),
                })
            })
        {
            snap.audit_logs = rows.flatten().collect();
        }
    }

    // 25. Migrations (`_warp_migrations`, fallback `_sqlx_migrations`, `migrations`, `schema_migrations`)
    for tbl in [
        "_warp_migrations",
        "_sqlx_migrations",
        "migrations",
        "schema_migrations",
    ] {
        if !table_columns(&conn, tbl).is_empty()
            && let Ok(cnt) = conn.query_row(
                &format!("SELECT COUNT(*) FROM {}", quote_ident(tbl)),
                [],
                |r| r.get::<_, i64>(0),
            )
        {
            snap.ops.migrations_applied = cnt.max(0) as u64;
            let min_total = if tbl == "_warp_migrations" { 3 } else { 20 };
            snap.ops.migrations_total = snap.ops.migrations_applied.max(min_total);
            break;
        }
    }

    snap.stats = WarpStats {
        organizations: snap.organizations.len() as u64,
        networks: snap.networks.len() as u64,
        devices_total: snap.devices.len() as u64,
        devices_online: snap.devices.iter().filter(|d| d.agent_connected).count() as u64,
        edges_total: snap.edges.len() as u64,
        edges_healthy: snap.edges.iter().filter(|e| e.status == "healthy").count() as u64,
        relays_total: snap.relays.len() as u64,
        relays_healthy: snap.relays.iter().filter(|r| r.status == "healthy").count() as u64,
        tunnels_total: snap.tunnels.len() as u64,
        tunnels_active: snap.tunnels.iter().filter(|t| t.status == "active").count() as u64,
        enrollment_tokens_active: snap
            .enrollment_tokens
            .iter()
            .filter(|t| t.used_at.is_none())
            .count() as u64,
        policies: snap.policies.len() as u64,
    };

    Ok(snap)
}
