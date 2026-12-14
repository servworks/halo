//! Pure-Rust theme-aware SVG renderer for Mermaid flowcharts, sequence diagrams, and state machines.

use crate::highlight::html_escape;
use std::collections::{BTreeMap, HashMap};

/// Renders a Mermaid code block into a safe static SVG, or returns `None` if unsupported.
pub fn render_mermaid_svg(src: &str) -> Option<String> {
    let first = src
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("%%"))?;
    let low = first.to_ascii_lowercase();
    if low.starts_with("sequencediagram") {
        render_sequence(src)
    } else if low.starts_with("flowchart") || low.starts_with("graph") {
        let horizontal = low.contains(" lr") || low.contains(" rl");
        render_flowchart(src, horizontal)
    } else if low.starts_with("statediagram") {
        render_state(src)
    } else {
        None
    }
}

#[derive(Clone)]
struct FlowNode {
    id: String,
    label: String,
    shape: &'static str,
}

#[derive(Clone)]
struct FlowEdge {
    from: String,
    to: String,
    label: String,
    dashed: bool,
}

fn parse_node_token(raw: &str) -> Option<FlowNode> {
    let s = raw.trim().trim_end_matches(';').trim();
    if s.is_empty() {
        return None;
    }
    let delimiters: &[(&str, &str, &str)] = &[
        ("([", "])", "pill"),
        ("((", "))", "circle"),
        ("[(", ")]", "rect"),
        ("{{", "}}", "diamond"),
        ("[", "]", "rect"),
        ("(", ")", "round"),
        ("{", "}", "diamond"),
    ];
    for &(open, close, shape) in delimiters {
        if let Some(pos) = s.find(open)
            && let Some(end) = s.rfind(close)
            && end > pos + open.len() - 1
        {
            let id = s[..pos].trim();
            let raw_lbl = s[pos + open.len()..end].trim().trim_matches('"');
            let label = raw_lbl.replace("\\n", "\n");
            let id = if id.is_empty() { raw_lbl } else { id };
            if !id.is_empty() {
                return Some(FlowNode {
                    id: id.to_owned(),
                    label: if label.is_empty() {
                        id.to_owned()
                    } else {
                        label
                    },
                    shape,
                });
            }
        }
    }
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Some(FlowNode {
            id: s.to_owned(),
            label: s.to_owned(),
            shape: "rect",
        });
    }
    None
}

fn split_edge(line: &str) -> Option<(&str, &str, String, bool)> {
    let ops: &[(&str, bool)] = &[
        ("-.->", true),
        ("==>", false),
        ("-->", false),
        ("---", false),
        ("->", false),
    ];
    for &(op, dashed) in ops {
        if let Some(idx) = line.find(op) {
            let lhs = line[..idx].trim();
            let mut rhs = line[idx + op.len()..].trim();
            let mut label = String::new();
            if let Some(rest) = rhs.strip_prefix('|')
                && let Some((lbl, after)) = rest.split_once('|')
            {
                label = lbl.trim().to_owned();
                rhs = after.trim();
            }
            if !lhs.is_empty() && !rhs.is_empty() {
                return Some((lhs, rhs, label, dashed));
            }
        }
    }
    if let Some(a) = line.find("-- ")
        && let Some(b) = line[a + 3..].find("-->")
    {
        let lhs = line[..a].trim();
        let label = line[a + 3..a + 3 + b].trim().to_owned();
        let rhs = line[a + 3 + b + 3..].trim();
        if !lhs.is_empty() && !rhs.is_empty() {
            return Some((lhs, rhs, label, false));
        }
    }
    None
}

fn render_flowchart(src: &str, horizontal: bool) -> Option<String> {
    let mut order: Vec<String> = Vec::new();
    let mut nodes: HashMap<String, FlowNode> = HashMap::new();
    let mut edges: Vec<FlowEdge> = Vec::new();

    let mut upsert = |n: FlowNode| {
        if !nodes.contains_key(&n.id) {
            order.push(n.id.clone());
            nodes.insert(n.id.clone(), n);
        } else if let Some(existing) = nodes.get_mut(&n.id)
            && existing.label == existing.id
            && n.label != n.id
        {
            existing.label = n.label;
            existing.shape = n.shape;
        }
    };

    for raw in src.lines().skip(1) {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with("%%")
            || line.starts_with("subgraph ")
            || line == "end"
            || line.starts_with("classDef ")
            || line.starts_with("class ")
            || line.starts_with("style ")
        {
            continue;
        }
        if let Some((lhs, rhs, label, dashed)) = split_edge(line) {
            if let (Some(a), Some(b)) = (parse_node_token(lhs), parse_node_token(rhs)) {
                let from = a.id.clone();
                let to = b.id.clone();
                upsert(a);
                upsert(b);
                edges.push(FlowEdge {
                    from,
                    to,
                    label,
                    dashed,
                });
            }
        } else if let Some(n) = parse_node_token(line) {
            upsert(n);
        }
    }
    if order.is_empty() {
        return None;
    }

    // Topological layering (longest path from roots, cycle-safe).
    let mut layer: HashMap<String, usize> = order.iter().map(|id| (id.clone(), 0)).collect();
    for _ in 0..order.len().min(32) {
        let mut changed = false;
        for e in &edges {
            let fl = *layer.get(&e.from).unwrap_or(&0);
            let tl = *layer.get(&e.to).unwrap_or(&0);
            if fl + 1 > tl && fl + 1 < order.len() {
                layer.insert(e.to.clone(), fl + 1);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut by_layer: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for id in &order {
        let l = *layer.get(id).unwrap_or(&0);
        by_layer.entry(l).or_default().push(id.clone());
    }

    let node_w: f64 = 168.0;
    let node_h: f64 = 48.0;
    let gap_x: f64 = 52.0;
    let gap_y: f64 = 54.0;
    let pad: f64 = 24.0;

    let max_per_layer = by_layer.values().map(Vec::len).max().unwrap_or(1) as f64;
    let num_layers = by_layer.len().max(1) as f64;

    let (width, height) = if horizontal {
        (
            pad * 2.0 + num_layers * node_w + (num_layers - 1.0) * gap_x,
            pad * 2.0 + max_per_layer * node_h + (max_per_layer - 1.0) * gap_y,
        )
    } else {
        (
            pad * 2.0 + max_per_layer * node_w + (max_per_layer - 1.0) * gap_x,
            pad * 2.0 + num_layers * node_h + (num_layers - 1.0) * gap_y,
        )
    };

    let mut pos: HashMap<String, (f64, f64)> = HashMap::new();
    for (li, (_, ids)) in by_layer.iter().enumerate() {
        let count = ids.len() as f64;
        for (idx, id) in ids.iter().enumerate() {
            if horizontal {
                let x = pad + (li as f64) * (node_w + gap_x);
                let total_h = count * node_h + (count - 1.0) * gap_y;
                let y = (height - total_h) / 2.0 + (idx as f64) * (node_h + gap_y);
                pos.insert(id.clone(), (x, y));
            } else {
                let total_w = count * node_w + (count - 1.0) * gap_x;
                let x = (width - total_w) / 2.0 + (idx as f64) * (node_w + gap_x);
                let y = pad + (li as f64) * (node_h + gap_y);
                pos.insert(id.clone(), (x, y));
            }
        }
    }

    let mut svg = format!(
        r#"<svg class="md-mermaid-svg" viewBox="0 0 {w:.0} {h:.0}" width="{w:.0}" height="{h:.0}" role="img" aria-label="Mermaid diagram">"#,
        w = width.max(240.0),
        h = height.max(100.0)
    );
    svg.push_str(
        r#"<defs><marker id="mm-arr" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="var(--accent)"/></marker></defs>"#,
    );

    for e in &edges {
        let (Some(&(x1, y1)), Some(&(x2, y2))) = (pos.get(&e.from), pos.get(&e.to)) else {
            continue;
        };
        let (sx, sy, tx, ty, cx1, cy1, cx2, cy2) = if horizontal {
            let sx = x1 + node_w;
            let sy = y1 + node_h / 2.0;
            let tx = x2;
            let ty = y2 + node_h / 2.0;
            let mid = (sx + tx) / 2.0;
            (sx, sy, tx, ty, mid, sy, mid, ty)
        } else {
            let sx = x1 + node_w / 2.0;
            let sy = y1 + node_h;
            let tx = x2 + node_w / 2.0;
            let ty = y2;
            let mid = (sy + ty) / 2.0;
            (sx, sy, tx, ty, sx, mid, tx, mid)
        };
        let dash = if e.dashed {
            r#" stroke-dasharray="5 4""#
        } else {
            ""
        };
        svg.push_str(&format!(
            r#"<path d="M {sx:.1} {sy:.1} C {cx1:.1} {cy1:.1}, {cx2:.1} {cy2:.1}, {tx:.1} {ty:.1}" fill="none" stroke="var(--accent)" stroke-width="1.6"{dash} marker-end="url(#mm-arr)"/>"#
        ));
        if !e.label.is_empty() {
            let mx = (sx + tx) / 2.0;
            let my = (sy + ty) / 2.0 - 4.0;
            svg.push_str(&format!(
                r#"<text x="{mx:.1}" y="{my:.1}" text-anchor="middle" font-size="11" fill="var(--mute)">{}</text>"#,
                html_escape(&e.label)
            ));
        }
    }

    for id in &order {
        let (Some(&(x, y)), Some(node)) = (pos.get(id), nodes.get(id)) else {
            continue;
        };
        let rx = match node.shape {
            "pill" | "circle" => node_h / 2.0,
            "round" => 12.0,
            _ => 7.0,
        };
        if node.shape == "diamond" {
            let cx = x + node_w / 2.0;
            let cy = y + node_h / 2.0;
            svg.push_str(&format!(
                r#"<polygon points="{cx:.1},{y:.1} {rx2:.1},{cy:.1} {cx:.1},{by:.1} {x:.1},{cy:.1}" fill="var(--panel)" stroke="var(--line-strong)" stroke-width="1.4"/>"#,
                rx2 = x + node_w,
                by = y + node_h
            ));
        } else {
            svg.push_str(&format!(
                r#"<rect x="{x:.1}" y="{y:.1}" width="{node_w:.1}" height="{node_h:.1}" rx="{rx:.1}" fill="var(--panel)" stroke="var(--line-strong)" stroke-width="1.4"/>"#
            ));
        }
        let lines: Vec<&str> = node.label.lines().take(2).collect();
        let cx = x + node_w / 2.0;
        let base_y = if lines.len() > 1 {
            y + node_h / 2.0 - 3.0
        } else {
            y + node_h / 2.0 + 4.0
        };
        for (i, line) in lines.iter().enumerate() {
            let trimmed: String = line.chars().take(24).collect();
            let ly = base_y + (i as f64) * 14.0;
            svg.push_str(&format!(
                r#"<text x="{cx:.1}" y="{ly:.1}" text-anchor="middle" font-size="12" font-weight="500" fill="var(--fg)">{}</text>"#,
                html_escape(&trimmed)
            ));
        }
    }
    svg.push_str("</svg>");
    Some(svg)
}

fn render_sequence(src: &str) -> Option<String> {
    let mut actors: Vec<String> = Vec::new();
    let mut msgs: Vec<(String, String, String, bool)> = Vec::new();

    for raw in src.lines().skip(1) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix("participant ")
            .or_else(|| line.strip_prefix("actor "))
        {
            let name = rest.split(" as ").next().unwrap_or(rest).trim().to_owned();
            if !name.is_empty() && !actors.contains(&name) {
                actors.push(name);
            }
            continue;
        }
        for &(op, dashed) in &[("-->>", true), ("->>", false), ("-->", true), ("->", false)] {
            if let Some(idx) = line.find(op) {
                let from = line[..idx].trim().to_owned();
                let rhs = line[idx + op.len()..].trim();
                let (to, text) = rhs
                    .split_once(':')
                    .map(|(t, m)| (t.trim().to_owned(), m.trim().to_owned()))
                    .unwrap_or_else(|| (rhs.to_owned(), String::new()));
                if !from.is_empty() && !to.is_empty() {
                    if !actors.contains(&from) {
                        actors.push(from.clone());
                    }
                    if !actors.contains(&to) {
                        actors.push(to.clone());
                    }
                    msgs.push((from, to, text, dashed));
                }
                break;
            }
        }
    }
    if actors.is_empty() {
        return None;
    }

    let col_w: f64 = 160.0;
    let pad: f64 = 24.0;
    let top_h: f64 = 36.0;
    let row_h: f64 = 42.0;
    let width = pad * 2.0 + (actors.len() as f64) * col_w;
    let height = pad * 2.0 + top_h + 24.0 + (msgs.len().max(1) as f64) * row_h + 20.0;

    let mut svg = format!(
        r#"<svg class="md-mermaid-svg" viewBox="0 0 {width:.0} {height:.0}" width="{width:.0}" height="{height:.0}" role="img" aria-label="Sequence diagram">"#
    );
    svg.push_str(
        r#"<defs><marker id="mm-seq" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="var(--accent)"/></marker></defs>"#,
    );

    let actor_x = |idx: usize| pad + (idx as f64) * col_w + col_w / 2.0;
    for (i, a) in actors.iter().enumerate() {
        let cx = actor_x(i);
        let bx = cx - 58.0;
        let line_top = pad + top_h;
        let line_bot = height - pad;
        svg.push_str(&format!(
            r#"<line x1="{cx:.1}" y1="{line_top:.1}" x2="{cx:.1}" y2="{line_bot:.1}" stroke="var(--line)" stroke-width="1.2" stroke-dasharray="4 4"/>"#
        ));
        svg.push_str(&format!(
            r#"<rect x="{bx:.1}" y="{pad:.1}" width="116" height="{top_h:.1}" rx="6" fill="var(--panel)" stroke="var(--line-strong)" stroke-width="1.3"/>"#
        ));
        svg.push_str(&format!(
            r#"<text x="{cx:.1}" y="{ty:.1}" text-anchor="middle" font-size="12" font-weight="600" fill="var(--fg)">{}</text>"#,
            html_escape(a),
            ty = pad + 22.0
        ));
    }

    for (idx, (from, to, text, dashed)) in msgs.iter().enumerate() {
        let Some(fi) = actors.iter().position(|a| a == from) else {
            continue;
        };
        let Some(ti) = actors.iter().position(|a| a == to) else {
            continue;
        };
        let x1 = actor_x(fi);
        let x2 = actor_x(ti);
        let y = pad + top_h + 26.0 + (idx as f64) * row_h;
        let dash = if *dashed {
            r#" stroke-dasharray="5 4""#
        } else {
            ""
        };
        svg.push_str(&format!(
            r#"<line x1="{x1:.1}" y1="{y:.1}" x2="{x2:.1}" y2="{y:.1}" stroke="var(--accent)" stroke-width="1.6"{dash} marker-end="url(#mm-seq)"/>"#
        ));
        if !text.is_empty() {
            let mx = (x1 + x2) / 2.0;
            svg.push_str(&format!(
                r#"<text x="{mx:.1}" y="{ty:.1}" text-anchor="middle" font-size="11" fill="var(--fg)">{}</text>"#,
                html_escape(text),
                ty = y - 6.0
            ));
        }
    }
    svg.push_str("</svg>");
    Some(svg)
}

fn render_state(src: &str) -> Option<String> {
    let mut converted = String::from("flowchart LR\n");
    for raw in src.lines().skip(1) {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if let Some((lhs, rhs)) = line.split_once("-->") {
            let a = lhs.trim().replace("[*]", "Start");
            let (b_raw, lbl) = rhs
                .split_once(':')
                .map(|(t, l)| (t.trim(), l.trim()))
                .unwrap_or((rhs.trim(), ""));
            let b = b_raw.replace("[*]", "End");
            if lbl.is_empty() {
                converted.push_str(&format!("{a} --> {b}\n"));
            } else {
                converted.push_str(&format!("{a} -->|{lbl}| {b}\n"));
            }
        }
    }
    render_flowchart(&converted, true)
}
