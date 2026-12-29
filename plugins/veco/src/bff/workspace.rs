use super::*;
use axum::http::Method;
use serde_json::Value;

fn permitted(method: &str, path: &str) -> bool {
    if path.split('/').any(|p| {
        p.is_empty()
            || matches!(p, "." | "..")
            || p.contains(['\\', '%', '?', '#'])
            || p.chars().any(char::is_control)
    }) {
        return false;
    }
    if let Some((repo, action)) = path.strip_prefix("repo/").and_then(|p| p.split_once("/-/")) {
        if !validate_namespace_path(repo) {
            return false;
        }
        return match method {
            "GET" => matches!(
                action,
                "watch/preset"
                    | "related"
                    | "reputation"
                    | "patches"
                    | "patches/stack"
                    | "patches/changes"
                    | "patches/pending"
                    | "patches/reviewers/suggest"
                    | "patches/timeline"
                    | "patches/readiness"
                    | "patches/conflicts"
                    | "jj/conflicts"
                    | "evolution"
                    | "ownership"
                    | "references"
                    | "releases/compare"
                    | "health"
                    | "trace"
                    | "deployments"
                    | "artifacts"
                    | "rad/availability"
                    | "commands"
                    | "permalink"
            ),
            "POST" => matches!(
                action,
                "watch/preset"
                    | "template"
                    | "patches/stack"
                    | "patches/stack/sync"
                    | "patches/stack/restack"
                    | "patches/stack/merge"
                    | "patches/reviewers"
                    | "patches/resolve-thread"
                    | "patches/review-file"
                    | "patches/pending"
                    | "patches/pending/submit"
                    | "patches/pending/discard"
                    | "patches/apply-suggestion"
                    | "patches/resolve-conflicts"
                    | "patches/auto-merge"
                    | "patches/queue"
                    | "patches/queue/process"
                    | "patches/queue/dequeue"
            ),
            _ => false,
        };
    }
    if method == "DELETE"
        && let Some(target) = path.strip_prefix("workspace/pins/")
    {
        return validate_namespace_path(target);
    }
    let parts = path.split('/').collect::<Vec<_>>();
    matches!(
        (method, parts.as_slice()),
        (
            "GET",
            ["dashboard" | "feed" | "inbox" | "review-queue" | "palette" | "templates"]
        ) | (
            "GET",
            ["users", _, "profile" | "follows"]
                | ["discover", "trending"]
                | ["intel", "deps" | "symbols"]
                | ["cast", "jobs", _, "log"]
                | ["permalink", _, _, _, ..]
        ) | (
            "POST",
            ["inbox", "read"]
                | ["workspace", "recent"]
                | ["repos", "bulk" | "compare"]
                | ["cast", "runs", _, "rebuild"]
        ) | (
            "POST" | "DELETE",
            ["follow", "user" | "org", _] | ["collections", _, "repos"]
        ) | (
            "GET" | "POST",
            ["collections" | "snippets" | "endorsements"]
                | [
                    "workspace",
                    "pins" | "saved-searches" | "notes" | "bookmarks"
                ]
        ) | ("GET" | "DELETE" | "PATCH", ["collections" | "snippets", _])
            | ("PATCH", ["users", _, "profile"])
            | (
                "DELETE",
                [
                    "workspace",
                    "pins" | "saved-searches" | "notes" | "bookmarks",
                    _
                ] | ["endorsements", _]
            )
    )
}

pub(super) async fn handle(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    method: Method,
    Path(path): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    body: Bytes,
) -> BffResult<Json<Value>> {
    if !permitted(method.as_str(), &path) {
        return Err(BffError::bad_request("unknown workspace action"));
    }
    let id = if method == Method::GET {
        if matches!(path.as_str(), "discover/trending" | "intel/deps")
            || path.starts_with("repo/")
            || path.starts_with("users/")
            || path.starts_with("snippets/")
        {
            state.host.identity(&headers)
        } else {
            state.host.require_signed_in(&headers)?
        }
    } else {
        state.host.require_mutation(&headers)?
    };
    let mut upstream = if let Some(target) = path.strip_prefix("workspace/pins/") {
        format!("/api/v1/veco/workspace/pins/{}", encode_segment(target))
    } else {
        format!("/api/v1/veco/{}", encode_path_segments(&path))
    };
    for (i, (k, v)) in query.iter().enumerate() {
        upstream.push(if i == 0 { '?' } else { '&' });
        upstream.push_str(&format!("{}={}", encode_segment(k), encode_segment(v)));
    }
    let payload = if method == Method::GET || body.is_empty() {
        None
    } else {
        Some(
            serde_json::from_slice::<Value>(&body)
                .map_err(|_| BffError::bad_request("invalid workspace request"))?,
        )
    };
    let mut result = state
        .backend
        .call_json(method.as_str(), &upstream, &id, payload.as_ref())
        .await?;
    if method == Method::GET
        && let Some(user) = id.user.as_deref()
        && path == format!("users/{user}/profile")
    {
        result["can_link_gate"] =
            Value::Bool(state.host.auth.verified_subject(&headers, user).is_some());
    }
    Ok(Json(result))
}

pub(super) async fn link_gate(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
) -> BffResult<Json<Value>> {
    let id = state.host.require_mutation(&headers)?;
    let user = id
        .user
        .as_deref()
        .ok_or_else(|| BffError::unauthorized("authentication required"))?;
    let sub = state
        .host
        .auth
        .verified_subject(&headers, user)
        .ok_or_else(|| BffError::forbidden("Sign in through Gate to link your profile"))?;
    let prefix = format!("/api/v1/veco/users/{}", encode_segment(user));
    let profile = state
        .backend
        .call_json(
            "GET",
            &format!("{prefix}/profile?public_only=true"),
            &id,
            None,
        )
        .await?;
    if profile["gate_linked"] == false {
        let payload = serde_json::json!({"gate_subject":sub});
        state
            .backend
            .call_json("POST", &format!("{prefix}/gate-link"), &id, Some(&payload))
            .await?;
    } else if profile["gate_linked"] != true {
        return Err(BffError::forbidden("Cannot verify profile ownership"));
    }
    Ok(Json(serde_json::json!({"gate_linked":true})))
}

fn permalink_api(uuid: &str, oid: &str, path: &str) -> BffResult<String> {
    if !crate::protocol::immutable_target(uuid, oid)
        || path
            .split('/')
            .any(|p| matches!(p, "" | "." | "..") || p.chars().any(char::is_control))
    {
        return Err(BffError::bad_request("Invalid repository permalink"));
    }
    Ok(format!(
        "/api/v1/veco/permalink/{uuid}/{oid}/{}",
        encode_path_segments(path)
    ))
}

pub(super) async fn permalink(
    State(state): State<Arc<VecoRouteState>>,
    headers: HeaderMap,
    Path((uuid, oid, path)): Path<(String, String, String)>,
) -> BffResult<Response> {
    let caller = state.host.identity(&headers);
    let api = permalink_api(&uuid, &oid, &path)?;
    let opened = state.backend.call_json("GET", &api, &caller, None).await?;
    let repo = opened["repo_path"]
        .as_str()
        .filter(|s| validate_namespace_path(s))
        .ok_or_else(|| BffError::upstream("Invalid permalink repository"))?;
    if opened["repo_uuid"] != uuid || opened["commit_oid"] != oid || opened["blob"]["path"] != path
    {
        return Err(BffError::upstream("Permalink target mismatch"));
    }
    let url = format!(
        "/{}/-/blob/{oid}/{}",
        encode_path_segments(repo),
        encode_path_segments(&path)
    );
    let mut response = axum::response::Redirect::temporary(&url).into_response();
    response.headers_mut().insert(
        axum_header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Ok(response)
}

#[test]
fn permalink_requires_immutable_target() {
    let uuid = "0b4920a0-918e-4e31-b13b-2e188ce0112b";
    let oid = "abcd".repeat(10);
    assert!(
        permalink_api(uuid, &oid, "src/a #1.rs")
            .unwrap()
            .ends_with("/src/a%20%231.rs")
    );
    assert!(permalink_api(uuid, "main", "src/a.rs").is_err());
    assert!(permalink_api(uuid, &oid, "a/../b").is_err());
    assert!(permalink_api("alice/repo", &oid, "src/a.rs").is_err());
}

#[test]
fn scoped_workspace_operations() {
    assert!(permitted("GET", "repo/alice/tools/demo/-/trace"));
    assert!(permitted("POST", "repo/alice/tools/demo/-/patches/pending"));
    assert!(!permitted("GET", "repo/alice/../private/-/trace"));
    assert!(!permitted("POST", "repo/alice/engine/-/settings"));
    assert!(!permitted("DELETE", "users/alice"));
    assert!(!permitted("POST", "dashboard"));
    assert!(!permitted("POST", "users/alice/gate-link"));
    assert!(permitted("POST", "repo/alice/tools/demo/-/template"));
}
