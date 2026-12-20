//! Shared formatting, sparkline, sorting, and classification helpers for `info` views.

use crate::protocol::{CertEntry, HistoryRow, StatusProblem};
use dioxus::prelude::*;
use halo_core::format::format_bytes;
use halo_plugin::kit::SparkPoint;
use halo_protocol::StatusTone;

const SEG_COLORS: [&str; 8] = [
    "var(--chart-1)",
    "var(--chart-2)",
    "var(--chart-3)",
    "var(--chart-4)",
    "var(--chart-5)",
    "var(--chart-6)",
    "var(--chart-7)",
    "var(--chart-8)",
];

pub fn segment_color(idx: usize) -> &'static str {
    SEG_COLORS[idx % SEG_COLORS.len()]
}

pub fn usec_to_sec(v: Option<i64>) -> Option<i64> {
    v.filter(|&n| n > 0)
        .map(|n| if n > 10_000_000_000 { n / 1_000_000 } else { n })
}

pub fn unescape_unit(raw: &str) -> String {
    raw.replace("\\x2d", "-")
        .trim_end_matches(".service")
        .trim_end_matches(".timer")
        .to_owned()
}

pub fn fmt_abs_ts(ts: i64) -> String {
    if ts <= 0 {
        return "—".to_owned();
    }
    let days_since = ts.div_euclid(86400);
    let secs_of_day = ts.rem_euclid(86400);
    let h = secs_of_day / 3600;
    let m = (secs_of_day % 3600) / 60;
    let z = days_since + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

pub fn fmt_delta(cur: u64, prev: Option<u64>) -> String {
    let Some(p) = prev else {
        return "—".to_owned();
    };
    if cur >= p {
        format!("+{}", format_bytes(cur - p))
    } else {
        format!("-{}", format_bytes(p - cur))
    }
}

/// Builds interactive `SparkPoint` data from pre-filtered history rows.
pub fn build_spark_points(
    rows: &[&HistoryRow],
    extract: impl Fn(&HistoryRow) -> Option<u64>,
) -> Vec<SparkPoint> {
    rows.iter()
        .filter_map(|r| {
            let v = extract(r)?;
            let label = r.at.map(fmt_abs_ts).unwrap_or_else(|| "—".to_owned());
            Some(SparkPoint {
                label,
                value: v as f64,
                display: format_bytes(v),
            })
        })
        .collect()
}

pub fn first_window_value(
    rows: &[&HistoryRow],
    extract: impl Fn(&HistoryRow) -> Option<u64>,
) -> Option<u64> {
    rows.iter().find_map(|r| extract(r))
}

pub fn host_tone(problems: &[StatusProblem], host: &str) -> StatusTone {
    let mut worst = StatusTone::Ok;
    for p in problems {
        if p.host == host {
            match p.state {
                StatusTone::Fail => return StatusTone::Fail,
                StatusTone::Warn => worst = StatusTone::Warn,
                _ => {}
            }
        }
    }
    worst
}

pub fn topic_tone(
    problems: &[StatusProblem],
    topic: &str,
    host: Option<&str>,
) -> (usize, StatusTone) {
    let mut cnt = 0usize;
    let mut worst = StatusTone::Ok;
    for p in problems {
        if p.topic == topic && host.is_none_or(|h| p.host == h) {
            cnt += 1;
            if p.state == StatusTone::Fail {
                worst = StatusTone::Fail;
            } else if p.state == StatusTone::Warn && worst != StatusTone::Fail {
                worst = StatusTone::Warn;
            }
        }
    }
    (cnt, worst)
}

pub fn latency_tone(ms: u64) -> StatusTone {
    if ms < 100 {
        StatusTone::Ok
    } else if ms < 500 {
        StatusTone::Warn
    } else {
        StatusTone::Fail
    }
}

pub fn cert_status(cert: &CertEntry, now: i64) -> (StatusTone, String) {
    let http_bad = cert.code.is_some_and(|c| !(200..500).contains(&c));
    let expired = cert.until.is_some_and(|u| u <= now);
    let expiring_soon = match (cert.from, cert.until) {
        (Some(f), Some(u)) if u > f => {
            let total = (u - f) as f64;
            let rem = (u - now) as f64;
            rem / total < 0.25
        }
        (_, Some(u)) => u - now < 14 * 86_400,
        _ => false,
    };
    if http_bad {
        (StatusTone::Fail, format!("HTTP {}", cert.code.unwrap_or(0)))
    } else if cert.until.is_none() {
        (StatusTone::Fail, "no cert".to_owned())
    } else if expired {
        (StatusTone::Fail, "expired".to_owned())
    } else if expiring_soon {
        (StatusTone::Warn, "renewing soon".to_owned())
    } else {
        (StatusTone::Ok, "ok".to_owned())
    }
}

pub fn toggle_sort(
    active_col: &mut Signal<String>,
    descending: &mut Signal<bool>,
    col: String,
    default_desc: bool,
) {
    if active_col() == col {
        descending.set(!descending());
    } else {
        active_col.set(col);
        descending.set(default_desc);
    }
}
