//! Rich Markdown renderer for Veco books, wikis, issues, and READMEs with heading slugs, TOC, alerts, and Mermaid SVG.

use crate::highlight::{highlight_code, html_escape};
use crate::mermaid::render_mermaid_svg;
use crate::protocol::BookHeading;
use comrak::{
    Anchorizer, Arena, Node, Options,
    html::{self, ChildRendering, Context},
    nodes::NodeValue,
};
use halo_protocol::routes::{decode_percent, encode_path_segments, encode_repo_id, encode_segment};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write};

pub struct MarkdownRenderCtx<'a> {
    pub repo: Option<&'a str>,
    pub git_ref: Option<&'a str>,
    pub current_dir: &'a str,
    pub directories: &'a [&'a str],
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
            directories: &[],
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

    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    options.extension.alerts = true;
    options.extension.shortcodes = true;
    options.extension.math_dollars = true;
    options.extension.math_dollars_block = true;
    options.extension.math_code = true;
    options.render.tasklist_classes = true;
    options.render.r#unsafe = true;

    let arena = Arena::new();
    let root = comrak::parse_document(&arena, src, &options);
    let mut raw = String::with_capacity(src.len() + 128);
    let state = RenderState {
        ctx,
        headings: Vec::new(),
        anchors: Anchorizer::new(),
        current_id: String::new(),
    };
    let rendered = html::format_document_with_formatter(
        root,
        &options,
        &mut raw,
        &comrak::options::Plugins::default(),
        format_node,
        state,
    )
    .expect("writing to a String");
    RenderedMarkdown {
        html: sanitize_rich_html(&raw, ctx),
        headings: rendered.headings,
        word_count,
        reading_mins,
    }
}

struct RenderState<'a> {
    ctx: &'a MarkdownRenderCtx<'a>,
    headings: Vec<BookHeading>,
    anchors: Anchorizer,
    current_id: String,
}

fn render_formula(source: &str, display: bool) -> String {
    use pulldown_latex::{Parser, RenderConfig, Storage, config::DisplayMode, push_mathml};

    let config = RenderConfig {
        display_mode: if display {
            DisplayMode::Block
        } else {
            DisplayMode::Inline
        },
        ..Default::default()
    };
    let storage = Storage::new();
    let mut rendered = String::new();
    if source.len() <= 8192 {
        let events: Vec<_> = Parser::new(source, &storage).take(8193).collect();
        if events.len() <= 8192
            && events.iter().all(Result::is_ok)
            && push_mathml(&mut rendered, events.into_iter(), config).is_ok()
        {
            return rendered;
        }
    }
    format!("<code>{}</code>", html_escape(source))
}

fn format_node(
    out: &mut Context<RenderState<'_>>,
    node: Node<'_>,
    entering: bool,
) -> Result<ChildRendering, fmt::Error> {
    match &node.data().value {
        NodeValue::Heading(h) => {
            let level = h.level;
            if entering {
                let text = node.collect_text();
                let id = out.user.anchors.anchorize(&text);
                if level <= 4 && !text.trim().is_empty() {
                    out.user.headings.push(BookHeading {
                        level,
                        id: id.clone(),
                        text,
                    });
                }
                write!(out, r#"<h{level} id="{}">"#, html_escape(&id))?;
                out.user.current_id = id;
            } else {
                let id = html_escape(&out.user.current_id);
                writeln!(
                    out,
                    r##"<a class="md-anchor" href="#{id}" aria-label="Link to section">#</a></h{level}>"##
                )?;
            }
        }
        NodeValue::Alert(alert) => {
            if entering {
                let title = alert.alert_type.default_title();
                let kind = title.to_ascii_lowercase();
                let label = html_escape(alert.title.as_deref().unwrap_or(title));
                write!(
                    out,
                    r#"<div class="md-alert md-alert-{kind}"><div class="md-alert-title">{label}</div><div class="md-alert-body">"#
                )?;
            } else {
                out.write_str("</div></div>\n")?;
            }
        }
        NodeValue::Math(math) => {
            if entering {
                out.write_str(&render_formula(&math.literal, math.display_math))?;
            }
            return Ok(ChildRendering::Skip);
        }
        NodeValue::MathBlock(math) => {
            if entering {
                out.write_str(&render_formula(&math.literal, true))?;
            }
            return Ok(ChildRendering::Skip);
        }
        NodeValue::CodeBlock(block) => {
            if entering {
                let lang = block.info.split_whitespace().next().unwrap_or("text");
                if lang.eq_ignore_ascii_case("math") {
                    out.write_str(&render_formula(&block.literal, true))?;
                } else if lang.eq_ignore_ascii_case("mermaid")
                    && let Some(svg) = render_mermaid_svg(&block.literal)
                {
                    write!(out, r#"<div class="md-mermaid">{svg}</div>"#)?;
                } else {
                    let code = highlight_code(&block.literal, lang);
                    write!(
                        out,
                        r#"<div class="md-code-wrap"><div class="md-code-head"><span class="md-code-lang">{}</span><button type="button" class="md-code-copy">Copy</button></div><pre><code>{code}</code></pre></div>"#,
                        html_escape(lang)
                    )?;
                }
            }
            return Ok(ChildRendering::Skip);
        }
        NodeValue::Image(link) => {
            let Some(mime) = video_mime_for_url(&link.url) else {
                return html::format_node_default(out, node, entering);
            };
            if entering {
                write!(
                    out,
                    r#"<video class="md-video" controls loop muted playsinline preload="metadata"><source src="{}" type="{}"></video>"#,
                    html_escape(&link.url),
                    mime
                )?;
            }
            return Ok(ChildRendering::Skip);
        }
        NodeValue::Link(link) if out.user.ctx.repo.is_some() && is_repository_path(&link.url) => {
            if entering {
                let ctx = out.user.ctx;
                let (path, anchor) = link.url.split_once('#').unwrap_or((&link.url, ""));
                let target = resolve_path(ctx.current_dir, path);
                let title = if link.title.is_empty() {
                    String::new()
                } else {
                    format!(r#" title="{}""#, html_escape(&link.title))
                };
                if let Some(slug) = ctx.book_paths.get(&target.to_ascii_lowercase()) {
                    let slug = html_escape(slug);
                    let anchor = html_escape(anchor);
                    let suffix = if anchor.is_empty() {
                        String::new()
                    } else {
                        format!("#{anchor}")
                    };
                    write!(
                        out,
                        r##"<a href="#book/{slug}{suffix}" data-book-slug="{slug}" data-book-anchor="{anchor}"{title}>"##
                    )?;
                } else {
                    write!(
                        out,
                        r#"<a href="{}" data-repo-blob="{}"{title}>"#,
                        html_escape(&link.url),
                        html_escape(&target)
                    )?;
                }
            } else {
                out.write_str("</a>")?;
            }
        }
        _ => return html::format_node_default(out, node, entering),
    }
    Ok(ChildRendering::HTML)
}

fn is_repository_path(url: &str) -> bool {
    !url.is_empty()
        && !url.starts_with(['#', '?'])
        && !url.starts_with("//")
        && !url.starts_with("/bff/")
        && !url.starts_with("/oauth2/")
        && !url.split('/').next().unwrap_or("").contains(':')
}

fn is_safe_bff_attachment_url(url: &str, repo: Option<&RepoUrls>) -> bool {
    let url = url.trim();
    if url.contains(['?', '#', '\\']) || url.chars().any(|c| c.is_control()) {
        return false;
    }
    let Some(rest) = url.strip_prefix("/bff/v1/veco/repo/") else {
        return false;
    };
    let mut parts = rest.split('/');
    let (Some(repo_seg), Some("attachments"), Some(id_seg), Some(file_seg), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    if repo_seg.is_empty()
        || matches!(repo_seg, "." | "..")
        || repo_seg.contains("..")
        || id_seg.is_empty()
        || id_seg.len() > 128
        || file_seg.is_empty()
        || file_seg.len() > 255
    {
        return false;
    }
    let decoded_repo = decode_percent(repo_seg);
    if decoded_repo.is_empty()
        || decoded_repo.starts_with('/')
        || decoded_repo.ends_with('/')
        || decoded_repo.contains("..")
        || decoded_repo.contains('\\')
        || decoded_repo.chars().any(|c| c.is_control())
    {
        return false;
    }
    if let Some(ctx_repo) = repo
        && repo_seg != encode_repo_id(ctx_repo.repo.trim().trim_matches('/'))
    {
        return false;
    }
    let decoded_id = decode_percent(id_seg);
    if decoded_id.is_empty()
        || decoded_id.len() > 128
        || matches!(decoded_id.as_str(), "." | "..")
        || decoded_id.contains("..")
        || !decoded_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return false;
    }
    let decoded_file = decode_percent(file_seg);
    !decoded_file.is_empty()
        && decoded_file.len() <= 255
        && !matches!(decoded_file.as_str(), "." | "..")
        && !decoded_file.contains("..")
        && !decoded_file.contains('/')
        && !decoded_file.contains('\\')
        && !decoded_file.chars().any(|c| c.is_control())
}

fn resolve_path(dir: &str, path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("");
    normalize_relative_path(dir, &decode_percent(path))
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

struct RepoUrls {
    repo: String,
    git_ref: String,
    dir: String,
    directories: HashSet<String>,
}

impl RepoUrls {
    fn resolve(&self, value: &str, media: bool) -> String {
        let path = resolve_path(&self.dir, value);
        let suffix = value
            .split_once('#')
            .map(|(_, frag)| format!("#{frag}"))
            .unwrap_or_default();
        let git_ref = encode_segment(&self.git_ref);
        let target = value.split('#').next().unwrap_or_default();
        let (target, query) = target.split_once('?').unwrap_or((target, ""));
        if media || query.split('&').any(|p| matches!(p, "raw=true" | "raw=1")) {
            format!(
                "/bff/v1/veco/repo/{}/raw?path={}&ref={git_ref}{suffix}",
                encode_repo_id(&self.repo),
                encode_segment(&path)
            )
        } else {
            let kind = if target.ends_with('/')
                || matches!(target.rsplit('/').next(), Some("." | ".."))
                || path.is_empty()
                || self.directories.contains(&path)
            {
                "tree"
            } else {
                "blob"
            };
            format!(
                "/{}/-/{kind}/{git_ref}/{}{suffix}",
                encode_path_segments(&self.repo),
                encode_path_segments(&path)
            )
        }
    }
}

fn media_url(url: &str, repo: Option<&RepoUrls>) -> Option<String> {
    let url = url.trim();
    if is_safe_bff_attachment_url(url, repo) {
        return Some(url.to_owned());
    }
    if url.starts_with("/bff/") || url.starts_with("/oauth2/") {
        return None;
    }
    if let Some(repo) = repo
        && is_repository_path(url)
    {
        return Some(repo.resolve(url, true));
    }
    if url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("//")
        || is_repository_path(url)
    {
        return Some(url.to_owned());
    }
    None
}

fn media_candidates(value: &str, repo: Option<&RepoUrls>) -> Option<String> {
    let mut candidates = Vec::new();
    for candidate in value.split(',') {
        let mut parts = candidate.split_whitespace();
        let url = media_url(parts.next()?, repo)?;
        let descriptor = parts.next().unwrap_or("");
        if parts.next().is_some()
            || (!descriptor.is_empty()
                && !descriptor
                    .strip_suffix(['x', 'w'])
                    .is_some_and(|s| s.parse::<f32>().is_ok()))
        {
            return None;
        }
        candidates.push(format!("{url} {descriptor}").trim_end().to_owned());
    }
    Some(candidates.join(", "))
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

pub fn slugify_heading(text: &str) -> String {
    Anchorizer::new().anchorize(text)
}

pub fn render_document(path: &str, text: &str, ctx: &MarkdownRenderCtx<'_>) -> Option<String> {
    match path.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "md" | "markdown" | "mdown" | "mkd" => Some(render_markdown_rich(text, ctx).html),
        "html" | "htm" => Some(sanitize_rich_html(text, ctx)),
        _ => None,
    }
}

fn sanitize_rich_html(raw_html: &str, ctx: &MarkdownRenderCtx<'_>) -> String {
    let mut cleaner = ammonia::Builder::default();
    cleaner.add_tags([
        "details",
        "summary",
        "article",
        "aside",
        "address",
        "hgroup",
        "small",
        "var",
        "cite",
        "dfn",
        "button",
        "svg",
        "defs",
        "marker",
        "path",
        "rect",
        "polygon",
        "circle",
        "line",
        "text",
        "g",
        "video",
        "source",
        "picture",
        "input",
        "section",
        "kbd",
        "mark",
        "sub",
        "sup",
        "samp",
        "ruby",
        "rt",
        "rp",
        "figure",
        "figcaption",
        "center",
        "audio",
        "abbr",
        "time",
        "ins",
        "del",
        "wbr",
        "bdi",
        "bdo",
    ]);
    cleaner.add_tags([
        "math",
        "mi",
        "mn",
        "mo",
        "mrow",
        "ms",
        "mtext",
        "mfrac",
        "msub",
        "msup",
        "msubsup",
        "msqrt",
        "mroot",
        "mspace",
        "mover",
        "munder",
        "munderover",
        "mtable",
        "mtr",
        "mtd",
        "mmultiscripts",
        "mprescripts",
        "mstyle",
        "mphantom",
        "mpadded",
    ]);
    cleaner.add_tag_attributes("math", &["display", "xmlns"]);
    cleaner.add_tag_attributes(
        "mo",
        &["stretchy", "largeop", "movablelimits", "fence", "form"],
    );
    cleaner.add_tag_attributes("mi", &["mathvariant"]);
    cleaner.add_tag_attributes("mspace", &["width"]);
    cleaner.add_tag_attributes("mfrac", &["linethickness"]);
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
    cleaner.add_allowed_classes("a", &["md-anchor", "footnote-backref"]);
    cleaner.add_allowed_classes("section", &["footnotes"]);
    cleaner.add_allowed_classes("sup", &["footnote-ref"]);
    cleaner.add_allowed_classes("li", &["task-list-item"]);
    cleaner.add_allowed_classes("ul", &["contains-task-list"]);
    cleaner.add_allowed_classes("ol", &["contains-task-list"]);
    cleaner.add_tag_attributes("li", &["id", "value"]);
    cleaner.add_tag_attributes("table", &["width"]);
    cleaner.add_tag_attributes("ol", &["reversed", "type"]);
    cleaner.add_tag_attributes("time", &["datetime"]);
    cleaner.add_tag_attributes("source", &["sizes", "width", "height"]);
    cleaner.add_tag_attributes("a", &["id", "name"]);
    cleaner.add_tag_attributes("audio", &["src", "controls", "preload"]);
    cleaner.add_tag_attributes("img", &["srcset", "sizes"]);
    cleaner.add_tag_attributes("input", &["checked"]);
    cleaner.set_tag_attribute_value("input", "type", "checkbox");
    cleaner.set_tag_attribute_value("input", "disabled", "");
    cleaner.set_tag_attribute_value("button", "type", "button");
    for tag in [
        "div", "p", "h1", "h2", "h3", "h4", "h5", "h6", "td", "th", "img", "table",
    ] {
        cleaner.add_tag_attributes(tag, &["align"]);
    }
    for tag in ["td", "th"] {
        cleaner.add_tag_attributes(tag, &["colspan", "rowspan", "valign", "width"]);
    }
    cleaner.add_allowed_classes("button", &["md-code-copy"]);
    cleaner.add_allowed_classes("svg", &["md-mermaid-svg"]);
    cleaner.add_allowed_classes("video", &["md-video"]);
    for tag in [
        "h1", "h2", "h3", "h4", "h5", "h6", "div", "p", "span", "section", "details", "summary",
        "article", "pre", "table", "tr", "td", "th", "figure",
    ] {
        cleaner.add_tag_attributes(tag, &["id"]);
    }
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
    cleaner.url_schemes(HashSet::from(["http", "https", "mailto"]));
    let repo = ctx.repo.map(|repo| RepoUrls {
        repo: repo.to_owned(),
        git_ref: ctx.git_ref.unwrap_or("HEAD").to_owned(),
        dir: ctx.current_dir.to_owned(),
        directories: ctx.directories.iter().map(|p| (*p).to_owned()).collect(),
    });
    cleaner.attribute_filter(move |tag, attr, value| {
        match (tag, attr) {
            ("a", "href") => {
                let v = value.trim();
                if is_safe_bff_attachment_url(v, repo.as_ref()) {
                    return Some(Cow::Borrowed(value));
                }
                if v.starts_with("/bff/") || v.starts_with("/oauth2/") {
                    return None;
                }
                if is_repository_path(v)
                    && let Some(repo) = &repo
                {
                    return Some(Cow::Owned(repo.resolve(v, false)));
                }
            }
            ("img" | "source" | "audio" | "video", "src" | "poster") => {
                return media_url(value, repo.as_ref()).map(Cow::Owned);
            }
            ("img" | "source", "srcset") => {
                return media_candidates(value, repo.as_ref()).map(Cow::Owned);
            }
            _ => {}
        }
        Some(Cow::Borrowed(value))
    });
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
            ..Default::default()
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
    fn gfm_extensions_keep_controls_footnotes_and_links() {
        let html = render_markdown_safe(
            "# Einführung_v2\n\n- [x] Done\n- [ ] Later\n\n| Result |\n| ---: |\n| ~~old~~ |\n\nhttps://example.org :rocket: [^one]\n\n[^one]: Note",
        );
        for expected in [
            r#"id="einführung_v2""#,
            "task-list-item",
            "checked",
            "disabled",
            r#"type="checkbox""#,
            r#"align="right""#,
            "<del>old</del>",
            r#"href="https://example.org""#,
            "🚀",
            "footnote-ref",
            r#"id="fn-one""#,
        ] {
            assert!(html.contains(expected), "missing {expected} in {html}");
        }
    }

    #[test]
    fn inline_and_display_equations_render_as_mathml() {
        let html =
            render_markdown_safe("Math $x^2$\n\n$$\n\\frac{1}{2}\n$$\n\n```math\n\\sqrt{x}\n```");
        for token in ["<msup", "<mfrac", "<msqrt", "display=\"block\""] {
            assert!(html.contains(token), "{token} not in {html}");
        }
    }

    #[test]
    fn html_and_nested_markdown_share_repo_urls() {
        let ctx = MarkdownRenderCtx {
            repo: Some("org/team/repo"),
            git_ref: Some("feature/a"),
            current_dir: "docs",
            ..Default::default()
        };
        let html = render_markdown_rich(
            r#"<h1 align="center">Project</h1>
<details open><summary>More</summary><picture><source media="(prefers-color-scheme: dark)" srcset="dark.svg 1x, dark2.svg 2x"><img src = '../logo.svg' width="80"></picture></details>

> [!TIP]
> [File](./a%20b.md#intro) ![logo](/shared.svg)

<a href="../LICENSE">License</a>"#, &ctx).html;
        for expected in [
            "<details open",
            "<summary>More",
            r#"align="center""#,
            "docs%2Fdark.svg",
            "docs%2Fdark2.svg",
            "raw?path=logo.svg",
            "raw?path=shared.svg",
            "/org/team/repo/-/blob/feature%2Fa/docs/a%20b.md#intro",
            "/org/team/repo/-/blob/feature%2Fa/LICENSE",
            "md-alert-tip",
        ] {
            assert!(html.contains(expected), "missing {expected} in {html}");
        }
    }

    #[test]
    fn document_links_resolve_tree_and_raw_targets() {
        let ctx = MarkdownRenderCtx {
            repo: Some("team/project"),
            git_ref: Some("topic/v1"),
            current_dir: ".github",
            directories: &["docs"],
            ..Default::default()
        };
        let html = render_markdown_rich(
            "[Docs](../docs#intro) [Parent](../) [License](../LICENSE)\n\n<a href='../logo.png?raw=true#dark'>logo</a>", &ctx
        ).html;
        assert!(
            html.contains("/team/project/-/tree/topic%2Fv1/docs#intro"),
            "{html}"
        );
        assert!(html.contains("/team/project/-/tree/topic%2Fv1/"));
        assert!(html.contains("/team/project/-/blob/topic%2Fv1/LICENSE"));
        assert!(html.contains("raw?path=logo.png&amp;ref=topic%2Fv1#dark"));
    }

    #[test]
    fn standalone_html_is_sanitized_and_plain_text_is_not_html() {
        let ctx = MarkdownRenderCtx::default();
        let html = render_document("README.html", r#"<p><kbd>Esc</kbd></p><script>unexpected()</script><img src="logo.png" onload="unexpected()"><iframe></iframe>"#, &ctx).unwrap();
        assert!(html.contains("<kbd>Esc</kbd>"));
        assert!(!html.contains("unexpected") && !html.contains("<iframe"));
        assert!(render_document("LICENSE", "<html>", &ctx).is_none());
    }

    #[test]
    fn document_tabs_are_ordered_and_deduplicated() {
        use crate::protocol::{TreeEntry, repo_documents};
        let files = [
            "readme.txt",
            "ACKNOWLEDGEMENTS.md",
            "license.txt",
            "CHANGELOG.md",
            "LICENCE",
            "README.md",
            "README.rs",
            "history.txt",
        ];
        let mut entries: Vec<_> = files
            .iter()
            .map(|name| TreeEntry {
                name: name.to_string(),
                path: format!("docs/{name}"),
                kind: "blob".into(),
                ..Default::default()
            })
            .collect();
        entries.push(TreeEntry {
            name: "CONTRIBUTING.md".into(),
            kind: "tree".into(),
            ..Default::default()
        });
        let docs = repo_documents(&entries);
        assert_eq!(
            docs.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(),
            ["README", "License", "Changelog", "Acknowledgments"]
        );
        assert_eq!(docs[0].path, "docs/README.md");
        assert_eq!(docs[2].path, "docs/CHANGELOG.md");
        assert!(repo_documents(&[]).is_empty());
    }

    #[test]
    fn community_documents_merge_in_tab_order() {
        use crate::protocol::{TreeEntry, merge_documents, repo_documents};
        let files = |paths: &[&str]| {
            repo_documents(
                &paths
                    .iter()
                    .map(|path| TreeEntry {
                        name: path.rsplit('/').next().unwrap().to_string(),
                        path: path.to_string(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let mut docs = files(&["README.md", "LICENSE"]);
        merge_documents(
            &mut docs,
            ".github",
            files(&[
                ".github/README.md",
                ".github/SECURITY.md",
                ".github/LICENSE.md",
            ]),
        );
        merge_documents(
            &mut docs,
            "docs",
            files(&["docs/README.md", "docs/CHANGELOG.md", "docs/SECURITY.md"]),
        );
        assert_eq!(
            docs.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(),
            [
                ".github/README.md",
                "LICENSE",
                "docs/CHANGELOG.md",
                ".github/SECURITY.md"
            ]
        );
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
            ..Default::default()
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

    #[test]
    fn preserves_bff_attachment_urls_in_repo_markdown() {
        let book_paths = HashMap::new();
        let ctx = MarkdownRenderCtx {
            repo: Some("alice/demo"),
            git_ref: Some("main"),
            current_dir: "docs",
            book_paths: &book_paths,
            ..Default::default()
        };
        let img_url = "/bff/v1/veco/repo/alice%2Fdemo/attachments/att1/shot.png";
        let file_url = "/bff/v1/veco/repo/alice%2Fdemo/attachments/att2/spec.pdf";
        let out = render_markdown_rich(
            &format!("![shot]({img_url})\n\n[spec.pdf]({file_url})"),
            &ctx,
        );
        assert!(out.html.contains(&format!("src=\"{img_url}\"")));
        assert!(out.html.contains(&format!("href=\"{file_url}\"")));

        let evil = render_markdown_rich(
            "![logout](/bff/../oauth2/sign_out)\n\n[logout](/bff/../oauth2/sign_out)\n\n![sse](/bff/v1/veco/events)\n\n[sse](/bff/v1/veco/events)\n\n![other](/bff/v1/veco/repo/other%2Frepo/attachments/att1/shot.png)\n\n![q](/bff/v1/veco/repo/alice%2Fdemo/attachments/att1/shot.png?x=1)",
            &ctx,
        );
        assert!(!evil.html.contains("sign_out"));
        assert!(!evil.html.contains("/bff/v1/veco/events"));
        assert!(!evil.html.contains("other%2Frepo"));
        assert!(!evil.html.contains("?x=1"));

        let evil_no_repo = render_markdown_rich(
            "![logout](/bff/../oauth2/sign_out)\n\n[sse](/bff/v1/veco/events)\n\n![ok](/bff/v1/veco/repo/alice%2Fdemo/attachments/att1/shot.png)",
            &MarkdownRenderCtx::default(),
        );
        assert!(!evil_no_repo.html.contains("sign_out"));
        assert!(!evil_no_repo.html.contains("/bff/v1/veco/events"));
        assert!(evil_no_repo.html.contains(&format!("src=\"{img_url}\"")));
    }
}
