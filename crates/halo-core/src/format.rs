//! Shared formatting helpers and strict input validators for all 7 apps.

use halo_protocol::{LanguageShare, StatusTone};
use std::collections::BTreeMap;

/// Formats a count with thousands commas (e.g. `266615` -> `"266,615"`).
pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Converts a Unix epoch timestamp (seconds or milliseconds) to an ISO-8601 UTC string.
pub fn epoch_to_iso(raw: i64) -> String {
    if raw <= 0 {
        return String::new();
    }
    let secs = if raw > 100_000_000_000 {
        raw / 1000
    } else {
        raw
    };
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Parses an ISO-8601 / SQLite UTC timestamp (`YYYY-MM-DD[T ]HH:MM:SS...`) into Unix seconds.
pub fn parse_iso_to_epoch(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    Some(days * 86_400 + hour * 3600 + min * 60 + sec)
}

/// Formats elapsed duration between two ISO-8601 timestamps (or `"—"` if unavailable).
pub fn format_duration_between(start: Option<&str>, end: Option<&str>) -> String {
    let Some(s) = start.and_then(parse_iso_to_epoch) else {
        return "—".to_owned();
    };
    let Some(e) = end.and_then(parse_iso_to_epoch) else {
        return "—".to_owned();
    };
    format_duration((e - s).max(0) as u64)
}

/// Formats an ISO-8601 timestamp as compact relative age (`just now`, `5m ago`, `2h ago`, `6d ago`).
pub fn format_ago_iso(iso: &str, now_secs: i64) -> String {
    let Some(ts) = parse_iso_to_epoch(iso) else {
        return if iso.len() >= 16 {
            iso[..16].replace('T', " ")
        } else if !iso.is_empty() {
            iso.to_owned()
        } else {
            "—".to_owned()
        };
    };
    if now_secs <= 0 {
        return iso[..iso.len().min(16)].replace('T', " ");
    }
    let ago = (now_secs - ts).max(0) as u64;
    if ago >= 86_400 {
        format!("{}d ago", ago / 86_400)
    } else if ago >= 3600 {
        format!("{}h ago", ago / 3600)
    } else if ago >= 60 {
        format!("{}m ago", ago / 60)
    } else {
        "just now".to_owned()
    }
}

/// Formats a byte count using binary IEC units (`B`, `KiB`, `MiB`, `GiB`, `TiB`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else if val >= 10.0 {
        format!("{val:.1} {}", UNITS[idx])
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

/// Formats a duration in seconds as a compact human-readable span.
pub fn format_duration(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        let m = secs / 60;
        let s = secs % 60;
        if s == 0 {
            format!("{m}m")
        } else {
            format!("{m}m {s}s")
        }
    } else if secs < 86400 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    } else {
        let d = secs / 86400;
        let h = (secs % 86400) / 3600;
        if h == 0 {
            format!("{d}d")
        } else {
            format!("{d}d {h}h")
        }
    }
}

/// Formats relative time from unix timestamps in seconds.
pub fn format_relative_time(ts: Option<i64>, now: i64) -> String {
    let Some(t) = ts.filter(|v| *v != 0) else {
        return "never".to_owned();
    };
    let delta = now - t;
    let future = delta < 0;
    let d = delta.unsigned_abs();
    let text = if d >= 86400 {
        format!("{} d", d / 86400)
    } else if d >= 3600 {
        format!("{} h", d / 3600)
    } else if d >= 60 {
        format!("{} min", d / 60)
    } else {
        format!("{d} s")
    };
    if future {
        format!("in {text}")
    } else {
        format!("{text} ago")
    }
}

/// Maps a `[0.0, 1.0]` utilization ratio to percentage and status tone.
pub fn bar_state(ratio: f64) -> (u8, StatusTone) {
    let clamped = ratio.clamp(0.0, 1.0);
    let pct = (clamped * 100.0).round() as u8;
    let tone = if clamped >= 0.90 {
        StatusTone::Fail
    } else if clamped >= 0.80 {
        StatusTone::Warn
    } else {
        StatusTone::Ok
    };
    (pct, tone)
}

/// Parses TTL strings such as `30m`, `12h`, `7d`, `1y` into seconds.
pub fn parse_ttl(raw: &str) -> Result<u64, String> {
    let s = raw.trim();
    if s.len() < 2 {
        return Err("TTL must include a number and unit (s, m, h, d, y)".to_owned());
    }
    let (num_str, unit) = s.split_at(s.len() - 1);
    let num: u64 = num_str
        .parse()
        .map_err(|_| "TTL prefix must be a positive integer".to_owned())?;
    if num == 0 {
        return Err("TTL must be greater than zero".to_owned());
    }
    let mult = match unit {
        "s" | "S" => 1u64,
        "m" | "M" => 60,
        "h" | "H" => 3600,
        "d" | "D" => 86400,
        "w" | "W" => 7 * 86400,
        "y" | "Y" => 365 * 86400,
        _ => return Err(format!("unsupported TTL unit: {unit}")),
    };
    num.checked_mul(mult)
        .ok_or_else(|| "TTL overflows u64".to_owned())
}

/// Parses human quota strings (`10GiB`, `500M`, `1T`, `4096`) into bytes.
pub fn parse_quota_bytes(raw: &str) -> Result<u64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("quota cannot be empty".to_owned());
    }
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num_str, unit) = s.split_at(split);
    if num_str.is_empty() || num_str.len() > 7 {
        return Err("quota number must be 1..7 digits".to_owned());
    }
    let n: u64 = num_str
        .parse()
        .map_err(|_| "invalid quota integer".to_owned())?;
    if n == 0 {
        return Err("quota must be greater than zero".to_owned());
    }
    let mult: u64 = match unit.to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kib" => 1024,
        "m" | "mib" => 1024 * 1024,
        "g" | "gib" => 1024 * 1024 * 1024,
        "t" | "tib" => 1024 * 1024 * 1024 * 1024,
        other => return Err(format!("invalid quota unit: {other}")),
    };
    n.checked_mul(mult)
        .ok_or_else(|| "quota exceeds u64".to_owned())
}

pub fn validate_slug(raw: &str) -> bool {
    let s = raw.trim();
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn validate_target_name(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || b.len() > 31 {
        return false;
    }
    (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn validate_keep(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split(' ').collect();
    if parts.is_empty() || parts.len() > 6 {
        return false;
    }
    parts.into_iter().all(|part| {
        if part.len() < 2 || part.len() > 5 {
            return false;
        }
        let (num, unit) = part.split_at(part.len() - 1);
        num.bytes().all(|b| b.is_ascii_digit()) && matches!(unit, "h" | "d" | "w" | "m" | "y")
    })
}

pub fn validate_host(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || b.len() > 253 {
        return false;
    }
    b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
}

pub fn validate_user(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || b.len() > 32 {
        return false;
    }
    (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

fn valid_repo_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_repo_path(s: &str, allow_empty: bool) -> bool {
    (allow_empty || !s.is_empty())
        && s.len() <= 200
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
}

fn valid_host_port(host_port: &str) -> bool {
    match host_port.split_once(':') {
        Some((h, p)) => {
            valid_repo_ident(h)
                && (1..=5).contains(&p.len())
                && p.bytes().all(|b| b.is_ascii_digit())
        }
        None => valid_repo_ident(host_port),
    }
}

pub fn validate_repository(raw: &str) -> bool {
    if raw.contains("..") {
        return false;
    }
    if let Some(rest) = raw.strip_prefix("rclone:") {
        let Some((remote, path)) = rest.split_once(':') else {
            return false;
        };
        valid_repo_ident(remote) && valid_repo_path(path, true)
    } else if let Some(rest) = raw
        .strip_prefix("s3:https://")
        .or_else(|| raw.strip_prefix("rest:https://"))
    {
        let Some((host_port, path)) = rest.split_once('/') else {
            return false;
        };
        valid_host_port(host_port) && valid_repo_path(path, false)
    } else if let Some(rest) = raw.strip_prefix("sftp:") {
        let Some((user_host, path)) = rest.split_once(':') else {
            return false;
        };
        let Some((user, host)) = user_host.split_once('@') else {
            return false;
        };
        validate_user(user) && valid_repo_ident(host) && valid_repo_path(path, false)
    } else if let Some(rest) = raw.strip_prefix("b2:") {
        match rest.split_once(':') {
            Some((bucket, path)) => valid_repo_ident(bucket) && valid_repo_path(path, true),
            None => valid_repo_ident(rest),
        }
    } else if let Some(rest) = raw
        .strip_prefix("gs:")
        .or_else(|| raw.strip_prefix("azure:"))
    {
        let Some((bucket, path)) = rest.split_once(":/") else {
            return false;
        };
        valid_repo_ident(bucket) && valid_repo_path(path, true)
    } else {
        false
    }
}

pub fn validate_bucket(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() < 3 || b.len() > 63 || raw.contains("..") {
        return false;
    }
    let is_alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    is_alnum(b[0])
        && is_alnum(b[b.len() - 1])
        && b.iter().all(|c| is_alnum(*c) || matches!(c, b'.' | b'-'))
}

pub fn validate_s3_key(key: &str) -> bool {
    if key.is_empty() || key.len() > 1024 || key.starts_with('/') || key.contains('\0') {
        return false;
    }
    !key.split('/').any(|seg| seg == "..")
}

pub fn validate_s3_prefix(prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    if prefix.len() > 1024 || prefix.starts_with('/') || prefix.contains('\0') {
        return false;
    }
    !prefix.split('/').any(|seg| seg == "..")
}

pub fn validate_cache_name(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.is_empty() || b.len() > 50 {
        return false;
    }
    (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub fn validate_pin_name(raw: &str) -> bool {
    let b = raw.as_bytes();
    !b.is_empty()
        && b.len() <= 100
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'-'))
}

pub fn validate_store_path(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("/nix/store/") else {
        return false;
    };
    let Some((hash, name)) = rest.split_once('-') else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && !name.is_empty()
        && !name.contains("..")
        && name.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'?' | b'=' | b'-')
        })
}

pub fn split_store_path(store_path: &str) -> (String, String) {
    let base = store_path.strip_prefix("/nix/store/").unwrap_or(store_path);
    match base.split_once('-') {
        Some((hash, name)) => (hash.to_owned(), name.to_owned()),
        None => (base.chars().take(12).collect::<String>(), base.to_owned()),
    }
}

pub fn validate_segment(seg: &str) -> bool {
    if seg.is_empty()
        || seg.len() > 100
        || seg == "."
        || seg == ".."
        || seg == "-"
        || seg.to_ascii_lowercase().ends_with(".git")
    {
        return false;
    }
    seg.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn normalize_namespace(raw: &str) -> String {
    raw.trim()
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn validate_namespace_path(raw: &str) -> bool {
    let norm = normalize_namespace(raw);
    if norm.is_empty() {
        return false;
    }
    let segs: Vec<&str> = norm.split('/').collect();
    segs.len() <= 16 && segs.into_iter().all(validate_segment)
}

pub fn validate_cidr_v4(raw: &str) -> bool {
    let Some((ip, mask)) = raw.trim().split_once('/') else {
        return false;
    };
    let octets: Vec<&str> = ip.split('.').collect();
    if octets.len() != 4 {
        return false;
    }
    let ip_ok = octets.into_iter().all(|o| o.parse::<u8>().is_ok());
    let mask_ok = mask.parse::<u8>().is_ok_and(|m| m <= 32);
    ip_ok && mask_ok
}

pub fn validate_ssh_pubkey(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 2 {
        return false;
    }
    let valid_prefix = matches!(
        parts[0],
        "ssh-ed25519"
            | "sk-ssh-ed25519@openssh.com"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
            | "sk-ecdsa-sha2-nistp256@openssh.com"
            | "ssh-rsa"
    );
    valid_prefix
        && parts[1].len() >= 20
        && parts[1]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

pub fn parse_repo_name_from_url(url: &str) -> Option<String> {
    let cleaned = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let after_host = if let Some((_, rest)) = cleaned.split_once("://") {
        rest.split_once('/').map(|(_, p)| p)?
    } else if let Some((_, path)) = cleaned.split_once(':') {
        path
    } else {
        return None;
    };
    let parts: Vec<&str> = after_host.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        Some(parts.join("/"))
    } else {
        None
    }
}

/// Computes normalized percentage language shares from raw byte counts.
pub fn compute_language_shares(langs: &BTreeMap<String, u64>) -> Vec<LanguageShare> {
    let total: u64 = langs.values().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut shares: Vec<LanguageShare> = langs
        .iter()
        .filter(|(_, bytes)| **bytes > 0)
        .map(|(name, bytes)| LanguageShare {
            name: name.clone(),
            bytes: *bytes,
            percent: ((*bytes as f64 / total as f64) * 1000.0).round() / 10.0,
            color: language_color(name).to_owned(),
        })
        .collect();
    shares.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    shares
}

pub fn language_color(lang: &str) -> &'static str {
    match lang.to_ascii_lowercase().as_str() {
        "rust" => "#dea584",
        "nix" => "#7e7eff",
        "typescript" => "#3178c6",
        "javascript" => "#f1e05a",
        "lua" => "#000080",
        "shell" | "bash" => "#89e051",
        "python" => "#3572a5",
        "go" => "#00add8",
        "c" => "#555555",
        "c++" | "cpp" => "#f34b7d",
        "toml" => "#9c4221",
        "css" => "#563d7c",
        "html" => "#e34c26",
        "markdown" => "#083fa1",
        _ => "#6b7280",
    }
}

/// Strips ANSI CSI escape sequences for plain-text search/filtering while preserving text.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}
