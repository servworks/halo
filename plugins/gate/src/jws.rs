//! Client-side compact JWS decoder for Post-Quantum (`ML-DSA-65`) and HMAC (`HS512`) tokens.

use serde::{Deserialize, Serialize};

pub const SERVWORKS_CLAIMS_KEY: &str = "https://jwt.servworks.dev/v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedJws {
    pub header: serde_json::Value,
    pub payload: serde_json::Value,
    pub alg: String,
    pub typ: Option<String>,
    pub kid: Option<String>,
    pub iss: Option<String>,
    pub sub: Option<String>,
    pub audiences: Vec<String>,
    pub jti: Option<String>,
    pub iat: Option<i64>,
    pub nbf: Option<i64>,
    pub exp: Option<i64>,
    pub servworks_claims: Option<serde_json::Value>,
    pub sig_len_bytes: usize,
}

/// Decodes a base64url string (with or without padding) into raw bytes.
pub fn decode_base64url(input: &str) -> Result<Vec<u8>, String> {
    let s = input.trim().trim_end_matches('=');
    let bytes = s.as_bytes();
    if bytes.len() % 4 == 1 {
        return Err("invalid base64url length".to_owned());
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for &b in bytes {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return Err(format!("invalid base64url byte: 0x{b:02x}")),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

/// Decodes a compact `header.payload.signature` JWS locally without signature verification.
pub fn decode_compact_jws(raw: &str) -> Result<DecodedJws, String> {
    let trimmed = raw
        .trim()
        .strip_prefix("Bearer ")
        .or_else(|| raw.trim().strip_prefix("bearer "))
        .unwrap_or(raw.trim())
        .trim();

    let mut parts = trimmed.split('.');
    let header_b64 = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing JWS header segment".to_owned())?;
    let payload_b64 = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing JWS payload segment".to_owned())?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| "missing JWS signature segment".to_owned())?;
    if parts.next().is_some() {
        return Err("compact JWS must have exactly 3 dot-separated segments".to_owned());
    }

    let header_bytes =
        decode_base64url(header_b64).map_err(|e| format!("invalid JWS header base64url: {e}"))?;
    let payload_bytes =
        decode_base64url(payload_b64).map_err(|e| format!("invalid JWS payload base64url: {e}"))?;
    let sig_bytes = if sig_b64.is_empty() {
        Vec::new()
    } else {
        decode_base64url(sig_b64).map_err(|e| format!("invalid JWS signature base64url: {e}"))?
    };

    let header: serde_json::Value = serde_json::from_slice(&header_bytes)
        .map_err(|e| format!("invalid JWS header JSON: {e}"))?;
    let payload: serde_json::Value = serde_json::from_slice(&payload_bytes)
        .map_err(|e| format!("invalid JWS payload JSON: {e}"))?;

    if !header.is_object() {
        return Err("JWS header must be a JSON object".to_owned());
    }
    if !payload.is_object() {
        return Err("JWS payload must be a JSON object".to_owned());
    }

    let alg = header
        .get("alg")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let typ = header
        .get("typ")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let kid = header
        .get("kid")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let iss = payload
        .get("iss")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let sub = payload
        .get("sub")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let jti = payload
        .get("jti")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let iat = payload.get("iat").and_then(serde_json::Value::as_i64);
    let nbf = payload.get("nbf").and_then(serde_json::Value::as_i64);
    let exp = payload.get("exp").and_then(serde_json::Value::as_i64);

    let audiences = match payload.get("aud") {
        Some(serde_json::Value::String(s)) => vec![s.clone()],
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };

    let servworks_claims = payload.get(SERVWORKS_CLAIMS_KEY).cloned();

    Ok(DecodedJws {
        header,
        payload,
        alg,
        typ,
        kid,
        iss,
        sub,
        audiences,
        jti,
        iat,
        nbf,
        exp,
        servworks_claims,
        sig_len_bytes: sig_bytes.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_b64url(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        let mut i = 0;
        while i + 3 <= input.len() {
            let n = (u32::from(input[i]) << 16)
                | (u32::from(input[i + 1]) << 8)
                | u32::from(input[i + 2]);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
            out.push(TABLE[(n & 63) as usize] as char);
            i += 3;
        }
        let rem = input.len() - i;
        if rem == 1 {
            let n = u32::from(input[i]) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
        } else if rem == 2 {
            let n = (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        out
    }

    #[test]
    fn decodes_mldsa65_jws_with_servworks_claims() {
        let hdr = serde_json::json!({
            "alg": "ML-DSA-65",
            "typ": "JWT",
            "kid": "pq-kid-01"
        });
        let pay = serde_json::json!({
            "iss": "https://gate.bresilla.com",
            "sub": "alice",
            "aud": ["gate", "silo", "bank"],
            "jti": "jti-123",
            "iat": 1_700_000_000,
            "nbf": 1_700_000_000,
            "exp": 1_700_003_600,
            "https://jwt.servworks.dev/v1": {
                "admin": true,
                "silo": { "create_bucket": true }
            }
        });
        let token = format!(
            "Bearer {}.{}.{}",
            encode_b64url(hdr.to_string().as_bytes()),
            encode_b64url(pay.to_string().as_bytes()),
            encode_b64url(&[0xab; 32]),
        );

        let decoded = decode_compact_jws(&token).expect("decode jws");
        assert_eq!(decoded.alg, "ML-DSA-65");
        assert_eq!(decoded.typ.as_deref(), Some("JWT"));
        assert_eq!(decoded.kid.as_deref(), Some("pq-kid-01"));
        assert_eq!(decoded.iss.as_deref(), Some("https://gate.bresilla.com"));
        assert_eq!(decoded.sub.as_deref(), Some("alice"));
        assert_eq!(decoded.audiences, vec!["gate", "silo", "bank"]);
        assert_eq!(decoded.jti.as_deref(), Some("jti-123"));
        assert_eq!(decoded.exp, Some(1_700_003_600));
        assert_eq!(decoded.sig_len_bytes, 32);
        let sw = decoded.servworks_claims.expect("servworks claims");
        assert_eq!(sw.get("admin").and_then(|v| v.as_bool()), Some(true));
    }

    #[test]
    fn rejects_malformed_jws() {
        assert!(decode_compact_jws("not-a-token").is_err());
        assert!(decode_compact_jws("a.b.c.d").is_err());
        assert!(decode_compact_jws("!!!.e30.e30").is_err());
    }
}
