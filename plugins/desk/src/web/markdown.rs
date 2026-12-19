//! Safe, CSP-compliant pure-Dioxus Markdown renderer (zero innerHTML).

use dioxus::prelude::*;

#[derive(Clone, PartialEq)]
enum Block {
    Heading(u8, String),
    Code(String),
    Quote(String),
    List(Vec<String>),
    Paragraph(String),
}

fn parse_blocks(input: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut lines = input.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("```") {
            let mut code = String::new();
            for next in lines.by_ref() {
                if next.trim().starts_with("```") {
                    break;
                }
                if !code.is_empty() {
                    code.push('\n');
                }
                code.push_str(next);
            }
            blocks.push(Block::Code(code));
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            blocks.push(Block::Heading(3, h.to_owned()));
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            blocks.push(Block::Heading(2, h.to_owned()));
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            blocks.push(Block::Heading(1, h.to_owned()));
        } else if let Some(q) = trimmed.strip_prefix("> ") {
            blocks.push(Block::Quote(q.to_owned()));
        } else if trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            let mut items = vec![trimmed[2..].to_owned()];
            while let Some(peek) = lines.peek() {
                let pt = peek.trim();
                if pt.starts_with("- ") || pt.starts_with("* ") {
                    items.push(pt[2..].to_owned());
                    lines.next();
                } else {
                    break;
                }
            }
            blocks.push(Block::List(items));
        } else {
            let mut para = trimmed.to_owned();
            while let Some(peek) = lines.peek() {
                let pt = peek.trim();
                if pt.is_empty()
                    || pt.starts_with('#')
                    || pt.starts_with("```")
                    || pt.starts_with("> ")
                    || pt.starts_with("- ")
                    || pt.starts_with("* ")
                {
                    break;
                }
                para.push(' ');
                para.push_str(pt);
                lines.next();
            }
            blocks.push(Block::Paragraph(para));
        }
    }
    blocks
}

#[derive(Clone, PartialEq)]
enum Inline {
    Text(String),
    Bold(String),
    Code(String),
    Link(String, String),
}

fn parse_inline(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let next_special = [
            rest.find("**").map(|i| (i, 0u8)),
            rest.find('`').map(|i| (i, 1u8)),
            rest.find('[').map(|i| (i, 2u8)),
        ]
        .into_iter()
        .flatten()
        .min_by_key(|(i, _)| *i);

        let Some((idx, kind)) = next_special else {
            out.push(Inline::Text(rest.to_owned()));
            break;
        };
        if idx > 0 {
            out.push(Inline::Text(rest[..idx].to_owned()));
            rest = &rest[idx..];
        }
        match kind {
            0 => {
                if let Some(end) = rest[2..].find("**") {
                    out.push(Inline::Bold(rest[2..2 + end].to_owned()));
                    rest = &rest[4 + end..];
                } else {
                    out.push(Inline::Text("**".to_owned()));
                    rest = &rest[2..];
                }
            }
            1 => {
                if let Some(end) = rest[1..].find('`') {
                    out.push(Inline::Code(rest[1..1 + end].to_owned()));
                    rest = &rest[2 + end..];
                } else {
                    out.push(Inline::Text("`".to_owned()));
                    rest = &rest[1..];
                }
            }
            2 => {
                if let Some(close_br) = rest[1..].find("](")
                    && let Some(close_par) = rest[close_br + 3..].find(')')
                {
                    let label = &rest[1..1 + close_br];
                    let href = &rest[close_br + 3..close_br + 3 + close_par];
                    if href.starts_with("http://")
                        || href.starts_with("https://")
                        || href.starts_with('/')
                    {
                        out.push(Inline::Link(label.to_owned(), href.to_owned()));
                    } else {
                        out.push(Inline::Text(label.to_owned()));
                    }
                    rest = &rest[close_br + 4 + close_par..];
                } else {
                    out.push(Inline::Text("[".to_owned()));
                    rest = &rest[1..];
                }
            }
            _ => break,
        }
    }
    out
}

#[component]
fn InlineRuns(text: String) -> Element {
    let runs = parse_inline(&text);
    rsx! {
        for r in runs {
            match r {
                Inline::Text(t) => rsx! { "{t}" },
                Inline::Bold(b) => rsx! { strong { "{b}" } },
                Inline::Code(c) => rsx! { code { "{c}" } },
                Inline::Link(lbl, href) => rsx! { a { href: "{href}", target: "_blank", "{lbl}" } },
            }
        }
    }
}

#[component]
pub fn MarkdownView(text: String) -> Element {
    let blocks = parse_blocks(&text);
    if blocks.is_empty() {
        return rsx! { span { class: "mute", "(No description)" } };
    }
    rsx! {
        div { class: "desk-md",
            for b in blocks {
                match b {
                    Block::Heading(1, t) => rsx! { h3 { InlineRuns { text: t } } },
                    Block::Heading(2, t) => rsx! { h4 { InlineRuns { text: t } } },
                    Block::Heading(_, t) => rsx! { h5 { InlineRuns { text: t } } },
                    Block::Code(c) => rsx! { pre { class: "desk-code", code { "{c}" } } },
                    Block::Quote(q) => rsx! { blockquote { class: "desk-quote", InlineRuns { text: q } } },
                    Block::List(items) => rsx! {
                        ul {
                            for it in items {
                                li { InlineRuns { text: it } }
                            }
                        }
                    },
                    Block::Paragraph(p) => rsx! { p { InlineRuns { text: p } } },
                }
            }
        }
    }
}
