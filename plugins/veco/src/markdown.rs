//! Rich Markdown renderer for Veco books, wikis, issues, and READMEs with heading slugs, TOC, alerts, and Mermaid SVG.

use crate::highlight::{highlight_code, html_escape};
use crate::mermaid::render_mermaid_svg;
use crate::protocol::BookHeading;
use halo_protocol::routes::{encode_repo_id, encode_segment};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};
use std::collections::{HashMap, HashSet};

pub struct MarkdownRenderCtx<'a> {
    pub repo: Option<&'a str>,
    pub git_ref: Option<&'a str>,
    pub current_dir: &'a str,
    /// Map from normalized repo-relative lowercase path -> book chapter slug.
    pub book_paths: &'a HashMap<String, String>,
}

impl Default for MarkdownRenderCtx<'_> {
    fn default() -> Self {
        static EMPTY: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
        Self {
            repo: None,
            git_ref: None,
            current_dir: "",
            book_paths: EMPTY.get_or_init(HashMap::new),
        }
    }
}

pub struct RenderedMarkdown {
    pub html: String,
    pub headings: Vec<BookHeading>,
    pub word_count: u32,
    pub reading_mins: u32,
}

/// Renders Markdown without repository context (used for issues, patches, comments).
pub fn render_markdown_safe(src: &str) -> String {
    render_markdown_rich(src, &MarkdownRenderCtx::default()).html
}

/// Renders Markdown with heading anchors, TOC extraction, GitHub callout alerts, code copy headers, Mermaid SVG, and relative link/image rewriting.
pub fn render_markdown_rich(src: &str, ctx: &MarkdownRenderCtx<'_>) -> RenderedMarkdown {
    let word_count = src.split_whitespace().count() as u32;
    let reading_mins = ((word_count as f64) / 220.0).ceil().max(1.0) as u32;

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    opts.insert(Options::ENABLE_FOOTNOTES);

    let raw_events: Vec<Event<'_>> = Parser::new_ext(src, opts).collect();
    let mut out_events: Vec<Event<'_>> = Vec::with_capacity(raw_events.len() + 16);
    let mut headings: Vec<BookHeading> = Vec::new();
    let mut used_ids: HashMap<String, usize> = HashMap::new();
    let mut link_rewritten: Vec<bool> = Vec::new();

    let mut i = 0usize;
    while i < raw_events.len() {
        match &raw_events[i] {
            // Fenced & indented code blocks (+ Mermaid SVG rendering).
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                let mut code_buf = String::new();
                i += 1;
                while i < raw_events.len() {
                    match &raw_events[i] {
                        Event::End(TagEnd::CodeBlock) => {
                            i += 1;
                            break;
                        }
                        Event::Text(t) | Event::Code(t) => {
                            code_buf.push_str(t);
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                if lang.eq_ignore_ascii_case("mermaid")
                    && let Some(svg) = render_mermaid_svg(&code_buf)
                {
                    let block = format!(r#"<div class="md-mermaid">{svg}</div>"#);
                    out_events.push(Event::Html(block.into()));
                } else {
                    let highlighted = highlight_code(&code_buf, &lang);
                    let lang_lbl = if lang.is_empty() {
                        "text"
                    } else {
                        lang.as_str()
                    };
                    let block = format!(
                        r#"<div class="md-code-wrap"><div class="md-code-head"><span class="md-code-lang">{}</span><button type="button" class="md-code-copy">Copy</button></div><pre><code>{highlighted}</code></pre></div>"#,
                        html_escape(lang_lbl)
                    );
                    out_events.push(Event::Html(block.into()));
                }
            }

            // Headings with GitHub-style unique slug IDs and anchor links.
            Event::Start(Tag::Heading { level, .. }) => {
                let lvl = heading_level_num(*level);
                let mut inner_events: Vec<Event<'_>> = Vec::new();
                let mut plain = String::new();
                i += 1;
                while i < raw_events.len() {
                    match &raw_events[i] {
                        Event::End(TagEnd::Heading(_)) => {
                            i += 1;
                            break;
                        }
                        Event::Text(t) | Event::Code(t) => {
                            plain.push_str(t);
                            inner_events.push(raw_events[i].clone());
                            i += 1;
                        }
                        other => {
                            inner_events.push(other.clone());
                            i += 1;
                        }
                    }
                }
                let base_slug = slugify_heading(&plain);
                let id = unique_slug(&base_slug, &mut used_ids);
                if (1..=4).contains(&lvl) && !plain.trim().is_empty() {
                    headings.push(BookHeading {
                        level: lvl,
                        id: id.clone(),
                        text: plain.trim().to_owned(),
                    });
                }
                let mut inner_html = String::new();
                html::push_html(&mut inner_html, inner_events.into_iter());
                let heading_html = format!(
                    r##"<h{lvl} id="{id}">{inner_html}<a class="md-anchor" href="#{id}" aria-label="Link to section">#</a></h{lvl}>"##
                );
                out_events.push(Event::Html(heading_html.into()));
            }

            // GitHub / mdBook callout alerts: `> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, `> [!CAUTION]`.
            Event::Start(Tag::BlockQuote(bq_kind)) => {
                let mut depth = 1usize;
                let mut bq_events: Vec<Event<'_>> = Vec::new();
                i += 1;
                while i < raw_events.len() && depth > 0 {
                    match &raw_events[i] {
                        Event::Start(Tag::BlockQuote(_)) => {
                            depth += 1;
                            bq_events.push(raw_events[i].clone());
                        }
                        Event::End(TagEnd::BlockQuote(_)) => {
                            depth -= 1;
                            if depth > 0 {
                                bq_events.push(raw_events[i].clone());
                            }
                        }
                        other => bq_events.push(other.clone()),
                    }
                    i += 1;
                }
                let kind_override = bq_kind.map(|k| match k {
                    pulldown_cmark::BlockQuoteKind::Note => ("note", "Note"),
                    pulldown_cmark::BlockQuoteKind::Tip => ("tip", "Tip"),
                    pulldown_cmark::BlockQuoteKind::Important => ("important", "Important"),
                    pulldown_cmark::BlockQuoteKind::Warning => ("warning", "Warning"),
                    pulldown_cmark::BlockQuoteKind::Caution => ("caution", "Caution"),
                });
                let alert_res = if let Some((kind, title)) = kind_override {
                    Ok((kind, title, bq_events))
                } else {
                    extract_callout_alert(bq_events)
                };
                match alert_res {
                    Ok((kind, title, cleaned_events)) => {
                        let mut body_html = String::new();
                        html::push_html(&mut body_html, cleaned_events.into_iter());
                        let alert_html = format!(
                            r#"<div class="md-alert md-alert-{kind}"><div class="md-alert-title">{title}</div><div class="md-alert-body">{body_html}</div></div>"#
                        );
                        out_events.push(Event::Html(alert_html.into()));
                    }
                    Err(original_events) => {
                        out_events.push(Event::Start(Tag::BlockQuote(None)));
                        out_events.extend(original_events);
                        out_events.push(Event::End(TagEnd::BlockQuote(None)));
                    }
                }
            }

            // Rewrite relative links (`.md` chapters -> in-app `#book/<slug>`, other repo files -> `#blob/<path>`).
            Event::Start(Tag::Link {
                dest_url, title, ..
            }) => {
                let dest = dest_url.as_ref();
                if let Some(rewritten) = rewrite_link_open(dest, title.as_ref(), ctx) {
                    out_events.push(Event::Html(rewritten.into()));
                    link_rewritten.push(true);
                } else {
                    out_events.push(raw_events[i].clone());
                    link_rewritten.push(false);
                }
                i += 1;
            }
            Event::End(TagEnd::Link) => {
                if link_rewritten.pop().unwrap_or(false) {
                    out_events.push(Event::Html("</a>".into()));
                } else {
                    out_events.push(raw_events[i].clone());
                }
                i += 1;
            }

            // Rewrite relative images to `/bff/v1/veco/repo/{repo}/raw?ref=...&path=...`.
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                let mut alt = String::new();
                i += 1;
                while i < raw_events.len() {
                    match &raw_events[i] {
                        Event::End(TagEnd::Image) => {
                            i += 1;
                            break;
                        }
                        Event::Text(t) | Event::Code(t) => {
                            alt.push_str(t);
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                let resolved_src = rewrite_image_url(dest_url.as_ref(), ctx);
                if let Some(video_mime) = video_mime_for_url(dest_url.as_ref()) {
                    let vid_html = format!(
                        r#"<video class="md-video" controls autoplay loop muted playsinline preload="metadata"><source src="{}" type="{video_mime}"></video>"#,
                        html_escape(&resolved_src)
                    );
                    out_events.push(Event::Html(vid_html.into()));
                } else {
                    let title_attr = if title.is_empty() {
                        String::new()
                    } else {
                        format!(r#" title="{}""#, html_escape(title.as_ref()))
                    };
                    let img_html = format!(
                        r#"<img src="{}" alt="{}" loading="lazy"{title_attr}>"#,
                        html_escape(&resolved_src),
                        html_escape(&alt)
                    );
                    out_events.push(Event::Html(img_html.into()));
                }
            }

            Event::Html(raw) | Event::InlineHtml(raw) => {
                let rewritten = rewrite_raw_html_media_srcs(raw.as_ref(), ctx);
                out_events.push(Event::Html(rewritten.into()));
                i += 1;
            }

            other => {
                out_events.push(other.clone());
                i += 1;
            }
        }
    }

    let mut raw_html = String::with_capacity(src.len() + 128);
    html::push_html(&mut raw_html, out_events.into_iter());
    let clean = sanitize_rich_html(&raw_html);

    RenderedMarkdown {
        html: clean,
        headings,
        word_count,
        reading_mins,
    }
}

/// Preserves normal blockquotes while rewriting `[!NOTE]` / `[!TIP]` / `[!IMPORTANT]` / `[!WARNING]` / `[!CAUTION]`.
fn extract_callout_alert<'a>(
    events: Vec<Event<'a>>,
) -> Result<(&'static str, &'static str, Vec<Event<'a>>), Vec<Event<'a>>> {
    let Some(first_text_idx) = events.iter().position(|e| matches!(e, Event::Text(_))) else {
        return Err(events);
    };
    if first_text_idx > 2 {
        return Err(events);
    }
    let mut end_text_idx = first_text_idx;
    let mut combined = String::new();
    while end_text_idx < events.len() {
        if let Event::Text(t) = &events[end_text_idx] {
            combined.push_str(t);
            end_text_idx += 1;
        } else {
            break;
        }
    }
    let trimmed = combined.trim_start();
    let markers: &[(&str, &str, &str)] = &[
        ("[!NOTE]", "note", "Note"),
        ("[!TIP]", "tip", "Tip"),
        ("[!IMPORTANT]", "important", "Important"),
        ("[!WARNING]", "warning", "Warning"),
        ("[!CAUTION]", "caution", "Caution"),
    ];
    let mut matched = None;
    for &(tok, kind, title) in markers {
        if let Some(rest) = trimmed.strip_prefix(tok) {
            matched = Some((
                kind,
                title,
                rest.trim_start_matches([' ', '\t', '\n']).to_owned(),
            ));
            break;
        }
    }
    let Some((kind, title, remainder)) = matched else {
        return Err(events);
    };
    let mut out = events;
    out.drain(first_text_idx..end_text_idx);
    if remainder.is_empty() {
        if first_text_idx < out.len()
            && matches!(out[first_text_idx], Event::SoftBreak | Event::HardBreak)
        {
            out.remove(first_text_idx);
        }
    } else {
        out.insert(first_text_idx, Event::Text(remainder.into()));
    }
    Ok((kind, title, out))
}

fn rewrite_link_open(dest: &str, title: &str, ctx: &MarkdownRenderCtx<'_>) -> Option<String> {
    let trimmed = dest.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with('#')
    {
        return None;
    }
    let (path_part, anchor) = match trimmed.split_once('#') {
        Some((p, a)) => (p, a),
        None => (trimmed, ""),
    };
    let resolved = normalize_relative_path(ctx.current_dir, path_part);
    let key = resolved.to_ascii_lowercase();
    let title_attr = if title.is_empty() {
        String::new()
    } else {
        format!(r#" title="{}""#, html_escape(title))
    };

    if let Some(slug) = ctx.book_paths.get(&key) {
        let href = if anchor.is_empty() {
            format!("#book/{slug}")
        } else {
            format!("#book/{slug}#{anchor}")
        };
        return Some(format!(
            r#"<a href="{}" data-book-slug="{}" data-book-anchor="{}"{title_attr}>"#,
            html_escape(&href),
            html_escape(slug),
            html_escape(anchor)
        ));
    }

    if ctx.repo.is_some() && !resolved.is_empty() {
        return Some(format!(
            r##"<a href="#blob/{}" data-repo-blob="{}"{title_attr}>"##,
            html_escape(&resolved),
            html_escape(&resolved)
        ));
    }
    None
}

fn video_mime_for_url(dest: &str) -> Option<&'static str> {
    let clean = dest.split(['?', '#']).next().unwrap_or(dest).trim();
    let ext = clean.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "ogv" | "ogg" => Some("video/ogg"),
        "mov" => Some("video/quicktime"),
        _ => None,
    }
}

/// Rewrites relative `src="..."` and `poster="..."` attributes on raw HTML `<img>`, `<video>`, and `<source>` tags.
fn rewrite_raw_html_media_srcs(raw: &str, ctx: &MarkdownRenderCtx<'_>) -> String {
    let low = raw.to_ascii_lowercase();
    if ctx.repo.is_none()
        || (!low.contains("<img") && !low.contains("<video") && !low.contains("<source"))
    {
        return raw.to_owned();
    }
    let step1 = rewrite_html_attr(raw, "src=", ctx);
    rewrite_html_attr(&step1, "poster=", ctx)
}

fn rewrite_html_attr(raw: &str, attr: &str, ctx: &MarkdownRenderCtx<'_>) -> String {
    let mut out = String::with_capacity(raw.len() + 64);
    let mut rest = raw;
    let alen = attr.len();
    while let Some(pos) = rest.to_ascii_lowercase().find(attr) {
        out.push_str(&rest[..pos + alen]);
        rest = &rest[pos + alen..];
        let Some(quote) = rest.chars().next().filter(|&c| c == '"' || c == '\'') else {
            continue;
        };
        out.push(quote);
        let after_q = &rest[1..];
        let Some(end) = after_q.find(quote) else {
            out.push_str(after_q);
            rest = "";
            break;
        };
        let url = &after_q[..end];
        let rewritten = rewrite_image_url(url, ctx);
        out.push_str(&html_escape(&rewritten));
        out.push(quote);
        rest = &after_q[end + 1..];
    }
    out.push_str(rest);
    out
}

fn rewrite_image_url(dest: &str, ctx: &MarkdownRenderCtx<'_>) -> String {
    let trimmed = dest.trim();
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with('/')
    {
        return trimmed.to_owned();
    }
    if let Some(repo) = ctx.repo {
        let resolved = normalize_relative_path(ctx.current_dir, trimmed);
        let mut url = format!(
            "/bff/v1/veco/repo/{}/raw?path={}",
            encode_repo_id(repo),
            encode_segment(&resolved)
        );
        if let Some(r) = ctx.git_ref {
            url.push_str("&ref=");
            url.push_str(&encode_segment(r));
        }
        return url;
    }
    trimmed.to_owned()
}

/// Normalizes a POSIX relative path joined against `base_dir`, resolving `.` and `..`.
pub fn normalize_relative_path(base_dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let clean_rel = rel.trim();
    if !clean_rel.starts_with('/') {
        for seg in base_dir.split('/') {
            if !seg.is_empty() && seg != "." {
                parts.push(seg);
            }
        }
    }
    for seg in clean_rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn heading_level_num(lvl: HeadingLevel) -> u8 {
    match lvl {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

pub fn slugify_heading(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_dash = false;
    for ch in text.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-').to_owned();
    if trimmed.is_empty() {
        "section".to_owned()
    } else {
        trimmed
    }
}

fn unique_slug(base: &str, used: &mut HashMap<String, usize>) -> String {
    let count = used.entry(base.to_owned()).or_insert(0);
    let slug = if *count == 0 {
        base.to_owned()
    } else {
        format!("{base}-{}", *count)
    };
    *count += 1;
    slug
}

fn sanitize_rich_html(raw_html: &str) -> String {
    let mut cleaner = ammonia::Builder::default();
    cleaner.add_tags([
        "details", "summary", "button", "svg", "defs", "marker", "path", "rect", "polygon",
        "circle", "line", "text", "g", "video", "source", "picture",
    ]);
    cleaner.add_allowed_classes(
        "span",
        &[
            "hl-kw",
            "hl-str",
            "hl-com",
            "hl-num",
            "hl-ty",
            "hl-fn",
            "hl-attr",
            "hl-op",
            "hl-punct",
            "md-code-lang",
        ],
    );
    cleaner.add_allowed_classes(
        "div",
        &[
            "md-code-wrap",
            "md-code-head",
            "md-mermaid",
            "md-alert",
            "md-alert-note",
            "md-alert-tip",
            "md-alert-important",
            "md-alert-warning",
            "md-alert-caution",
            "md-alert-title",
            "md-alert-body",
        ],
    );
    cleaner.add_allowed_classes("a", &["md-anchor"]);
    cleaner.add_allowed_classes("button", &["md-code-copy"]);
    cleaner.add_allowed_classes("svg", &["md-mermaid-svg"]);
    cleaner.add_allowed_classes("video", &["md-video"]);
    cleaner.add_tag_attributes("h1", &["id"]);
    cleaner.add_tag_attributes("h2", &["id"]);
    cleaner.add_tag_attributes("h3", &["id"]);
    cleaner.add_tag_attributes("h4", &["id"]);
    cleaner.add_tag_attributes("h5", &["id"]);
    cleaner.add_tag_attributes("h6", &["id"]);
    cleaner.add_tag_attributes(
        "a",
        &[
            "data-book-slug",
            "data-book-anchor",
            "data-repo-blob",
            "aria-label",
        ],
    );
    cleaner.add_tag_attributes("button", &["type"]);
    cleaner.add_tag_attributes("img", &["loading", "width", "height"]);
    cleaner.add_tag_attributes(
        "video",
        &[
            "src",
            "poster",
            "controls",
            "autoplay",
            "loop",
            "muted",
            "playsinline",
            "preload",
            "width",
            "height",
        ],
    );
    cleaner.add_tag_attributes("source", &["src", "srcset", "type", "media"]);
    cleaner.add_tag_attributes("details", &["open"]);
    cleaner.add_tag_attributes("svg", &["viewBox", "width", "height", "role", "aria-label"]);
    cleaner.add_tag_attributes(
        "marker",
        &[
            "id",
            "viewBox",
            "refX",
            "refY",
            "markerWidth",
            "markerHeight",
            "orient",
        ],
    );
    cleaner.add_tag_attributes(
        "path",
        &[
            "d",
            "fill",
            "stroke",
            "stroke-width",
            "stroke-dasharray",
            "marker-end",
        ],
    );
    cleaner.add_tag_attributes(
        "rect",
        &[
            "x",
            "y",
            "width",
            "height",
            "rx",
            "fill",
            "stroke",
            "stroke-width",
        ],
    );
    cleaner.add_tag_attributes("polygon", &["points", "fill", "stroke", "stroke-width"]);
    cleaner.add_tag_attributes(
        "line",
        &[
            "x1",
            "y1",
            "x2",
            "y2",
            "stroke",
            "stroke-width",
            "stroke-dasharray",
            "marker-end",
        ],
    );
    cleaner.add_tag_attributes(
        "text",
        &["x", "y", "text-anchor", "font-size", "font-weight", "fill"],
    );
    let mut schemes: HashSet<&str> = HashSet::from(["http", "https", "mailto"]);
    schemes.insert("data");
    cleaner.url_schemes(schemes);
    cleaner.clean(raw_html).to_string()
}

/// Parses an mdBook `{{#include path}}` or `{{#include path:start:end}}` directive on a line.
pub fn parse_include_directive(line: &str) -> Option<(String, Option<usize>, Option<usize>)> {
    let trimmed = line.trim();
    let inner = trimmed
        .strip_prefix("{{#include ")?
        .strip_suffix("}}")?
        .trim();
    if inner.is_empty() {
        return None;
    }
    let parts: Vec<&str> = inner.split(':').collect();
    let path = parts[0].trim().to_owned();
    if path.is_empty() {
        return None;
    }
    let start = parts.get(1).and_then(|s| s.trim().parse::<usize>().ok());
    let end = parts.get(2).and_then(|s| s.trim().parse::<usize>().ok());
    Some((path, start, end))
}

/// Slices 1-indexed inclusive line range from an included file.
pub fn slice_included_lines(content: &str, start: Option<usize>, end: Option<usize>) -> String {
    if start.is_none() && end.is_none() {
        return content.to_owned();
    }
    let lines: Vec<&str> = content.lines().collect();
    let s = start.unwrap_or(1).saturating_sub(1).min(lines.len());
    let e = end.unwrap_or(lines.len()).min(lines.len());
    if s >= e {
        return String::new();
    }
    lines[s..e].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_headings_toc_alerts_code_mermaid_and_relative_links() {
        let mut book_paths = HashMap::new();
        book_paths.insert("docs/install.md".to_owned(), "install".to_owned());
        let ctx = MarkdownRenderCtx {
            repo: Some("servworks/bank"),
            git_ref: Some("main"),
            current_dir: "docs",
            book_paths: &book_paths,
        };
        let md = r#"
# Overview

See [Install](./install.md#steps) and [Cargo](../Cargo.toml) and ![Arch](./arch.png).

## Overview

> [!WARNING]
> Keep tokens out of git.

```rust
fn run() {}
```

```mermaid
flowchart LR
  A[Client] --> B[Server]
```
"#;
        let out = render_markdown_rich(md, &ctx);
        assert_eq!(out.headings.len(), 2);
        assert_eq!(out.headings[0].id, "overview");
        assert_eq!(out.headings[1].id, "overview-1");
        assert!(out.html.contains("data-book-slug=\"install\""));
        assert!(out.html.contains("data-book-anchor=\"steps\""));
        assert!(out.html.contains("data-repo-blob=\"Cargo.toml\""));
        let expected_img = format!(
            "/bff/v1/veco/repo/{}/raw?path=docs%2Farch.png",
            encode_repo_id("servworks/bank")
        );
        assert!(out.html.contains(&expected_img));
        assert!(out.html.contains("md-alert-warning"));
        assert!(out.html.contains("md-code-copy"));
        assert!(out.html.contains("md-mermaid"));
        assert!(out.html.contains("<svg"));
    }

    #[test]
    fn parses_and_slices_include_directives() {
        let parsed = parse_include_directive("{{#include ../src/lib.rs:2:3}}").unwrap();
        assert_eq!(parsed, ("../src/lib.rs".to_owned(), Some(2), Some(3)));
        assert_eq!(slice_included_lines("a\nb\nc\nd", Some(2), Some(3)), "b\nc");
    }

    #[test]
    fn rewrites_raw_html_img_srcs_and_fol_language_color() {
        let book_paths = HashMap::new();
        let ctx = MarkdownRenderCtx {
            repo: Some("fol/fol"),
            git_ref: Some("main"),
            current_dir: "book/src",
            book_paths: &book_paths,
        };
        let out = render_markdown_rich(r#"<p><img src="images/logo.svg" width="200"></p>"#, &ctx);
        let expected = format!(
            "/bff/v1/veco/repo/{}/raw?path=book%2Fsrc%2Fimages%2Flogo.svg",
            encode_repo_id("fol/fol")
        );
        assert!(out.html.contains(&expected));
        assert_eq!(crate::protocol::language_color("FOL"), "#b380ff");

        let media = render_markdown_rich(
            "![walkthrough](media/demo.mp4)\n\n![anim](media/spin.webp)\n\n<video controls loop muted playsinline><source src=\"media/clip.webm\" type=\"video/webm\"></video>",
            &ctx,
        );
        assert!(media.html.contains("<video"));
        assert!(media.html.contains("type=\"video/mp4\""));
        assert!(media.html.contains("media%2Fdemo.mp4"));
        assert!(media.html.contains("media%2Fspin.webp"));
        assert!(media.html.contains("media%2Fclip.webm"));
    }
}
