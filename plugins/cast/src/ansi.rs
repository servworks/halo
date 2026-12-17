//! Safe ANSI SGR color parser and collapsible log-group parser for build logs.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsiSpan {
    pub text: String,
    pub classes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub line_no: usize,
    pub raw: String,
    pub plain: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogBlock {
    Line(LogLine),
    Group {
        id: usize,
        title: String,
        start_line: usize,
        lines: Vec<LogLine>,
        has_error: bool,
    },
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct SgrState {
    bold: bool,
    dim: bool,
    color: Option<&'static str>,
}

impl SgrState {
    fn to_classes(self) -> String {
        let mut out = Vec::new();
        if self.bold {
            out.push("ansi-bold");
        }
        if self.dim {
            out.push("ansi-dim");
        }
        if let Some(c) = self.color {
            out.push(c);
        }
        out.join(" ")
    }

    fn apply_codes(&mut self, params: &str) {
        if params.is_empty() {
            *self = Self::default();
            return;
        }
        let nums: Vec<u16> = params
            .split(';')
            .map(|p| {
                if p.is_empty() {
                    0
                } else {
                    p.parse::<u16>().unwrap_or(u16::MAX)
                }
            })
            .collect();
        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                22 => {
                    self.bold = false;
                    self.dim = false;
                }
                30 | 90 => self.color = Some("ansi-dim"),
                31 | 91 => self.color = Some("ansi-red"),
                32 | 92 => self.color = Some("ansi-green"),
                33 | 93 => self.color = Some("ansi-yellow"),
                34 | 94 => self.color = Some("ansi-blue"),
                35 | 95 => self.color = Some("ansi-magenta"),
                36 | 96 => self.color = Some("ansi-cyan"),
                37 | 97 | 39 => self.color = None,
                38 => {
                    if nums.get(i + 1) == Some(&5) {
                        if let Some(&idx) = nums.get(i + 2) {
                            self.color = map_256_color(idx);
                        }
                        i += 2;
                    } else if nums.get(i + 1) == Some(&2) {
                        i += 4;
                    }
                }
                48 => {
                    if nums.get(i + 1) == Some(&5) {
                        i += 2;
                    } else if nums.get(i + 1) == Some(&2) {
                        i += 4;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn map_256_color(idx: u16) -> Option<&'static str> {
    match idx {
        1 | 9 | 160 | 196 => Some("ansi-red"),
        2 | 10 | 34 | 46 => Some("ansi-green"),
        3 | 11 | 178 | 220 | 226 => Some("ansi-yellow"),
        4 | 12 | 27 | 33 | 39 => Some("ansi-blue"),
        5 | 13 | 135 | 171 => Some("ansi-magenta"),
        6 | 14 | 44 | 51 => Some("ansi-cyan"),
        8 | 240..=248 => Some("ansi-dim"),
        _ => None,
    }
}

/// Parses a single log line into styled `AnsiSpan` segments, stripping non-SGR control sequences.
pub fn parse_ansi_spans(input: &str) -> Vec<AnsiSpan> {
    let bytes = input.as_bytes();
    let mut state = SgrState::default();
    let mut spans: Vec<AnsiSpan> = Vec::new();
    let mut chunk = String::new();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if !chunk.is_empty() {
                push_span(&mut spans, std::mem::take(&mut chunk), state.to_classes());
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                let start = i + 2;
                let mut end = start;
                while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                    end += 1;
                }
                if end < bytes.len() {
                    if bytes[end] == b'm'
                        && let Ok(params) = std::str::from_utf8(&bytes[start..end])
                    {
                        state.apply_codes(params);
                    }
                    i = end + 1;
                    continue;
                }
                break;
            } else if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            } else {
                i += (i + 1 < bytes.len()) as usize + 1;
                continue;
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            if ch != '\r' {
                chunk.push(ch);
            }
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    if !chunk.is_empty() {
        push_span(&mut spans, chunk, state.to_classes());
    }
    spans
}

fn push_span(spans: &mut Vec<AnsiSpan>, text: String, classes: String) {
    if let Some(last) = spans.last_mut()
        && last.classes == classes
    {
        last.text.push_str(&text);
        return;
    }
    spans.push(AnsiSpan { text, classes });
}

/// Strips ANSI CSI/OSC escape sequences while preserving clean plain text for Copy/Save and search.
pub fn strip_ansi_plain(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (idx, line) in input.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        for span in parse_ansi_spans(line) {
            out.push_str(&span.text);
        }
    }
    out
}

fn strip_leading_timestamp(line: &str) -> &str {
    let trimmed = line.trim_start();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 21
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && (bytes[10] == b'T' || bytes[10] == b' ')
        && bytes[13] == b':'
        && bytes[16] == b':'
        && let Some((ts, rest)) = trimmed.split_once(' ')
        && (ts.ends_with('Z') || ts.contains('+') || ts.len() >= 19)
    {
        return rest.trim_start();
    }
    trimmed
}

/// Returns true if a plain log line looks like a build or evaluation error.
pub fn is_error_line(plain: &str) -> bool {
    let low = strip_leading_timestamp(plain).to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    low.starts_with("error:")
        || low.starts_with("error[")
        || low.contains(" error: ")
        || low.contains("fatal:")
        || low.contains("panicked at")
        || low.contains("builder for '") && low.contains("' failed")
        || low.contains("command failed")
        || low.contains("exit status ")
        || low.starts_with("[stream error]")
}

fn parse_group_start(plain: &str) -> Option<String> {
    let trimmed = strip_leading_timestamp(plain).trim();
    if let Some(rest) = trimmed.strip_prefix("::group::") {
        return Some(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("##[group]") {
        return Some(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed.strip_prefix("::step.group::") {
        return Some(rest.trim().to_owned());
    }
    if let Some(rest) = trimmed
        .strip_prefix("step.group:")
        .or_else(|| trimmed.strip_prefix("step.group "))
    {
        return Some(rest.trim().to_owned());
    }
    None
}

fn is_group_end(plain: &str) -> bool {
    let trimmed = strip_leading_timestamp(plain).trim();
    trimmed == "::endgroup::"
        || trimmed == "##[endgroup]"
        || trimmed == "::step.endgroup::"
        || trimmed == "step.endgroup"
        || trimmed == "step.group.end"
}

/// Parses raw log text into top-level lines and collapsible `step.group` blocks.
pub fn parse_log_blocks(raw_log: &str) -> Vec<LogBlock> {
    let mut blocks: Vec<LogBlock> = Vec::new();
    let mut current_group: Option<(usize, String, usize, Vec<LogLine>, bool)> = None;
    let mut next_group_id = 0usize;

    for (idx, raw_line) in raw_log.split('\n').enumerate() {
        let line_no = idx + 1;
        let plain: String = parse_ansi_spans(raw_line)
            .into_iter()
            .map(|s| s.text)
            .collect();

        if let Some(title) = parse_group_start(&plain) {
            if let Some((gid, gtitle, start, lines, has_err)) = current_group.take() {
                blocks.push(LogBlock::Group {
                    id: gid,
                    title: gtitle,
                    start_line: start,
                    lines,
                    has_error: has_err,
                });
            }
            let gid = next_group_id;
            next_group_id += 1;
            let title = if title.is_empty() {
                format!("Group {gid}")
            } else {
                title
            };
            current_group = Some((gid, title, line_no, Vec::new(), false));
            continue;
        }

        if is_group_end(&plain) {
            if let Some((gid, gtitle, start, lines, has_err)) = current_group.take() {
                blocks.push(LogBlock::Group {
                    id: gid,
                    title: gtitle,
                    start_line: start,
                    lines,
                    has_error: has_err,
                });
            }
            continue;
        }

        let is_err = is_error_line(&plain);
        let item = LogLine {
            line_no,
            raw: raw_line.to_owned(),
            plain,
            is_error: is_err,
        };
        if let Some((_, _, _, ref mut lines, ref mut has_err)) = current_group {
            if is_err {
                *has_err = true;
            }
            lines.push(item);
        } else {
            blocks.push(LogBlock::Line(item));
        }
    }

    if let Some((gid, gtitle, start, lines, has_err)) = current_group {
        blocks.push(LogBlock::Group {
            id: gid,
            title: gtitle,
            start_line: start,
            lines,
            has_error: has_err,
        });
    }

    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_ansi_sgr_classes_and_strips_plain_text() {
        let line = "\x1b[1;31merror:\x1b[0m build \x1b[32mok\x1b[0m \x1b[2;36mdetail\x1b[0m";
        let spans = parse_ansi_spans(line);
        assert_eq!(spans.len(), 5);
        assert_eq!(spans[0].text, "error:");
        assert_eq!(spans[0].classes, "ansi-bold ansi-red");
        assert_eq!(spans[1].text, " build ");
        assert_eq!(spans[1].classes, "");
        assert_eq!(spans[2].text, "ok");
        assert_eq!(spans[2].classes, "ansi-green");
        assert_eq!(spans[3].text, " ");
        assert_eq!(spans[3].classes, "");
        assert_eq!(spans[4].text, "detail");
        assert_eq!(spans[4].classes, "ansi-dim ansi-cyan");

        assert_eq!(strip_ansi_plain(line), "error: build ok detail");
    }

    #[test]
    fn strips_osc_and_non_sgr_escape_sequences() {
        let line = "\x1b]8;;https://example.com\x07link\x1b]8;;\x1b\\\x1b[2K\x1b[33mwarn\x1b[0m";
        let spans = parse_ansi_spans(line);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].text, "link");
        assert_eq!(spans[0].classes, "");
        assert_eq!(spans[1].text, "warn");
        assert_eq!(spans[1].classes, "ansi-yellow");
        assert_eq!(strip_ansi_plain(line), "linkwarn");
    }

    #[test]
    fn parses_step_groups_and_detects_errors() {
        let log = "starting\n::group::Compile\ncompiling crate\n\x1b[31merror: missing symbol\x1b[0m\n::endgroup::\ndone";
        let blocks = parse_log_blocks(log);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(&blocks[0], LogBlock::Line(l) if l.plain == "starting"));
        match &blocks[1] {
            LogBlock::Group {
                title,
                lines,
                has_error,
                ..
            } => {
                assert_eq!(title, "Compile");
                assert_eq!(lines.len(), 2);
                assert!(*has_error);
                assert!(lines[1].is_error);
            }
            _ => panic!("expected group"),
        }
        assert!(matches!(&blocks[2], LogBlock::Line(l) if l.plain == "done"));
    }
}
