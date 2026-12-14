//! Read-only SQLite snapshot reader with schema-resilient column introspection.

use crate::protocol::{
    AuditLogEntry, FileTransfer, HostnameRoute, InternalCa, NodeGroup, PostureDefinition,
    PostureEvaluation, SshPolicy, SshSession, SubnetRoute, TagDefinition, TunnelRoutingRule,
    WarpApiKey, WarpAuthToken, WarpDevice, WarpDomain, WarpEdge, WarpEnrollmentToken, WarpNetwork,
    WarpOrg, WarpPolicyRule, WarpRelay, WarpRole, WarpServe, WarpSnapshot, WarpStats, WarpTunnel,
    WarpUser,
};
use rusqlite::{Connection, OpenFlags, Row};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info({table})");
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

fn select_sql(table: &str, cols: &HashSet<String>, desired: &[&str], suffix: &str) -> String {
    let exprs: Vec<&str> = desired
        .iter()
        .map(|c| if cols.contains(*c) { *c } else { "NULL" })
        .collect();
    if suffix.is_empty() {
        format!("SELECT {} FROM {table}", exprs.join(", "))
    } else {
        format!("SELECT {} FROM {table} {suffix}", exprs.join(", "))
    }
}

fn col_str(r: &Row<'_>, idx: usize) -> String {
    r.get::<_, Option<String>>(idx)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn col_opt_str(r: &Row<'_>, idx: usize) -> Option<String> {
    r.get::<_, Option<String>>(idx)
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

fn col_bool(r: &Row<'_>, idx: usize, default: bool) -> bool {
    if let Ok(Some(v)) = r.get::<_, Option<i64>>(idx) {
        return v != 0;
    }
    if let Ok(Some(s)) = r.get::<_, Option<String>>(idx) {
        return matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
    }
    default
}

fn col_i64(r: &Row<'_>, idx: usize, default: i64) -> i64 {
    r.get::<_, Option<i64>>(idx)
        .ok()
        .flatten()
        .unwrap_or(default)
}

fn col_opt_f64(r: &Row<'_>, idx: usize) -> Option<f64> {
    r.get::<_, Option<f64>>(idx).ok().flatten()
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

/// Reads a consistent read-only snapshot from Warp's SQLite database when co-located.
pub fn read_warp_sqlite_snapshot(path: &Path) -> anyhow::Result<WarpSnapshot> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let mut snap = WarpSnapshot::default();

    if let Some((tbl, cols)) = pick_table(&conn, &["organizations"]) {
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
                        "deny".to_owned()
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
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["devices"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "endpoint_id",
                "organization_id",
                "name",
                "device_type",
                "tenant_ipv6",
                "public_ip",
                "agent_connected",
                "last_seen",
                "network_id",
                "assigned_ip",
                "membership_status",
                "tags",
                "labels",
                "os",
                "latency_ms",
                "path",
                "exit_node",
                "inactivity_ttl",
                "send_consent",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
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
                    os: col_opt_str(r, 13),
                    latency_ms: col_opt_f64(r, 14),
                    path: col_opt_str(r, 15),
                    exit_node: col_bool(r, 16, false),
                    inactivity_ttl: col_opt_str(r, 17),
                    send_consent: col_opt_str(r, 18),
                })
            })
        {
            snap.devices = rows.flatten().collect();
        }
    }

    // Enrich devices from network_memberships when schema stores memberships separately.
    if let Some((tbl, cols)) = pick_table(
        &conn,
        &["network_memberships", "device_memberships", "memberships"],
    ) {
        let status_col = if cols.contains("membership_status") {
            "membership_status"
        } else {
            "status"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &["endpoint_id", "network_id", "assigned_ip", status_col],
            "",
        );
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
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpEdge {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    kind: col_str(r, 3),
                    region: col_str(r, 4),
                    domain: col_str(r, 5),
                    public_ip: col_opt_str(r, 6),
                    capacity_limit: col_i64(r, 7, 0) as u32,
                    active_tunnels: col_i64(r, 8, 0) as u32,
                    status: col_str(r, 9),
                    last_heartbeat_at: col_opt_str(r, 10),
                    created_at: col_str(r, 11),
                })
            })
        {
            snap.edges = rows.flatten().collect();
        }
    }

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
                    local_port: col_i64(r, 5, 0) as u16,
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

    if let Some((tbl, cols)) = pick_table(&conn, &["tunnel_routing_rules", "tunnel_rules"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "tunnel_id",
                "kind",
                "match_pattern",
                "target_port",
                "strip_prefix",
                "priority",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(TunnelRoutingRule {
                    id: col_str(r, 0),
                    tunnel_id: col_str(r, 1),
                    kind: col_str(r, 2),
                    match_pattern: col_str(r, 3),
                    target_port: col_i64(r, 4, 0) as u16,
                    strip_prefix: col_bool(r, 5, false),
                    priority: col_i64(r, 6, 100) as i32,
                    enabled: col_bool(r, 7, true),
                })
            })
        {
            snap.tunnel_rules = rows.flatten().collect();
        }
    }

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
                    local_port: col_i64(r, 4, 0) as u16,
                    protocol: col_str(r, 5),
                    internal_hostname: col_str(r, 6),
                    access_mode: col_str(r, 7),
                    allowed_tags: parse_str_list(col_opt_str(r, 8)),
                    status: col_str(r, 9),
                    active_sessions: col_i64(r, 10, 0) as u32,
                    created_at: col_str(r, 11),
                })
            })
        {
            snap.serves = rows.flatten().collect();
        }
    }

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
                "target_ip",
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
                    target_ip: col_str(r, 4),
                    enabled: col_bool(r, 5, true),
                })
            })
        {
            snap.hostname_routes = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["domains"]) {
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

    if let Some((tbl, cols)) = pick_table(&conn, &["internal_cas"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "common_name",
                "fingerprint",
                "status",
                "not_after",
                "issued_certs",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(InternalCa {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    common_name: col_str(r, 2),
                    fingerprint: col_str(r, 3),
                    status: col_str(r, 4),
                    not_after: col_str(r, 5),
                    issued_certs: col_i64(r, 6, 0) as u64,
                    created_at: col_str(r, 7),
                })
            })
        {
            snap.internal_cas = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["ssh_sessions"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "source_endpoint_id",
                "target_endpoint_id",
                "target_user",
                "status",
                "recorded",
                "started_at",
                "ended_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(SshSession {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    source_endpoint_id: col_str(r, 2),
                    target_endpoint_id: col_str(r, 3),
                    target_user: col_str(r, 4),
                    status: col_str(r, 5),
                    recorded: col_bool(r, 6, false),
                    started_at: col_str(r, 7),
                    ended_at: col_opt_str(r, 8),
                })
            })
        {
            snap.ssh_sessions = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["ssh_policies"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "name",
                "src",
                "dst",
                "allowed_users",
                "record_session",
                "action",
                "priority",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(SshPolicy {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    name: col_str(r, 3),
                    src: col_str(r, 4),
                    dst: col_str(r, 5),
                    allowed_users: parse_str_list(col_opt_str(r, 6)),
                    record_session: col_bool(r, 7, false),
                    action: col_str(r, 8),
                    priority: col_i64(r, 9, 100) as i32,
                })
            })
        {
            snap.ssh_policies = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["file_transfers", "transfers"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "sender_endpoint_id",
                "receiver_endpoint_id",
                "filename",
                "size_bytes",
                "status",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(FileTransfer {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    sender_endpoint_id: col_str(r, 2),
                    receiver_endpoint_id: col_str(r, 3),
                    filename: col_str(r, 4),
                    size_bytes: col_i64(r, 5, 0) as u64,
                    status: col_str(r, 6),
                    created_at: col_str(r, 7),
                })
            })
        {
            snap.transfers = rows.flatten().collect();
        }
    }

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
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(TagDefinition {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    description: col_str(r, 3),
                    auto_approve: col_bool(r, 4, false),
                    created_at: col_str(r, 5),
                })
            })
        {
            snap.tags = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["node_groups"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "description",
                "endpoint_ids",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(NodeGroup {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    name: col_str(r, 2),
                    description: col_str(r, 3),
                    endpoint_ids: parse_str_list(col_opt_str(r, 4)),
                })
            })
        {
            snap.node_groups = rows.flatten().collect();
        }
    }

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
                "enforcement",
                "remediation",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(PostureDefinition {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    name: col_str(r, 3),
                    expression: col_str(r, 4),
                    enforcement: col_str(r, 5),
                    remediation: col_str(r, 6),
                    enabled: col_bool(r, 7, true),
                })
            })
        {
            snap.posture_definitions = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["posture_evaluations"]) {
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
                    score: col_i64(r, 1, 0) as u32,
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

    if let Some((tbl, cols)) = pick_table(&conn, &["users"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "name",
                "email",
                "role",
                "status",
                "last_active_at",
                "created_at",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpUser {
                    id: col_str(r, 0),
                    name: col_str(r, 1),
                    email: col_str(r, 2),
                    role: col_str(r, 3),
                    status: col_str(r, 4),
                    last_active_at: col_opt_str(r, 5),
                    created_at: col_str(r, 6),
                })
            })
        {
            snap.users = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["roles"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &["id", "organization_id", "name", "position", "permissions"],
            "",
        );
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

    if let Some((tbl, cols)) = pick_table(&conn, &["api_keys"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "name",
                "prefix",
                "scopes",
                "expires_at",
                "revoked_at",
                "created_at",
            ],
            "",
        );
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

    if let Some((tbl, cols)) = pick_table(&conn, &["auth_tokens"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "subject",
                "name",
                "alg",
                "scopes",
                "created_at",
                "expires_at",
                "revoked",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpAuthToken {
                    id: col_str(r, 0),
                    subject: col_str(r, 1),
                    name: col_str(r, 2),
                    alg: col_str(r, 3),
                    scopes: parse_str_list(col_opt_str(r, 4)),
                    created_at: col_str(r, 5),
                    expires_at: col_opt_str(r, 6),
                    revoked: col_bool(r, 7, false),
                })
            })
        {
            snap.auth_tokens = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["policies", "policy_rules"]) {
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "id",
                "organization_id",
                "network_id",
                "name",
                "action",
                "src",
                "dst",
                "protocol",
                "ports",
                "priority",
                "enabled",
            ],
            "",
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(WarpPolicyRule {
                    id: col_str(r, 0),
                    organization_id: col_str(r, 1),
                    network_id: col_opt_str(r, 2),
                    name: col_str(r, 3),
                    action: col_str(r, 4),
                    src: col_str(r, 5),
                    dst: col_str(r, 6),
                    protocol: col_str(r, 7),
                    ports: col_str(r, 8),
                    priority: col_i64(r, 9, 0) as i32,
                    enabled: col_bool(r, 10, true),
                })
            })
        {
            snap.policies = rows.flatten().collect();
        }
    }

    if let Some((tbl, cols)) = pick_table(&conn, &["audit_logs"]) {
        let suffix = if cols.contains("sequence") {
            "ORDER BY sequence DESC LIMIT 100"
        } else {
            "LIMIT 100"
        };
        let sql = select_sql(
            tbl,
            &cols,
            &[
                "sequence", "time", "actor", "action", "resource", "outcome", "detail",
            ],
            suffix,
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok(AuditLogEntry {
                    sequence: col_i64(r, 0, 0) as u64,
                    time: col_str(r, 1),
                    actor: col_str(r, 2),
                    action: col_str(r, 3),
                    resource: col_str(r, 4),
                    outcome: col_str(r, 5),
                    detail: col_str(r, 6),
                })
            })
        {
            snap.audit_logs = rows.flatten().collect();
        }
    }

    for tbl in ["_sqlx_migrations", "migrations", "schema_migrations"] {
        if !table_columns(&conn, tbl).is_empty()
            && let Ok(cnt) = conn.query_row(&format!("SELECT COUNT(*) FROM {tbl}"), [], |r| {
                r.get::<_, i64>(0)
            })
        {
            snap.ops.migrations_applied = cnt.max(0) as u64;
            snap.ops.migrations_total = snap.ops.migrations_applied.max(20);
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
