use halo_protocol::routes::{encode_path_segments, encode_segment};

pub type Lines = (usize, usize);

pub fn ordered((a, b): Lines) -> Lines {
    (a.min(b), a.max(b))
}

pub fn parse_lines(value: &str, count: usize) -> Option<Lines> {
    let value = value
        .strip_prefix("#L")
        .or_else(|| value.strip_prefix(':'))?;
    let (a, b) = value.split_once('-').unwrap_or((value, value));
    let a: usize = a.parse().ok()?;
    let b: usize = b.strip_prefix('L').unwrap_or(b).parse().ok()?;
    (a.min(b) > 0 && a.max(b) <= count).then_some((a, b))
}

pub fn anchor(range: Option<Lines>) -> String {
    match range.map(ordered) {
        Some((a, b)) if a == b => format!("#L{a}"),
        Some((a, b)) => format!("#L{a}-L{b}"),
        None => String::new(),
    }
}

pub fn permalink_path(repo: &str, uuid: &str, rev: &str, path: &str) -> String {
    if crate::protocol::immutable_target(uuid, rev) {
        return format!("/r/{uuid}/blob/{rev}/{}", encode_path_segments(path));
    }
    blob_path(repo, rev, path)
}

pub fn blob_path(repo: &str, git_ref: &str, path: &str) -> String {
    format!(
        "/{}/-/blob/{}/{}",
        encode_path_segments(repo),
        encode_segment(git_ref),
        encode_path_segments(path)
    )
}

pub fn snippet(text: &str, range: Lines) -> String {
    let (a, b) = ordered(range);
    text.lines()
        .skip(a.saturating_sub(1))
        .take(b - a + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn fenced(text: &str, lang: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    format!("{fence}{lang}\n{text}\n{fence}")
}

pub fn matching_lines(text: &str, query: &str, exact_case: bool) -> Vec<Lines> {
    if query.is_empty() {
        return vec![];
    }
    if query
        .strip_prefix(':')
        .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
    {
        return parse_lines(query, text.lines().count())
            .into_iter()
            .collect();
    }
    let lower = query.to_lowercase();
    text.lines()
        .enumerate()
        .filter(|(_, s)| {
            if exact_case {
                s.contains(query)
            } else {
                s.to_lowercase().contains(&lower)
            }
        })
        .map(|(i, _)| (i + 1, i + 1))
        .collect()
}

#[test]
fn stable_paths_pin_repository_and_lines() {
    let id = "67e3ac56-2434-41d5-a8fe-8cd617b7c604";
    let oid = "abcd".repeat(10);
    let path = permalink_path("org/tools/repo", id, &oid, "src/a #.rs");
    assert_eq!(
        path + &anchor(Some((5, 1))),
        format!("/r/{id}/blob/{oid}/src/a%20%23.rs#L1-L5")
    );
    assert_eq!(
        permalink_path("org/repo", "", "main", "a"),
        "/org/repo/-/blob/main/a"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_round_trip_and_reject_bad_ranges() {
        assert_eq!(
            blob_path("org/team/repo", "fix/x", "a #/à.rs"),
            "/org/team/repo/-/blob/fix%2Fx/a%20%23/%C3%A0.rs"
        );
        assert_eq!(anchor(Some((19, 7))), "#L7-L19");
        assert_eq!(parse_lines("#L7-L19", 19), Some((7, 19)));
        assert_eq!(parse_lines("#L7", 19), Some((7, 7)));
        for bad in ["#L0", "#L3-L99", "#intro", "#L2-", ":1-0"] {
            assert_eq!(parse_lines(bad, 10), None);
        }
    }

    #[test]
    fn search_and_snippets_use_source_line_numbers() {
        let text = "a\r\nHello\r\n\r\nHELLO\r\n";
        assert_eq!(matching_lines(text, "hello", false), [(2, 2), (4, 4)]);
        assert_eq!(matching_lines(text, "Hello", true), [(2, 2)]);
        assert_eq!(matching_lines(text, ":2-4", false), [(2, 4)]);
        assert!(matching_lines(text, ":5", false).is_empty());
        assert_eq!(snippet(text, (4, 2)), "Hello\n\nHELLO");
        assert_eq!(fenced("```", "md"), "````md\n```\n````");
    }
}
