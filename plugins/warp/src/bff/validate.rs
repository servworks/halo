//! Strict CLI input validators preventing argument injection on `warp` invocations.

use crate::protocol::is_valid_ipv4_cidr;
use halo_plugin::bff::{BffError, BffResult};
use std::net::IpAddr;

pub fn assert_id(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val.to_owned())
}

pub fn assert_org_slug(raw: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 48
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-');
    if !ok {
        return Err(BffError::bad_request("Invalid organization slug"));
    }
    Ok(val)
}

pub fn assert_net_name(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 48
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'));
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val)
}

pub fn assert_tag(raw: &str, label: &str) -> BffResult<String> {
    let stripped = raw.trim().to_ascii_lowercase();
    let val = stripped.strip_prefix("tag:").unwrap_or(&stripped);
    assert_net_name(val, label)
}

pub fn assert_edge_name(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    let b = val.as_bytes();
    let is_alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let ok = !b.is_empty()
        && b.len() <= 64
        && is_alnum(b[0])
        && is_alnum(b[b.len() - 1])
        && b.iter().all(|c| is_alnum(*c) || *c == b'-');
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val)
}

pub fn assert_domain(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    let parts: Vec<&str> = val.split('.').collect();
    if parts.len() < 2 || val.len() > 253 {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    let is_alnum = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let ok = parts.into_iter().all(|p| {
        let b = p.as_bytes();
        !b.is_empty()
            && b.len() <= 63
            && is_alnum(b[0])
            && is_alnum(b[b.len() - 1])
            && b.iter().all(|c| is_alnum(*c) || *c == b'-')
    });
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val)
}

pub fn assert_host(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 253
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val)
}

pub fn assert_label_key(raw: &str) -> BffResult<String> {
    let val = raw.trim();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    if !ok {
        return Err(BffError::bad_request("Invalid label key"));
    }
    Ok(val.to_owned())
}

pub fn assert_selector(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim();
    if val == "*" {
        return Ok("*".to_owned());
    }
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'/' | b'-'));
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val.to_owned())
}

pub fn assert_ports(raw: &str) -> BffResult<String> {
    let val = raw.trim();
    if val == "*" {
        return Ok("*".to_owned());
    }
    if val.is_empty() || val.len() > 128 {
        return Err(BffError::bad_request("Invalid ports"));
    }
    for part in val.split(',') {
        let p = part.trim();
        if let Some((a, b)) = p.split_once('-') {
            if a.parse::<u16>().is_err() || b.parse::<u16>().is_err() {
                return Err(BffError::bad_request("Invalid ports"));
            }
        } else if p.parse::<u16>().is_err() {
            return Err(BffError::bad_request("Invalid ports"));
        }
    }
    Ok(val.to_owned())
}

pub fn assert_token(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim();
    let b = val.as_bytes();
    let ok = !b.is_empty()
        && b.len() <= 128
        && b[0].is_ascii_alphanumeric()
        && b.iter().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'@' | b'*' | b'-')
        });
    if !ok {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val.to_owned())
}

pub fn assert_safe_text(raw: &str, label: &str, allow_empty: bool) -> BffResult<String> {
    let val = raw.trim();
    if val.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(BffError::bad_request(format!("Missing {label}")))
        };
    }
    if val.starts_with('-') || val.len() > 512 || val.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val.to_owned())
}

pub fn assert_cidr(raw: &str) -> BffResult<String> {
    let val = raw.trim();
    if !is_valid_ipv4_cidr(val) {
        return Err(BffError::bad_request(
            "Invalid IPv4 CIDR (expected e.g. 10.70.0.0/24)",
        ));
    }
    Ok(val.to_owned())
}

pub fn assert_ip(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim();
    if val.parse::<IpAddr>().is_err() {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val.to_owned())
}

pub fn assert_https_url(raw: &str, label: &str) -> BffResult<String> {
    let val = raw.trim();
    if !val.starts_with("https://")
        || val.len() <= 8
        || val.len() > 512
        || val.bytes().any(|b| b <= 0x20 || b == 0x7f)
    {
        return Err(BffError::bad_request(format!(
            "Invalid {label} (must be https://)"
        )));
    }
    Ok(val.to_owned())
}

pub fn assert_duration(raw: &str) -> BffResult<String> {
    let val = raw.trim().to_ascii_lowercase();
    if val.len() < 2 || val.len() > 7 {
        return Err(BffError::bad_request("Invalid expiry duration"));
    }
    let (num, unit) = val.split_at(val.len() - 1);
    if !num.bytes().all(|b| b.is_ascii_digit()) || !matches!(unit, "m" | "h" | "d") {
        return Err(BffError::bad_request("Invalid expiry duration"));
    }
    Ok(val)
}

pub fn assert_range<T: PartialOrd + Copy>(val: T, min: T, max: T, label: &str) -> BffResult<T> {
    if val < min || val > max {
        return Err(BffError::bad_request(format!("Invalid {label}")));
    }
    Ok(val)
}
